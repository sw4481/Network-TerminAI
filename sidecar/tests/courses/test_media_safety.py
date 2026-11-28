"""Deterministic local checks; no inference, downloads or real tool execution."""
import importlib.util
from pathlib import Path
import tempfile
import unittest
from media_mock_fixture import bind_stock_fixture

spec = importlib.util.spec_from_file_location("media_checked", Path(__file__).parents[2] / "src/ccie_sidecar/courses/media.py")
media = importlib.util.module_from_spec(spec)
spec.loader.exec_module(media)


class MediaSafetyTests(unittest.TestCase):
    def test_multiline_caption_cannot_inject_cue_timing(self):
        with self.assertRaises(ValueError):
            media.validate_scenes([{"title": "Title", "body": "Body", "narration": "Words\n\n00:00:00.000 --> 99:00:00.000\nInjected"}])

    def test_code_and_comparisons_are_inert_indented_slide_text(self):
        scene = {"title": "Code", "body": "if x < 3:\n    show(x)", "narration": "If x is less than three, show x."}
        media.validate_scenes([scene])
        self.assertIn("if x < 3:\n    show(x)", media._slide_text(scene))

    def test_scene_rejects_vertical_overflow_instead_of_silently_clipping(self):
        with self.assertRaises(ValueError):
            media.validate_scenes([{"title": "Title", "body": "\n".join(["Step"] * 25), "narration": "Explain the steps"}])

    def test_output_write_rejects_existing_hardlink_without_truncation(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            canary = root / "canary"
            canary.write_bytes(b"must survive")
            import os
            os.link(canary, root / "output")
            with self.assertRaises((ValueError, OSError)):
                media._write(root / "output", b"replacement")
            self.assertEqual(canary.read_bytes(), b"must survive")

    def _config(self, root):
        import hashlib
        tools = {}
        for name in ("say", "afconvert", "ffmpeg", "font"):
            path = root / name
            path.write_bytes(name.encode())
            tools[name] = {"path": str(path), "sha256": hashlib.sha256(name.encode()).hexdigest()}
        return bind_stock_fixture(self, media, root, tools)

    def test_missing_encoder_stops_before_any_speech(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            config = self._config(root)
            calls = []
            def run(argv, cwd, timeout):
                calls.append(Path(argv[0]).name)
                raise ValueError("Unavailable encoder")
            with self.assertRaisesRegex(ValueError, "encoder"):
                media.render_selected(True, True, [{"title": "T", "body": "B", "narration": "N"}], config, root / "work", lambda: True, run)
            self.assertEqual(calls, ["ffmpeg"])

    def test_superseding_approval_stops_actual_next_stage(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            config = self._config(root)
            calls = []
            current = [True]
            def run(argv, cwd, timeout):
                tool = Path(argv[0]).name
                calls.append(tool)
                if tool == "ffmpeg":
                    Path(cwd, "capability.mp4").write_bytes(b"probe")
                elif tool == "say":
                    Path(cwd, "speech.aiff").write_bytes(b"speech")
                    current[0] = False
            with self.assertRaisesRegex(ValueError, "approval"):
                media.render_selected(True, True, [{"title": "T", "body": "B", "narration": "N"}], config, root / "work", lambda: current[0], run)
            self.assertEqual(calls, ["ffmpeg", "say"])
            self.assertTrue((root / "work/scene-000/speech.checkpoint.json").exists())

    def test_unowned_runner_fails_before_spawning(self):
        from unittest.mock import patch
        with patch.object(media.os, "getpgrp", return_value=-1):
            with self.assertRaisesRegex(ValueError, "owned isolated"):
                media._run(["/never/run"], Path("/"), 1)


if __name__ == "__main__":
    unittest.main()
