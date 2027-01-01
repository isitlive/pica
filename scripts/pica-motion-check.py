#!/usr/bin/env python3
"""Automated motion-health & transition regression audit for `pica-desktop`.

Builds (or reuses) `target/debug/pica-desktop` with `--features tooling` and
drives Rune's official headless motion instrumentation (`RUNE_MOTION_GATE`,
`--trace --trace-all`, optional `--strip`, and `RUNE_PAINT_KEEP_STRICT=1`)
across five real interaction scenarios covering Pica's 5-tier motion model:

  1. `01-rails-disclosure`: Left sidebar & right outline inspector smooth slide
     disclosure (catches hard-jumping rails or broken viewport phase lockstep).
  2. `02-overlays-and-bars`: Find bar, Local History, Bottom Dock (Problems ->
     Agent Review), Usage Stats, and Projection menu (catches missing overlay
     transitions, status-bar remounts, and history-paper overshoot).
  3. `03-settings-stage`: Full-stage Settings smooth open, section switch,
     nav hover, and smooth close (catches full-screen crossfade flash, section
     overlap, 2pt nav font jumps, and accidentally disabled control springs).
  4. `04-problems-drawer`: Bottom Problems drawer smooth slide open & close.
  5. `05-dialog-and-hover`: Real `rune_kit::Dialog` unsaved-changes modal plus
     toolbar hover springs (catches global `default_transition(Transition::none)`
     or root `.motion(Spring::NONE)` regressions).
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


MOTION_DOC_MD = """# Motion Verification

## Overview

Paragraph one with enough words to verify smooth sidebar and inspector disclosure
alongside a calm reading column and clean typography.

## Details

Paragraph two with **bold**, `inline_code()`, and math $E = mc^2$.
"""

WARN_DOC_MD = """# Lint Sample

Trailing spaces on this line produce a warning.   

## Tail

Clean paragraph below.
"""


@dataclass
class GateFinding:
    kind: str
    element: str
    frame: int
    detail: str
    raw: str


@dataclass
class MotionMetrics:
    anim_frames: int | None
    rest_frames: int | None
    draws_none_at_rest: bool
    p99_ms: float | None
    over_budget: int | None
    findings: list[GateFinding] = field(default_factory=list)


@dataclass
class Scenario:
    name: str
    rel_file: str
    theme: str
    events: list[dict]
    duration_secs: float
    # Minimum animating duration in seconds expected for this scenario.
    min_anim_secs: float
    # Finding kinds that are strictly forbidden anywhere in this scenario.
    forbid_kinds: tuple[str, ...]
    # Additional forbidden `(kind, element_pattern)` pairs. Patterns without `/`
    # match the leaf key (exact match, or prefix match when ending with `-`);
    # patterns containing `/` match as substring of `f.element`.
    forbid_pairs: tuple[tuple[str, str], ...] = ()
    # Allowed `(kind, element_substring)` exemptions for deliberate cuts or
    # frame-1 startup settle.
    allow_pairs: tuple[tuple[str, str], ...] = ()
    # Optional element keys that MUST appear in the recording (guards against
    # scenarios silently failing to trigger the intended overlay or dialog).
    require_tracks: tuple[str, ...] = ()
    auto_save_off: bool = False
    strip_start: float | None = None
    strip_duration: float | None = None
    strip_cols: int = 3


def write_settings(config_dir: Path, language: str = "zh-CN", auto_save_off: bool = False) -> None:
    pica_dir = config_dir / "pica"
    pica_dir.mkdir(parents=True, exist_ok=True)
    files_section = '\n[files]\nauto_save = "off"\n' if auto_save_off else ""
    (pica_dir / "settings.toml").write_text(
        f"""[general]
language = "{language}"

[editor]
default_markdown_view = "live"{files_section}

