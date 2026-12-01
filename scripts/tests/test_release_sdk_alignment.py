from __future__ import annotations

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from scripts import release_preflight as release


class ReleaseSdkAlignmentTests(unittest.TestCase):
    def check(self, api="2.10.1", core="2.11.6", include_api=True):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "src-tauri").mkdir()
            (root / "package.json").write_text(json.dumps({"name": "ccie-terminal", "version": "1.1.25"}))
            (root / "src-tauri/tauri.conf.json").write_text(json.dumps({
                "identifier": release.EXPECTED_IDENTIFIER, "version": "1.1.25",
                "bundle": {"macOS": {"minimumSystemVersion": "15.0"}},
                "plugins": {"updater": {"endpoints": [release.EXPECTED_ENDPOINT]}},
            }))
            (root / "src-tauri/Cargo.toml").write_text('[package]\nname="ccie-terminal"\nversion="1.1.25"\n')
            (root / "src-tauri/Cargo.lock").write_text(
                '[[package]]\nname="ccie-terminal"\nversion="1.1.25"\n'
                f'[[package]]\nname="tauri"\nversion="{core}"\nsource="registry+synthetic"\n'
            )
            (root / "bun.lock").write_text(
                '{\n"packages": {\n' + (f'"@tauri-apps/api": ["@tauri-apps/api@{api}", "", {{}}, "synthetic-integrity"],\n' if include_api else '') + '}\n}\n'
            )
            (root / "CHANGELOG.md").write_text('## [1.1.25] - 2026-12-01\n\nSynthetic notes.\n')
            with patch.object(release, "ROOT", root):
                return release.check_release(tag=None, latest_json=None, verify_git=False, check_changelog=True)

    def test_packaging_sdk_mismatch_is_rejected_before_native_build(self):
        with self.assertRaisesRegex(release.PreflightError, "SDK"):
            self.check()

    def test_matching_major_minor_with_different_patches_is_supported(self):
        self.assertEqual(self.check(api="2.11.1"), "1.1.25")

    def test_compatible_looking_but_unpatched_core_is_rejected(self):
        with self.assertRaises(release.PreflightError):
            self.check(api="2.10.1", core="2.10.1")

    def test_prerelease_core_does_not_satisfy_stable_security_floor(self):
        with self.assertRaises(release.PreflightError):
            self.check(api="2.11.1", core="2.11.6-rc.1")

    def test_missing_locked_frontend_api_fails_closed(self):
        with self.assertRaises(release.PreflightError):
            self.check(include_api=False)
