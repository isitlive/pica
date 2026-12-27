#!/usr/bin/env python3
"""Single-pass mechanical repository guards for the Pica workspace.

Merges the former file-budget, architecture-purity, and UI-invariant scanners
into one deterministic, zero-dependency pass over `crates/*/src` and `apps/*/src`:

  1. Dead-code hygiene: zero module-level `allow(dead_code)` plus monotonic
     item-level suppression ratchet (`scripts/file-budget-ratchet.json`).
  2. File line budget: new production `.rs` files <= 700 lines; legacy files
     recorded in the ratchet JSON may only shrink.
  3. Inline test budget: at most 200 lines of inline `#[cfg(test)] mod { ... }`
     per production file.
  4. Pure Sans-IO cores: zero `std::{fs,net,process,thread}` or wall-clock
     calls inside declared pure core files/directories.
  5. Single-writer persistence: critical persisted state/config files may only
     be written inside their declared owner modules.
  6. Active UI redlines (hard 0 in production `crates/pica-ui/src/`):
     bare-document-scroll, incomplete-on-drag, ignored-spawn, backdrop-blur,
     raw-block-index-canvas-key, sync-math-in-blocks,
     snapshot-cache-clear-in-ipc, unchecked-replace-from-disk,
     hover-shadows-group-opacity.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import re
import sys
from typing import Any

DEFAULT_MAX_LINES = 700
DEFAULT_MAX_INLINE_TEST_LINES = 200
DEFAULT_RATCHET_REL = Path("scripts/file-budget-ratchet.json")

TEST_ONLY_DIRS = frozenset({"tests", "benches", "examples", "layout_audit"})
TEST_ONLY_FILES = frozenset(
    {
        "tests.rs",
        "test_support.rs",
        "input_runtime.rs",
        "sidecar_ui_tests.rs",
        "full_parity_tests.rs",
        "perf_tests.rs",
    }
)
GENERATED_FILES = frozenset({"plugin_contract_gen.rs", "entities_table.rs"})

PURE_SANS_IO_TARGETS: tuple[str, ...] = (
    "crates/pica-buffer/src/",
    "crates/pica-editor/src/",
    "crates/pica-workbench/src/write_gate.rs",
)

FORBIDDEN_IO_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("std::fs", re.compile(r"\bstd::fs\b")),
    ("std::net", re.compile(r"\bstd::net\b")),
    ("std::process", re.compile(r"\bstd::process\b")),
    ("std::thread", re.compile(r"\bstd::thread\b")),
    ("Instant::now", re.compile(r"\bInstant::now\s*\(")),
    ("SystemTime::now", re.compile(r"\bSystemTime::now\s*\(")),
)

SINGLE_WRITER_OWNERS: dict[str, frozenset[str]] = {
    "settings.toml": frozenset({"crates/pica-settings/src/store.rs"}),
    "state.toml": frozenset({"crates/pica-settings/src/state.rs"}),
    "session.toml": frozenset({"crates/pica-settings/src/session.rs"}),
    "usage_stats.json": frozenset({"crates/pica-ui/src/usage_stats/host.rs"}),
    "notebook_window.json": frozenset({"crates/pica-ui/src/persistence.rs"}),
    "plugin-approvals.json": frozenset({"crates/pica-workbench/src/plugin_security/store.rs"}),
    ".pica-sync.toml": frozenset({"crates/pica-sync/src/model.rs"}),
    "sync-state.json": frozenset({"crates/pica-sync/src/engine.rs"}),
    "sync-index.json": frozenset({"crates/pica-sync/src/engine.rs"}),
}

WRITE_CALL_RE = re.compile(
    r"\b(?:write_atomic|try_write_atomic|write_atomic_synced|write_atomic_checked|"
    r"std::fs::write|fs::write|File::create|OpenOptions::new)\b"
)
MOD_DECL_RE = re.compile(r"^(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\b")
DEAD_CODE_ALLOW_RE = re.compile(r"\ballow\s*\([^)]*\bdead_code\b", re.DOTALL)

BARE_DOC_SCROLL_RE = re.compile(r'scroll_to_[a-z_]+\(\s*"document-scroll"')
IGNORED_SPAWN_RE = re.compile(r"\blet\s+_\s*=\s*(?:[A-Za-z0-9_]+::)*spawn\s*\(")
ON_DRAG_CLOSURE_RE = re.compile(r"\.on_drag\(\s*(?:move\s*)?\|")
BACKDROP_BLUR_RE = re.compile(r"\.backdrop_blur\s*\(")
RAW_BLOCK_INDEX_KEY_RE = re.compile(
    r'\bindexed_leaf_key\s*\(|"[^"]*\bvrow-\{[^}]*\}-\{(?:index|block_index|blk_idx)\}"'
    r'|"[^"]*\bleaf-b\{|\bblock_key\s*\(\s*ctx\.id'
)
SYNC_MATH_IN_BLOCKS_RE = re.compile(
    r"\blookup_immediate\s*\(|\bblock_math_element_styled_immediate\s*\("
    r"|\bblock_math_preview_immediate\s*\("
    r"|\binline_math_(?:box|image)_sized_mode\s*\([^;]*,\s*true\s*,?\s*\)"
)
SNAPSHOT_CACHE_CLEAR_RE = re.compile(r"snapshot_cache\s*\.\s*borrow_mut\s*\(\s*\)\s*\.\s*clear\s*\(")
REPLACE_FROM_DISK_RE = re.compile(r"\.\s*replace_from_disk\s*\(")
HOVER_CALL_RE = re.compile(r"\.\s*hover\s*\(")
CHILD_CALL_RE = re.compile(r"\.\s*child(?:ren)?\s*\(")

UI_RULE_REMEDIATION: dict[str, tuple[str, str]] = {
    "bare-document-scroll": (
        "#546/#549",
        'Use pane-scoped `win.active_scroll_key()` instead of bare `"document-scroll"`.',
    ),
    "incomplete-on-drag": (
        "#550",
        "Handle both `Phase::Up` and `drag.cancelled()` inside `.on_drag(...)`.",
    ),
    "ignored-spawn": (
        "#551",
        "Route background tasks through `TaskSlot` / `ProgressTaskSlot` in `async_slot.rs`.",
    ),
    "backdrop-blur": (
        "#500/#583",
        "Keep every surface strictly opaque/tonal with zero `.backdrop_blur(...)`.",
    ),
    "raw-block-index-canvas-key": (
        "#599",
        "Use `stable_block_key`, `stable_leaf_key`, or `virtual_row_key_stable` from `DocStableIds`.",
    ),
    "sync-math-in-blocks": (
        "#599",
        "Use async `MathStore::lookup` / `immediate = false` in `view/blocks/`.",
    ),
    "snapshot-cache-clear-in-ipc": (
        "#599",
        "Never call `snapshot_cache.borrow_mut().clear()` in `ipc_save/`; rely on incremental updates.",
    ),
    "unchecked-replace-from-disk": (
        "#599",
        "Pair `.replace_from_disk(...)` with `invalidate_tracked_dependents` or `notify_windows_doc_reloaded`.",
    ),
    "hover-shadows-group-opacity": (
        "#594",
        "Attach `.group_opacity(...)` directly to the hovered node instead of a nested `.child(...)`.",
    ),
}


@dataclass(frozen=True)
class UiFinding:
    rule: str
    rel_path: str
    line: int
    snippet: str


def is_test_only_rust_file(path: Path) -> bool:
    if any(part in TEST_ONLY_DIRS for part in path.parts):
        return True
    name = path.name
    return name in TEST_ONLY_FILES or name.endswith("_tests.rs")


def is_generated_rust_file(path: Path) -> bool:
    return path.name in GENERATED_FILES


def iter_production_rust_files(repo_root: Path, *, include_generated: bool = True) -> list[Path]:
    found: list[Path] = []
    for base_name in ("crates", "apps"):
        base = repo_root / base_name
        if not base.is_dir():
            continue
        for crate_dir in sorted(base.iterdir()):
            src_dir = crate_dir / "src"
            if not src_dir.is_dir():
                continue
            for path in sorted(src_dir.rglob("*.rs")):
                if is_test_only_rust_file(path):
                    continue
                if not include_generated and is_generated_rust_file(path):
                    continue
                found.append(path)
    return found


def lex_rust(src: str) -> tuple[str, str]:
    """Single-pass Rust lexer preserving 1:1 offsets and line numbers.

    Returns `(no_comments_no_strings, no_comments_keep_strings)`.
    """
    no_str: list[str] = []
    keep_str: list[str] = []
    i = 0
    n = len(src)

    def push_blank(ch: str) -> None:
        val = "\n" if ch == "\n" else " "
        no_str.append(val)
        keep_str.append(val)

    while i < n:
        ch = src[i]
        # Line comment `// ...`
        if ch == "/" and i + 1 < n and src[i + 1] == "/":
            while i < n and src[i] != "\n":
                push_blank(src[i])
                i += 1
            continue
        # Nested block comment `/* ... */`
        if ch == "/" and i + 1 < n and src[i + 1] == "*":
            depth = 1
            no_str.append("  ")
            keep_str.append("  ")
            i += 2
            while i < n and depth > 0:
                if src[i] == "/" and i + 1 < n and src[i + 1] == "*":
                    depth += 1
                    no_str.append("  ")
                    keep_str.append("  ")
                    i += 2
                elif src[i] == "*" and i + 1 < n and src[i + 1] == "/":
                    depth -= 1
                    no_str.append("  ")
                    keep_str.append("  ")
                    i += 2
                else:
                    push_blank(src[i])
                    i += 1
            continue
        # Raw string: r#"..."#, br#"..."#, cr#"..."#
        raw_prefix = 0
        prev_ident = i > 0 and (src[i - 1].isalnum() or src[i - 1] == "_")
        if not prev_ident:
            if ch == "r":
                raw_prefix = 1
            elif ch in ("b", "c") and i + 1 < n and src[i + 1] == "r":
                raw_prefix = 2
        if raw_prefix:
            j = i + raw_prefix
            hashes = 0
            while j < n and src[j] == "#":
                hashes += 1
                j += 1
            if j < n and src[j] == '"':
                end_pat = '"' + ("#" * hashes)
                end_idx = src.find(end_pat, j + 1)
                end_pos = n if end_idx == -1 else end_idx + len(end_pat)
                seg = src[i:end_pos]
                keep_str.append(seg)
                no_str.append("".join("\n" if c == "\n" else " " for c in seg))
                i = end_pos
                continue
        # Normal string `"..."`
        if ch == '"':
            keep_str.append('"')
            no_str.append(" ")
            i += 1
            while i < n:
                if src[i] == "\\" and i + 1 < n:
                    keep_str.append(src[i : i + 2])
                    no_str.append(" ")
                    no_str.append("\n" if src[i + 1] == "\n" else " ")
                    i += 2
                elif src[i] == '"':
                    keep_str.append('"')
                    no_str.append(" ")
                    i += 1
                    break
                else:
                    keep_str.append(src[i])
                    no_str.append("\n" if src[i] == "\n" else " ")
                    i += 1
            continue
        # Char literal `'x'`, `'\n'` (preserve lifetimes like `'a`)
        if ch == "'":
            if i + 2 < n and src[i + 1] == "\\":
                j = i + 2
                while j < n and src[j] != "'" and src[j] != "\n":
                    j += 1
                if j < n and src[j] == "'":
                    seg = src[i : j + 1]
                    keep_str.append(seg)
                    no_str.append(" " * len(seg))
                    i = j + 1
                    continue
            elif i + 2 < n and src[i + 2] == "'" and src[i + 1] != "\n":
                keep_str.append(src[i : i + 3])
                no_str.append("   ")
                i += 3
                continue
        no_str.append(ch)
        keep_str.append(ch)
        i += 1

    return "".join(no_str), "".join(keep_str)


def _find_matching_bracket(clean: str, open_idx: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    n = len(clean)
    i = open_idx
    while i < n:
        ch = clean[i]
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return -1


def _skip_ws_and_outer_attrs(clean: str, idx: int) -> int:
    n = len(clean)
    i = idx
    while i < n:
        while i < n and clean[i].isspace():
            i += 1
        if i + 1 < n and clean[i] == "#" and clean[i + 1] == "[":
            close = _find_matching_bracket(clean, i + 1, "[", "]")
            if close == -1:
                return n
            i = close + 1
            continue
        break
    return i


def _is_cfg_test_attr(attr_body: str) -> bool:
    compact = re.sub(r"\s+", "", attr_body)
    if compact == "cfg(test)":
        return True
    if not (compact.startswith("cfg(all(") and compact.endswith("))")):
        return False
    inner = compact[len("cfg(all(") : -2]
    parts: list[str] = []
    depth = 0
    start = 0
    for idx, ch in enumerate(inner):
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth = max(0, depth - 1)
        elif ch == "," and depth == 0:
            parts.append(inner[start:idx])
            start = idx + 1
    parts.append(inner[start:])
    return "test" in parts


def find_inline_cfg_test_mod_spans(clean: str) -> list[tuple[int, int, int, int]]:
    spans: list[tuple[int, int, int, int]] = []
    n = len(clean)
    i = 0
    while i < n:
        pos = clean.find("#[", i)
        if pos == -1:
            break
        close = _find_matching_bracket(clean, pos + 1, "[", "]")
        if close == -1:
            break
        if not _is_cfg_test_attr(clean[pos + 2 : close]):
            i = close + 1
            continue
        after = _skip_ws_and_outer_attrs(clean, close + 1)
        if not MOD_DECL_RE.match(clean[after:]):
            i = close + 1
            continue
        k = after
        found: str | None = None
        while k < n:
            if clean[k] in (";", "{"):
                found = clean[k]
                break
            k += 1
        if found != "{":
            i = (k + 1) if k < n else n
            continue
        end_brace = _find_matching_bracket(clean, k, "{", "}")
        if end_brace == -1:
            end_brace = n - 1
        start_line = clean.count("\n", 0, pos) + 1
        end_line = clean.count("\n", 0, end_brace) + 1
        spans.append((pos, end_brace + 1, start_line, end_line))
        i = end_brace + 1
    return spans


def mask_spans(text: str, spans: list[tuple[int, int, int, int]]) -> str:
    if not spans:
        return text
    out: list[str] = []
    pos = 0
    for start, end, _, _ in spans:
        if start > pos:
            out.append(text[pos:start])
        out.append("".join("\n" if ch == "\n" else " " for ch in text[start:end]))
        pos = end
    if pos < len(text):
        out.append(text[pos:])
    return "".join(out)


def _in_any_span(idx: int, spans: list[tuple[int, int, int, int]]) -> bool:
    return any(start <= idx < end for start, end, _, _ in spans)


def _extract_balanced_call(text: str, open_paren_idx: int) -> str:
    depth = 0
    i = open_paren_idx
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return text[open_paren_idx : i + 1]
        i += 1
    return text[open_paren_idx:]


def _scan_dead_code(
    rel: str, clean: str, spans: list[tuple[int, int, int, int]]
) -> tuple[list[tuple[str, int, str]], list[tuple[str, int]]]:
    mod_viols: list[tuple[str, int, str]] = []
    items: list[tuple[str, int]] = []
    n = len(clean)
    i = 0
    while i < n:
        pos = clean.find("#", i)
        if pos == -1:
            break
        is_inner = pos + 2 < n and clean[pos + 1] == "!" and clean[pos + 2] == "["
        is_outer = pos + 1 < n and clean[pos + 1] == "["
        if not (is_inner or is_outer):
            i = pos + 1
            continue
        bracket_idx = pos + 2 if is_inner else pos + 1
        close = _find_matching_bracket(clean, bracket_idx, "[", "]")
        if close == -1:
            break
        i = close + 1
        if _in_any_span(pos, spans):
            continue
        if not DEAD_CODE_ALLOW_RE.search(clean[bracket_idx + 1 : close]):
            continue
        line_no = clean.count("\n", 0, pos) + 1
        if is_inner:
            mod_viols.append((rel, line_no, "inner crate/module `#![allow(dead_code)]`"))
        elif MOD_DECL_RE.match(clean[_skip_ws_and_outer_attrs(clean, close + 1) :]):
            mod_viols.append((rel, line_no, "module-level `#[allow(dead_code)]` on `mod` declaration"))
        else:
            items.append((rel, line_no))
    return mod_viols, items


def _scan_pure_core(rel: str, prod_code: str) -> list[str]:
    errs: list[str] = []
    for label, pattern in FORBIDDEN_IO_PATTERNS:
        for match in pattern.finditer(prod_code):
            ln = prod_code.count("\n", 0, match.start()) + 1
            errs.append(
                f"[PURITY FAIL:pure-core-io] {rel}:{ln}\n"
                f"- actual: forbidden `{label}` inside pure Sans-IO core\n"
                "- remediation: move I/O/thread/wall-clock calls to the outer host shell."
            )
    return errs


def _scan_single_writer(rel: str, prod_keep_str: str) -> list[str]:
    if not WRITE_CALL_RE.search(prod_keep_str):
        return []
    errs: list[str] = []
    lines = prod_keep_str.splitlines()
    for filename, owners in SINGLE_WRITER_OWNERS.items():
        if rel in owners:
            continue
        needle = f'"{filename}"'
        for idx, line in enumerate(lines, start=1):
            if needle not in line:
                continue
            window = "\n".join(lines[max(0, idx - 13) : min(len(lines), idx + 12)])
            if WRITE_CALL_RE.search(window):
                owner_list = ", ".join(sorted(owners))
                errs.append(
                    f"[PURITY FAIL:single-writer] {rel}:{idx}\n"
                    f"- actual: direct write near `{filename}` outside declared single writer ({owner_list})\n"
                    f"- remediation: route writes to `{filename}` exclusively through {owner_list}."
                )
    return errs


def _scan_ui_file(rel: str, raw_lines: list[str], prod_code: str, prod_keep_str: str) -> list[UiFinding]:
    findings: list[UiFinding] = []

    def add(rule: str, text: str, offset: int) -> None:
        ln = text.count("\n", 0, offset) + 1
        snippet = raw_lines[ln - 1].strip() if ln <= len(raw_lines) else ""
        findings.append(UiFinding(rule=rule, rel_path=rel, line=ln, snippet=snippet))

    for m in BARE_DOC_SCROLL_RE.finditer(prod_keep_str):
        add("bare-document-scroll", prod_keep_str, m.start())
    for m in IGNORED_SPAWN_RE.finditer(prod_code):
        add("ignored-spawn", prod_code, m.start())
    for m in ON_DRAG_CLOSURE_RE.finditer(prod_code):
        open_paren = prod_code.find("(", m.start())
        body = _extract_balanced_call(prod_code, open_paren)
        if not ("Phase::Up" in body and ".cancelled()" in body):
            add("incomplete-on-drag", prod_code, m.start())
    for m in BACKDROP_BLUR_RE.finditer(prod_code):
        add("backdrop-blur", prod_code, m.start())

    if (
        "crates/pica-ui/src/view/document/" in rel
        or "crates/pica-ui/src/view/blocks/" in rel
        or "crates/pica-ui/src/view/leaves/" in rel
    ):
        for m in RAW_BLOCK_INDEX_KEY_RE.finditer(prod_keep_str):
            add("raw-block-index-canvas-key", prod_keep_str, m.start())

    if "crates/pica-ui/src/view/blocks/" in rel and not rel.endswith("math_wrappers.rs"):
        for m in SYNC_MATH_IN_BLOCKS_RE.finditer(prod_code):
            add("sync-math-in-blocks", prod_code, m.start())

    if "crates/pica-ui/src/workbench_host/ipc_save/" in rel:
        for m in SNAPSHOT_CACHE_CLEAR_RE.finditer(prod_code):
            add("snapshot-cache-clear-in-ipc", prod_code, m.start())

    for m in REPLACE_FROM_DISK_RE.finditer(prod_code):
        if (
            "invalidate_tracked_dependents(" not in prod_code
            and "notify_windows_doc_reloaded(" not in prod_code
        ):
            add("unchecked-replace-from-disk", prod_code, m.start())

    for m in CHILD_CALL_RE.finditer(prod_code):
        open_paren = prod_code.find("(", m.start())
        child_body = _extract_balanced_call(prod_code, open_paren)
        if ".group_opacity(" not in child_body:
            continue
        stmt_start = prod_code.rfind(";", 0, m.start()) + 1
        stmt_end = prod_code.find(";", open_paren + len(child_body))
        if stmt_end == -1:
            stmt_end = len(prod_code)
        outer_prefix = prod_code[stmt_start : m.start()]
        outer_suffix = prod_code[open_paren + len(child_body) : stmt_end]
        if HOVER_CALL_RE.search(outer_prefix) or HOVER_CALL_RE.search(outer_suffix):
            add("hover-shadows-group-opacity", prod_code, m.start())

    return findings


def _is_pure_target(rel: str) -> bool:
    return any(
        rel.startswith(target) if target.endswith("/") else rel == target
        for target in PURE_SANS_IO_TARGETS
    )


def scan_repo(
    repo_root: Path,
    max_inline_test_lines: int = DEFAULT_MAX_INLINE_TEST_LINES,
) -> dict[str, Any]:
    line_counts: dict[str, int] = {}
    mod_dc_viols: list[tuple[str, int, str]] = []
    item_dc: list[tuple[str, int]] = []
    inline_test_errs: list[str] = []
    purity_errs: list[str] = []
    ui_findings: list[UiFinding] = []

    for path in iter_production_rust_files(repo_root, include_generated=True):
        rel = path.relative_to(repo_root).as_posix()
        src = path.read_text(encoding="utf-8")
        raw_lines = src.splitlines()
        clean, keep_str = lex_rust(src)
        spans = find_inline_cfg_test_mod_spans(clean)

        inline_lines = sum(end_line - start_line + 1 for _, _, start_line, end_line in spans)
        if inline_lines > max_inline_test_lines:
            inline_test_errs.append(
                f"[inline-tests] {rel}: {inline_lines} inline `#[cfg(test)]` lines exceeds "
                f"red line of {max_inline_test_lines}. Externalize to a sibling `*_tests.rs` file."
            )

        if not is_generated_rust_file(path):
            line_counts[rel] = len(raw_lines)
            mv, iv = _scan_dead_code(rel, clean, spans)
            mod_dc_viols.extend(mv)
            item_dc.extend(iv)

        prod_code = mask_spans(clean, spans)
        prod_keep_str = mask_spans(keep_str, spans)

        if _is_pure_target(rel):
            purity_errs.extend(_scan_pure_core(rel, prod_code))
        purity_errs.extend(_scan_single_writer(rel, prod_keep_str))

        if rel.startswith("crates/pica-ui/src/"):
            ui_findings.extend(_scan_ui_file(rel, raw_lines, prod_code, prod_keep_str))

    return {
        "line_counts": line_counts,
        "mod_dc_viols": mod_dc_viols,
        "item_dc": item_dc,
        "inline_test_errs": inline_test_errs,
        "purity_errs": purity_errs,
        "ui_findings": ui_findings,
    }


def load_ratchet(ratchet_path: Path) -> dict[str, Any]:
    if not ratchet_path.is_file():
        return {
            "default_max_lines": DEFAULT_MAX_LINES,
            "max_inline_test_lines": DEFAULT_MAX_INLINE_TEST_LINES,
            "max_item_allow_dead_code": 0,
            "file_line_ratchets": {},
        }
    return json.loads(ratchet_path.read_text(encoding="utf-8"))


def update_ratchet(
    repo_root: Path, ratchet_path: Path, *, allow_increase: bool = False
) -> tuple[bool, list[str], dict[str, Any]]:
    existed = ratchet_path.is_file()
    existing = load_ratchet(ratchet_path)
    default_max = int(existing.get("default_max_lines", DEFAULT_MAX_LINES))
    max_inline = int(existing.get("max_inline_test_lines", DEFAULT_MAX_INLINE_TEST_LINES))
    old_dc = int(existing.get("max_item_allow_dead_code", 0)) if existed else None
    old_files: dict[str, int] = dict(existing.get("file_line_ratchets", {}))

    scan = scan_repo(repo_root, max_inline)
    actual_lines: dict[str, int] = scan["line_counts"]
    actual_dc = len(scan["item_dc"])

    errors: list[str] = []
    if old_dc is not None and actual_dc > old_dc and not allow_increase:
        errors.append(
            f"refusing to raise max_item_allow_dead_code ({old_dc} -> {actual_dc}) without --allow-increase"
        )
        new_dc = old_dc
    else:
        new_dc = actual_dc if (old_dc is None or allow_increase) else min(old_dc, actual_dc)

    new_files: dict[str, int] = {}
    for rel, lines in sorted(actual_lines.items()):
        if lines <= default_max:
            continue
        if rel in old_files:
            old_cap = int(old_files[rel])
            if lines > old_cap and not allow_increase:
                errors.append(
                    f"refusing to raise ratchet for {rel} ({old_cap} -> {lines}) without --allow-increase"
                )
                new_files[rel] = old_cap
            else:
                new_files[rel] = lines if allow_increase else min(old_cap, lines)
        elif not existed or allow_increase:
            new_files[rel] = lines
        else:
            errors.append(
                f"refusing to add new >{default_max}-line file {rel} ({lines} lines) without --allow-increase"
            )

    updated = {
        "default_max_lines": default_max,
        "max_inline_test_lines": max_inline,
        "max_item_allow_dead_code": new_dc,
        "file_line_ratchets": new_files,
    }
    if errors:
        return False, errors, updated
    ratchet_path.parent.mkdir(parents=True, exist_ok=True)
    ratchet_path.write_text(json.dumps(updated, indent=2) + "\n", encoding="utf-8")
    return True, [], updated


def run_all_checks(repo_root: Path, ratchet_path: Path) -> tuple[bool, list[str], list[str], dict[str, int]]:
    if not ratchet_path.is_file():
        return (
            False,
            [
                f"missing ratchet file: {ratchet_path.relative_to(repo_root).as_posix()} "
                "(generate with `python3 -I scripts/check-repo-guards.py --update-ratchet --allow-increase`)"
            ],
            [],
            {},
        )

    ratchet = load_ratchet(ratchet_path)
    default_max = int(ratchet.get("default_max_lines", DEFAULT_MAX_LINES))
    max_inline = int(ratchet.get("max_inline_test_lines", DEFAULT_MAX_INLINE_TEST_LINES))
    max_dc = int(ratchet.get("max_item_allow_dead_code", 0))
    recorded: dict[str, int] = dict(ratchet.get("file_line_ratchets", {}))

    scan = scan_repo(repo_root, max_inline)
    errors: list[str] = []
    notes: list[str] = []

    for rel, line_no, reason in scan["mod_dc_viols"]:
        errors.append(f"[dead-code] {rel}:{line_no}: forbidden {reason}")

    dc_count = len(scan["item_dc"])
    if dc_count > max_dc:
        counts_by_file: dict[str, int] = {}
        for rel, _ in scan["item_dc"]:
            counts_by_file[rel] = counts_by_file.get(rel, 0) + 1
        top = ", ".join(
            f"{rel} ({cnt})"
            for rel, cnt in sorted(counts_by_file.items(), key=lambda kv: (-kv[1], kv[0]))[:8]
        )
        errors.append(
            f"[dead-code] item-level `allow(dead_code)` count is {dc_count}, exceeding ratchet {max_dc} (top: {top})"
        )
    elif dc_count < max_dc:
        notes.append(
            f"[dead-code] item-level `allow(dead_code)` dropped to {dc_count} (ratchet {max_dc}); "
            "tighten with `python3 -I scripts/check-repo-guards.py --update-ratchet`"
        )

    line_counts: dict[str, int] = scan["line_counts"]
    shrinkable = 0
    for rel, lines in sorted(line_counts.items()):
        if rel in recorded:
            cap = int(recorded[rel])
            if lines > cap:
                errors.append(
                    f"[file-budget] {rel}: {lines} lines exceeds ratchet cap {cap} (+{lines - cap})."
                )
            elif lines < cap:
                shrinkable += 1
        elif lines > default_max:
            errors.append(
                f"[file-budget] {rel}: {lines} lines exceeds new-file budget of {default_max} (+{lines - default_max})."
            )
    removed = sum(1 for rel in recorded if rel not in line_counts)
    if shrinkable or removed:
        notes.append(
            f"[file-budget] {shrinkable} ratcheted file(s) shrunk and {removed} removed; "
            "tighten with `python3 -I scripts/check-repo-guards.py --update-ratchet`"
        )

    errors.extend(scan["inline_test_errs"])
    errors.extend(scan["purity_errs"])

    by_rule: dict[str, list[UiFinding]] = {rule: [] for rule in UI_RULE_REMEDIATION}
    for f in scan["ui_findings"]:
        by_rule[f.rule].append(f)
    for rule, (issue, remediation) in UI_RULE_REMEDIATION.items():
        items = by_rule[rule]
        if items:
            errors.append(f"FAIL  [{rule}] count {len(items)} exceeds 0 (tracked in {issue}):")
            for item in items:
                errors.append(f"        {item.rel_path}:{item.line}: {item.snippet}")
            errors.append(f"      - remediation: {remediation}")

    stats = {
        "production_files": len(line_counts),
        "ratcheted_files": len(recorded),
        "ge_1500_files": sum(1 for n in line_counts.values() if n >= 1500),
        "item_allow_dead_code": dc_count,
    }
    return len(errors) == 0, errors, notes, stats


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--repo-root",
        "--root",
        dest="repo_root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Repository root directory",
    )
    parser.add_argument(
        "--ratchet",
        type=Path,
        default=None,
        help="Path to ratchet JSON",
    )
    parser.add_argument(
        "--update-ratchet",
        action="store_true",
        help="Tighten ratchet JSON to current counts (refuses increases without --allow-increase)",
    )
    parser.add_argument(
        "--allow-increase",
        action="store_true",
        help="Allow adding or raising ratchet entries with --update-ratchet",
    )
    args = parser.parse_args(argv)
    repo_root = args.repo_root.resolve()
    ratchet_path = (args.ratchet or (repo_root / DEFAULT_RATCHET_REL)).resolve()

    if args.update_ratchet:
        ok, errs, updated = update_ratchet(repo_root, ratchet_path, allow_increase=args.allow_increase)
        if not ok:
            for err in errs:
                print(f"FAIL  {err}", file=sys.stderr)
            return 1
        print(
            f"ok    updated {ratchet_path.relative_to(repo_root).as_posix()} "
            f"({len(updated['file_line_ratchets'])} files > {updated['default_max_lines']}L, "
            f"max_item_allow_dead_code={updated['max_item_allow_dead_code']})"
        )
        return 0

    ok, errors, notes, stats = run_all_checks(repo_root, ratchet_path)
    for note in notes:
        print(f"note  {note}")
    for err in errors:
        print(err if err.startswith(("FAIL", " ", "-")) else f"FAIL  {err}", file=sys.stderr)
    if not ok:
        return 1
    print(
        f"ok    repo guards ({stats['production_files']} prod files, "
        f"{stats['ratcheted_files']} ratcheted > 700L, {stats['ge_1500_files']} >= 1500L, "
        f"{stats['item_allow_dead_code']} item allow(dead_code), "
        f"{len(PURE_SANS_IO_TARGETS)} pure Sans-IO cores, {len(SINGLE_WRITER_OWNERS)} single-writer files, "
        f"{len(UI_RULE_REMEDIATION)} UI redlines at 0)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
