"""Regression tests for the local verification entry points, without a toolchain."""

from __future__ import annotations

import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch


SCRIPTS = Path(__file__).resolve().parent


@unittest.skipUnless(os.name == "posix" and shutil.which("bash"), "requires Bash")
class LocalCITests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        scripts = self.root / "scripts"
        scripts.mkdir()
        for name in ("check-fast.sh", "ci-local.sh"):
            shutil.copyfile(SCRIPTS / name, scripts / name)
        for name in ("check.sh", "test_install_macos.sh"):
            (scripts / name).touch()
        (self.root / "website/node_modules").mkdir(parents=True)
        for name in ("bash", "date", "dirname"):
            (self.root / name).symlink_to(shutil.which(name))
        self.stub("python3", "exit 0")
        self.stub("npm", 'echo "npm $*"')
        self.stub("cargo", '''
            [ "$1" = test ] || exit 0
            echo "$*"
            echo "test result: ok. ${PASSED:-1} passed; 0 failed; 0 ignored; 5 filtered out"
            exit "${TEST_EXIT:-0}"
        ''')

    def stub(self, name, body):
        path = self.root / name
        path.write_text("#!/bin/sh\n" + body + "\n", encoding="utf-8")
        path.chmod(0o755)

    def invoke(self, script, *args, **env):
        return subprocess.run(
            ["bash", f"scripts/{script}", *args], cwd=self.root,
            env={"PATH": str(self.root), "HOME": str(self.root), **env},
            capture_output=True, text=True,
        )

    def test_fast_requires_a_pass_for_each_exact_filter(self):
        result = self.invoke("check-fast.sh")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.count("--exact"), 4)
        self.assertIn("overlay_routing_handles_quick_open_and_escape -- --exact", result.stdout)
        empty = self.invoke("check-fast.sh", PASSED="0")
        self.assertNotEqual(empty.returncode, 0)
        self.assertIn("expected one passing test", empty.stderr)
        self.assertNotEqual(self.invoke("check-fast.sh", TEST_EXIT="1").returncode, 0)

    def test_docs_forces_one_build_on_either_tier(self):
        for tier in ("fast", "pr"):
            result = self.invoke("ci-local.sh", "--tier", tier, "--docs")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.count("npm --prefix website run docs:build"), 1)
        result = self.invoke("ci-local.sh", "--tier=fast")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("npm --prefix", result.stdout)


class MotionCheckTests(unittest.TestCase):
    def test_strip_window_preserves_full_timeline(self):
        motion = runpy.run_path(str(SCRIPTS / "pica-motion-check.py"))
        scene = motion["default_scenarios"]()[0]
        fps = 120
        frames = round(scene.duration_secs * fps)

        def simulate(cmd, **kwargs):
            Path(cmd[cmd.index("--trace") + 1]).write_bytes(b"trace")
            Path(kwargs["env"]["RUNE_MOTION_GATE"]).touch()
            if "--strip" in cmd:
                Path(cmd[cmd.index("--strip") + 1]).write_bytes(b"strip")
            stats = f"animating frames 180, at-rest frames {recorded - 181}, the window draws none"
            return subprocess.CompletedProcess(cmd, 0, stderr=stats)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for strips, recorded in ((False, frames), (True, frames), (True, frames - 1)):
                with patch.object(subprocess, "run", side_effect=simulate) as run:
                    ok, log, _ = motion["run_scenario"](
                        root / "pica", root, root, root, root, root, scene, fps, strips,
                    )
                self.assertEqual(ok, recorded == frames, log)
                if recorded != frames:
                    self.assertIn("scenario frames", log)
                cmd = run.call_args.args[0]
                if strips:
                    self.assertNotIn("--frames", cmd)
                    self.assertEqual(float(cmd[cmd.index("--start") + 1]), scene.strip_start)
                    self.assertEqual(float(cmd[cmd.index("--duration") + 1]), scene.strip_duration)
                    self.assertEqual(round(float(cmd[cmd.index("--at") + 1]) * fps), frames - 1)
                    self.assertEqual(int(cmd[cmd.index("--every") + 1]), 6)
                else:
                    self.assertNotIn("--strip", cmd)
                    self.assertEqual(int(cmd[cmd.index("--frames") + 1]), frames)