[plugins]
backup_sync = true
github = true
site_publishing = true
feishu = true
markdown_checks = true
""",
        encoding="utf-8",
    )


def parse_gate_report(path: Path) -> list[GateFinding]:
    if not path.exists():
        return []
    findings: list[GateFinding] = []
    line_re = re.compile(r"^(\S+)\s+(\S+)\s+@(\d+)\s+(.*)$")
    for raw in path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = raw.strip()
        if not line:
            continue
        m = line_re.match(line)
        if m:
            findings.append(
                GateFinding(
                    kind=m.group(1),
                    element=m.group(2),
                    frame=int(m.group(3)),
                    detail=m.group(4),
                    raw=line,
                )
            )
    return findings


def parse_rune_stderr(stderr: str) -> tuple[int | None, int | None, bool, float | None, int | None]:
    anim_frames = None
    rest_frames = None
    draws_none = "the window draws none" in stderr
    p99_ms = None
    over_budget = None

    m = re.search(r"animating frames (\d+)", stderr)
    if m:
        anim_frames = int(m.group(1))
    m = re.search(r"at-rest frames (\d+)", stderr)
    if m:
        rest_frames = int(m.group(1))
    m = re.search(r"frame cpu p99 ([0-9.]+) ms", stderr)
    if m:
        p99_ms = float(m.group(1))
    m = re.search(r"over budget (\d+) of", stderr)
    if m:
        over_budget = int(m.group(1))
    return anim_frames, rest_frames, draws_none, p99_ms, over_budget


def matches_element(element: str, pattern: str) -> bool:
    if "/" in pattern:
        return pattern in element
    leaf = element.rsplit("/", 1)[-1]
    if pattern.endswith("-"):
        return leaf.startswith(pattern)
    return leaf == pattern


def is_allowed(f: GateFinding, allow_pairs: tuple[tuple[str, str], ...]) -> bool:
    # Frame 1 deferred post-launch layout settlement is outside interactive motion.
    if f.frame <= 1 and f.kind == "jump":
        return True
    for kind, needle in allow_pairs:
        if (kind == "*" or f.kind == kind) and needle in f.element:
            return True
    return False


def run_scenario(
    binary: Path,
    workspace: Path,
    cfg_dir: Path,
    data_dir: Path,
    cache_dir: Path,
    out_dir: Path,
    scenario: Scenario,
    fps: int,
    make_strips: bool,
) -> tuple[bool, str, MotionMetrics]:
    script_path = out_dir / f"{scenario.name}.script.json"
    trace_path = out_dir / f"{scenario.name}.trace.jsonl"
    gate_path = out_dir / f"{scenario.name}.gate.txt"
    strip_path = out_dir / f"{scenario.name}.strip.png"
    scen_cfg = cfg_dir / scenario.name
    write_settings(scen_cfg, "zh-CN", auto_save_off=scenario.auto_save_off)

    script_path.write_text(json.dumps(scenario.events, indent=2), encoding="utf-8")

    env = os.environ.copy()
    env.update(
        {
            "XDG_CONFIG_HOME": str(scen_cfg / "xdg"),
            "XDG_DATA_HOME": str(data_dir / "xdg"),
            "XDG_CACHE_HOME": str(cache_dir),
            "PICA_CONFIG_DIR": str(scen_cfg / "pica"),
            "PICA_DATA_DIR": str(data_dir / "app"),
            "PICA_IPC_DIR": str(data_dir / "ipc"),
            "PICA_THEME": scenario.theme,
            "RUNE_PAINT_KEEP_STRICT": "1",
            "RUNE_MOTION_GATE": str(gate_path),
        }
    )
    for key in (
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "PICA_CONFIG_DIR",
        "PICA_DATA_DIR",
        "PICA_IPC_DIR",
    ):
        Path(env[key]).mkdir(parents=True, exist_ok=True)

    total_frames = max(30, int(round(scenario.duration_secs * fps)))
    min_anim_frames = max(1, int(round(scenario.min_anim_secs * fps)))

    cmd = [
        str(binary),
        str(workspace),
        scenario.rel_file,
        "--",
        "--script",
        str(script_path),
        "--fps",
        str(fps),
        "--size",
        "1280x800",
        "--scale",
        "1",
        "--trace",
        str(trace_path),
        "--trace-all",
    ]
    if make_strips and scenario.strip_start is not None and scenario.strip_duration is not None:
        # Rune limits strip output to --start + --duration. Its timeline still
        # steps from frame zero through --at, including the entire settle tail.
        strip_every = max(1, math.ceil(scenario.strip_duration * fps / 9))
        cmd.extend(
            [
                "--start",
                str(scenario.strip_start),
                "--duration",
                str(scenario.strip_duration),
                "--at",
                str((total_frames - 1) / fps),
                "--strip",
                str(strip_path),
                "--every",
                str(strip_every),
                "--cols",
                str(scenario.strip_cols),
            ]
        )
    else:
        cmd.extend(["--frames", str(total_frames)])

    proc = subprocess.run(cmd, env=env, capture_output=True, text=True, check=False)
    stderr = proc.stderr or ""
    anim_frames, rest_frames, draws_none, p99_ms, over_budget = parse_rune_stderr(stderr)
    findings = parse_gate_report(gate_path)
    metrics = MotionMetrics(
        anim_frames=anim_frames,
        rest_frames=rest_frames,
        draws_none_at_rest=draws_none,
        p99_ms=p99_ms,
        over_budget=over_budget,
        findings=findings,
    )

    errors: list[str] = []
    if proc.returncode != 0:
        errors.append(f"pica-desktop exited with {proc.returncode}:\n{stderr.strip()}")
    if not trace_path.exists() or trace_path.stat().st_size == 0:
        errors.append("missing or empty --trace output")
    if not gate_path.is_file():
        errors.append("missing RUNE_MOTION_GATE report")
    if "--strip" in cmd and (not strip_path.exists() or strip_path.stat().st_size == 0):
        errors.append("missing or empty --strip output")
    if "unkeyed sibling shift" in stderr:
        errors.append("detected 'unkeyed sibling shift' warning in stderr")
    if "duplicate key" in stderr.lower():
        errors.append("detected duplicate key warning in stderr")
    if "PaintKeep" in stderr and "mismatch" in stderr.lower():
        errors.append("detected PaintKeep mismatch under RUNE_PAINT_KEEP_STRICT=1")

    if anim_frames is None or anim_frames < min_anim_frames:
        errors.append(
            f"expected >= {min_anim_frames} animating frames ({scenario.min_anim_secs:.2f}s @ {fps}Hz), "
            f"got {anim_frames} (animations may have been inadvertently disabled)"
        )
    if rest_frames is None or rest_frames <= 0:
        errors.append(
            f"expected > 0 at-rest frames after settle tail, got {rest_frames} "
            "(motion may not be settling)"
        )
    # Rune excludes the initial frame from both timing counters.
    if anim_frames is not None and rest_frames is not None:
        recorded = 1 + anim_frames + rest_frames
        if recorded != total_frames:
            errors.append(f"expected {total_frames} scenario frames, got {recorded}")
    if not draws_none:
        errors.append("idle window did not report 'the window draws none'")

    if scenario.require_tracks:
        rec_path = Path(f"{gate_path}.rec.json")
        if not rec_path.exists():
            errors.append(f"missing {rec_path.name} needed to verify require_tracks")
        else:
            rec_data = json.loads(rec_path.read_text(encoding="utf-8"))
            track_paths = [t.get("path", "") for t in rec_data.get("tracks", [])]
            for req in scenario.require_tracks:
                if not any(matches_element(p, req) for p in track_paths):
                    errors.append(
                        f"required track `{req}` never mounted during scenario `{scenario.name}`"
                    )

    for f in findings:
        if is_allowed(f, scenario.allow_pairs):
            continue
        if f.kind in scenario.forbid_kinds:
            errors.append(f"motion_gate [{f.kind}]: {f.raw}")
            continue
        for pair_kind, needle in scenario.forbid_pairs:
            if (pair_kind == "*" or f.kind == pair_kind) and matches_element(f.element, needle):
                errors.append(f"motion_gate [{pair_kind} on {needle}]: {f.raw}")
                break

    if errors:
        return False, "\n  ".join(errors), metrics
    return True, "", metrics


def default_scenarios() -> list[Scenario]:
    common_forbid = (
        "flash",
        "flicker",
        "overshoot",
        "jerk",
        "jiggle",
        "reversal",
        "never-settles",
        "wakes-after-end",
        "twice",
        "remount",
        "pixel-jitter",
        "raster-seam",
    )
    viewport_no_jump = (
        ("jump", "navigation-column-slot"),
        ("jump", "outline-inspector-slot"),
        ("jump", "problems-drawer-slot"),
        ("jump", "workspace-stage-col"),
        ("jump", "workspace-main"),
        ("jump", "document-stage-card"),
        ("jump", "main-surface-slot"),
        ("jump", "document-surface-col"),
        ("jump", "document-scrollbar"),
        ("jump", "document-scroll"),
        ("jump", "document-reading-column"),
    )
    return [
        Scenario(
            name="01-rails-disclosure",
            rel_file="note.md",
            theme="dark",
            events=[
                {"t": 0.15, "type": "tap", "key": "activity-files"},
                {"t": 0.90, "type": "tap", "key": "activity-files"},
                {"t": 1.65, "type": "tap", "key": "toggle-outline-inspector"},
                {"t": 2.40, "type": "tap", "key": "toggle-outline-inspector"},
            ],
            duration_secs=4.0,
            min_anim_secs=1.2,
            forbid_kinds=common_forbid + ("pop-in", "pop-out", "cut-exit"),
            forbid_pairs=viewport_no_jump + (("jump", "document-surface-col/document"),),
            strip_start=0.14,
            strip_duration=0.42,
            strip_cols=3,
        ),
        Scenario(
            name="02-overlays-and-bars",
            rel_file="note.md",
            theme="dark",
            events=[
                {"t": 0.15, "type": "key", "name": "f", "cmd": True},
                {"t": 0.70, "type": "key", "name": "Escape"},
                {"t": 1.35, "type": "tap", "key": "history-open-btn"},
                {"t": 2.00, "type": "key", "name": "Escape"},
                {"t": 2.65, "type": "tap", "key": "status-bottom-dock"},
                {"t": 3.25, "type": "tap", "key": "bottom-dock-tab-review"},
                {"t": 3.85, "type": "key", "name": "Escape"},
                {"t": 4.45, "type": "tap", "key": "status-word-count"},
                {"t": 5.05, "type": "key", "name": "Escape"},
                {"t": 5.65, "type": "tap", "key": "projection-control"},
                {"t": 6.25, "type": "key", "name": "Escape"},
            ],
            duration_secs=7.65,
            min_anim_secs=2.2,
            forbid_kinds=common_forbid + ("pop-in", "pop-out"),
            forbid_pairs=(
                ("*", "workbench-status-bar-region-"),
                ("*", "document-status/status-bar"),
                ("overshoot", "history-paper"),
            ),
            strip_start=0.14,
            strip_duration=0.36,
            strip_cols=3,
        ),
        Scenario(
            name="03-settings-stage",
            rel_file="note.md",
            theme="light",
            events=[
                {"t": 0.15, "type": "tap", "key": "activity-settings"},
                {"t": 0.70, "type": "tap", "key": "settings-nav-editor"},
                {"t": 1.15, "type": "move", "key": "settings-nav-plugins"},
                {"t": 1.45, "type": "tap", "key": "settings-nav-plugins"},
                {"t": 1.90, "type": "key", "name": "Escape"},
            ],
            duration_secs=3.2,
            min_anim_secs=0.45,
            forbid_kinds=common_forbid + ("ink-overlap",),
            forbid_pairs=(
                ("jump", "settings-nav-rail"),
                ("pop-in", "settings-card-"),
                ("pop-out", "settings-card-"),
                ("pop-in", "settings-section"),
                ("pop-out", "settings-section"),
                ("cut-exit", "settings-section"),
            ),
            strip_start=0.12,
            strip_duration=0.60,
            strip_cols=3,
        ),
        Scenario(
            name="04-problems-drawer",
            rel_file="warn.md",
            theme="dark",
            events=[
                {"t": 0.35, "type": "tap", "key": "status-bottom-dock"},
                {"t": 1.15, "type": "tap", "key": "problems-drawer-close"},
            ],
            duration_secs=2.6,
            min_anim_secs=0.40,
            forbid_kinds=common_forbid + ("pop-in", "pop-out", "cut-exit"),
            forbid_pairs=viewport_no_jump,
            strip_start=0.34,
            strip_duration=0.40,
            strip_cols=3,
        ),
        Scenario(
            name="05-dialog-and-hover",
            rel_file="note.md",
            theme="dark",
            events=[
                {"t": 0.15, "type": "move", "key": "activity-files"},
                {"t": 0.35, "type": "move", "key": "activity-search"},
                {"t": 0.55, "type": "tap", "key": "editor"},
                {"t": 0.70, "type": "type", "text": "x", "every": 0.04},
                {"t": 0.95, "type": "key", "name": "w", "cmd": True},
                {"t": 1.65, "type": "key", "name": "Escape"},
            ],
            duration_secs=3.1,
            min_anim_secs=0.55,
            forbid_kinds=common_forbid + ("pop-in", "pop-out", "cut-exit"),
            forbid_pairs=(
                ("pop-in", "unsaved-prompt-"),
                ("pop-out", "unsaved-prompt-"),
                ("jump", "status-word-count"),
            ),
            require_tracks=("unsaved-prompt-cancel",),
            auto_save_off=True,
            strip_start=0.92,
            strip_duration=0.40,
            strip_cols=3,
        ),
    ]


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Run Rune motion_gate + --trace checks across Pica's core UI transitions."
    )
    parser.add_argument(
        "--build",
        action="store_true",
        help="Build `pica-desktop --features tooling` before running checks.",
    )
    parser.add_argument(
        "--bin",
        type=Path,
        default=Path("target/debug/pica-desktop"),
        help="Path to the `pica-desktop` binary built with `--features tooling`.",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=None,
        help="Optional directory to persist gate reports, traces, and strips.",
    )
    parser.add_argument(
        "--strips",
        action="store_true",
        help="Sample each transition window into a 1x contact sheet while checking the full scenario.",
    )
    parser.add_argument(
        "--fps",
        type=int,
        default=120,
        help="Virtual clock frame rate (default: 120, matching Rune motion_gate calibration).",
    )
    parser.add_argument(
        "--scenario",
        type=str,
        default="",
        help="Run only scenarios whose name contains this substring.",
    )
    args = parser.parse_args()
    if args.fps <= 0:
        parser.error("--fps must be positive")

    if args.build:
        build_cmd = [
            "cargo",
            "build",
            "--locked",
            "-p",
            "pica-desktop",
            "--bin",
            "pica-desktop",
            "--features",
            "tooling",
        ]
        res = subprocess.run(build_cmd, check=False)
        if res.returncode != 0:
            return res.returncode

    if not args.bin.exists():
        print(
            f"error: {args.bin} does not exist; pass --build or build with "
            "`cargo build --locked -p pica-desktop --features tooling`",
            file=sys.stderr,
        )
        return 2

    scenarios = [s for s in default_scenarios() if args.scenario in s.name]
    if not scenarios:
        print(f"error: no scenario matched --scenario={args.scenario!r}", file=sys.stderr)
        return 2

    with tempfile.TemporaryDirectory(prefix="pica-motion-") as tmp:
        tmp_path = Path(tmp)
        out_dir = args.out_dir or (tmp_path / "out")
        out_dir.mkdir(parents=True, exist_ok=True)

        ws = tmp_path / "workspace"
        ws.mkdir()
        (ws / "note.md").write_text(MOTION_DOC_MD, encoding="utf-8")
        (ws / "warn.md").write_text(WARN_DOC_MD, encoding="utf-8")

        cfg_dir = tmp_path / "cfg"
        write_settings(cfg_dir, "zh-CN")
        data_dir = tmp_path / "data"
        cache_dir = tmp_path / "cache"

        failures = 0
        for scenario in scenarios:
            ok, log, m = run_scenario(
                args.bin,
                ws,
                cfg_dir,
                data_dir,
                cache_dir,
                out_dir,
                scenario,
                args.fps,
                args.strips,
            )
            status = "ok  " if ok else "FAIL"
            anim = "-" if m.anim_frames is None else str(m.anim_frames)
            rest = "-" if m.rest_frames is None else str(m.rest_frames)
            p99 = "-" if m.p99_ms is None else f"{m.p99_ms:.2f}ms"
            print(
                f"{status}  {scenario.name:<24} "
                f"anim={anim:<4} rest={rest:<4} p99={p99:<8} "
                f"gate_rows={len(m.findings)}"
            )
            if not ok:
                failures += 1
                print(f"  {log}", file=sys.stderr)

        if failures:
            print(f"{failures} motion check(s) failed (artifacts in {out_dir})", file=sys.stderr)
            return 1
        print(
            f"ok    all {len(scenarios)} Pica motion checks passed via Rune motion_gate ({out_dir})"
        )
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
