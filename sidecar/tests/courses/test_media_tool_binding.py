"""Actual local system-helper launch; no encoder, source code, network or paid calls."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import unittest
from media_mock_fixture import bind_stock_fixture

spec = importlib.util.spec_from_file_location(
    "bound_course_media", Path(__file__).parents[2] / "src/ccie_sidecar/courses/media.py")
media = importlib.util.module_from_spec(spec)
spec.loader.exec_module(media)
SCENES = [{"title": "Fixture", "body": "Inert text", "narration": "Inert text."}]


class ToolBindingTests(unittest.TestCase):
    def tools(self, root):
        tools = {}
        for name in ("say", "afconvert", "ffmpeg", "font"):
            path = root / name
            if name == "ffmpeg":
                shutil.copyfile("/usr/bin/true", path)
                path.chmod(0o500)
            else:
                path.write_bytes(name.encode())
            tools[name] = {"path": str(path), "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
        return bind_stock_fixture(self, media, root, tools)

    def test_actual_path_swap_after_hash_can_only_launch_verified_snapshot_bytes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            config = self.tools(root)
            source = root / "ffmpeg"
            observed = []

            def swap_and_run(argv, cwd, timeout):
                # The original configured path changes AFTER the dispatch integrity check.
                source.unlink()
                shutil.copyfile("/usr/bin/false", source)
                source.chmod(0o500)
                result = subprocess.run([argv[0]], stdin=subprocess.DEVNULL,
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                        check=False, timeout=5)
                observed.append(result.returncode)
                filter_text = argv[argv.index("-vf") + 1]
                self.assertIn("fontfile=.tools/font:", filter_text)
                self.assertNotIn(config["tools"]["font"]["path"], filter_text)
                self.assertEqual(stat.S_IMODE(Path(argv[0]).with_name("font").stat().st_mode), 0o400)
                self.assertEqual(result.returncode, 0, "replacement /usr/bin/false bytes must never execute")
                self.assertNotEqual(Path(argv[0]), source)
                self.assertEqual(hashlib.sha256(Path(argv[0]).read_bytes()).hexdigest(), config["tools"]["ffmpeg"]["sha256"])
                self.assertEqual(stat.S_IMODE(Path(argv[0]).stat().st_mode), 0o500)
                self.assertEqual(stat.S_IMODE(Path(argv[0]).parent.stat().st_mode), 0o700)
                self.assertEqual(Path(argv[0]).stat().st_nlink, 1)
                raise ValueError("stop after verified local helper")

            with self.assertRaisesRegex(ValueError, "stop after verified local helper"):
                media.render_selected(True, True, SCENES, config, root / "work", lambda: True, swap_and_run)
            self.assertEqual(observed, [0])

    def test_existing_snapshot_symlink_and_hardlink_are_rejected_without_touching_canary(self):
        for link, entry in (("symlink", "ffmpeg"), ("hardlink", "ffmpeg"),
                            ("symlink", ".stage-ffmpeg"), ("hardlink", ".stage-ffmpeg")):
            with self.subTest(link=link, entry=entry), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                config = self.tools(root)
                work = root / "work"
                work.mkdir(mode=0o700)
                snapshots = work / ".tools"
                snapshots.mkdir(mode=0o700)
                canary = root / "canary"
                canary.write_bytes(b"must survive")
                target = snapshots / entry
                if link == "symlink":
                    target.symlink_to(canary)
                else:
                    os.link(canary, target)

                def forbidden(*args):
                    self.fail("unsafe pre-existing snapshot reached tool launch")

                with self.assertRaises((ValueError, OSError)):
                    media.render_selected(True, True, SCENES, config, work, lambda: True, forbidden)
                self.assertEqual(canary.read_bytes(), b"must survive")

    def test_interrupted_exclusive_snapshot_copy_can_retry_without_truncating_other_files(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            config = self.tools(root)
            work = root / "work"
            work.mkdir(mode=0o700)
            snapshots = work / ".tools"
            snapshots.mkdir(mode=0o700)
            stage = snapshots / ".stage-ffmpeg"
            stage.write_bytes(b"interrupted partial copy")
            stage.chmod(0o600)
            canary = root / "canary"
            canary.write_bytes(b"unrelated bytes")

            def run_verified(argv, cwd, timeout):
                self.assertFalse(stage.exists())
                self.assertEqual(subprocess.run([argv[0]], check=False, timeout=5).returncode, 0)
                raise ValueError("verified retry stopped before media")

            with self.assertRaisesRegex(ValueError, "verified retry stopped"):
                media.render_selected(True, True, SCENES, config, work, lambda: True, run_verified)
            self.assertEqual(canary.read_bytes(), b"unrelated bytes")

    def test_legacy_original_path_probe_cannot_authorize_relocated_snapshot_tts(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            config = self.tools(root)
            work = root / "work"
            work.mkdir(mode=0o700)
            (work / "capability.mp4").write_bytes(b"legacy original-path probe")
            old = hashlib.sha256(json.dumps({"version": media.VERSION, "config": config}, sort_keys=True).encode()).hexdigest()
            (work / "capability.checkpoint.json").write_text(json.dumps({
                "fingerprint": old, "outputs": {"capability.mp4": media._digest(work / "capability.mp4")}}))
            calls = []

            def probe_required(argv, cwd, timeout):
                calls.append(Path(argv[0]).name)
                self.assertEqual(calls, ["ffmpeg"], "new snapshot capability must precede ANY TTS")
                raise ValueError("new relocated encoder capability required")

            with self.assertRaisesRegex(ValueError, "new relocated encoder capability required"):
                media.render_selected(True, True, SCENES, config, work, lambda: True, probe_required)
            self.assertEqual(calls, ["ffmpeg"])

    def test_hardlinked_source_is_rejected_before_any_launch(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            config = self.tools(root)
            os.link(root / "ffmpeg", root / "linked-encoder")
            with self.assertRaises((ValueError, OSError)):
                media.render_selected(True, True, SCENES, config, root / "work", lambda: True,
                                      lambda *args: self.fail("hardlinked source reached launch"))


if __name__ == "__main__":
    unittest.main()
