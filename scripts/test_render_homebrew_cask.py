"""Unit tests for scripts/render_homebrew_cask.py."""

from __future__ import annotations

import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import render_homebrew_cask  # noqa: E402


class RenderHomebrewCaskTests(unittest.TestCase):
    def test_renders_valid_arm64_cask_from_sidecar(self) -> None:
        sha_arm = "a" * 64
        with tempfile.TemporaryDirectory() as tmp:
            d = pathlib.Path(tmp)
            (d / "Pica-1.0.4-arm64.dmg.sha256").write_text(
                f"{sha_arm}  Pica-1.0.4-arm64.dmg\n", encoding="ascii"
            )
            a = render_homebrew_cask.read_sidecar_sha(
                d / "Pica-1.0.4-arm64.dmg.sha256", "Pica-1.0.4-arm64.dmg"
            )
            rb = render_homebrew_cask.render_cask("1.0.4", a)
            self.assertIn('version "1.0.4"', rb)
            self.assertIn(f'sha256 "{sha_arm}"', rb)
            self.assertIn("Pica-#{version}-arm64.dmg", rb)
            self.assertIn("depends_on arch: :arm64", rb)
            self.assertNotIn("intel:", rb)
            self.assertIn("strategy :github_latest", rb)
            self.assertIn("depends_on macos: :monterey", rb)
            self.assertIn("postflight_steps do", rb)
            self.assertIn('run "/usr/bin/xattr"', rb)
            self.assertIn('"{{appdir}}/Pica.app"', rb)
            self.assertIn("must_succeed: false", rb)
            self.assertIn('uninstall quit: "io.github.isitlive.pica"', rb)
            self.assertIn("~/Library/Preferences/io.github.isitlive.pica.plist", rb)
            self.assertIn("Pica.app/Contents/MacOS/pica", rb)
            # Ensure none of the deprecated Homebrew 7.x stanzas or legacy plist IDs creep back in.
            self.assertNotIn("verified:", rb)
            self.assertNotIn('">= :monterey"', rb)
            self.assertNotIn("postflight do", rb)
            self.assertNotIn("system_command", rb)
            self.assertNotIn("dev.pica.desktop.plist", rb)


if __name__ == "__main__":
    unittest.main()
