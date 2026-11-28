"""No external tools/services: protocol and checkpoint tests use an explicit fake runner."""
import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
import wave
from media_mock_fixture import bind_stock_fixture

MODULE = Path(__file__).parents[2] / "src/ccie_sidecar/courses/media.py"
spec = importlib.util.spec_from_file_location("course_media_tested", MODULE)
media = importlib.util.module_from_spec(spec)
spec.loader.exec_module(media)


class MediaTests(unittest.TestCase):
    def test_off_never_checks_tools_or_dispatches(self):
        def forbidden(*args):
            self.fail("off dispatched media")
        self.assertIsNone(media.render_selected(False, False, [], None, None, forbidden, forbidden))

    def test_selected_requires_current_approval_before_any_io(self):
        with self.assertRaisesRegex(ValueError, "approval"):
            media.render_selected(True, True, [], None, None, lambda: False)

    def test_scene_rejects_executable_fields_and_caption_markup(self):
        for scene in [dict(title="T", body="B", narration="N", shell="touch /tmp/bad"),
                      dict(title="T", body="B", narration="<script>x</script>")]:
            with self.assertRaises(ValueError):
                media.validate_scenes([scene])

    def test_checkpoints_reuse_narration_and_render_but_detect_corruption(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            tools = {}
            for name in ("say", "afconvert", "ffmpeg", "font"):
                path = root / name
                path.write_bytes(name.encode())
                tools[name] = {"path": str(path), "sha256": hashlib.sha256(name.encode()).hexdigest()}
            config = bind_stock_fixture(self, media, root, tools)
            calls = []
            def run(argv, cwd, timeout):
                calls.append(argv)
                expected = Path("/usr/bin") if Path(argv[0]).name in {"say", "afconvert"} else (work / ".tools").resolve()
                self.assertEqual(Path(argv[0]).parent, expected)
                self.assertEqual(media._digest(Path(argv[0]))["sha256"], tools[Path(argv[0]).name]["sha256"])
                if Path(argv[0]).name == "say":
                    Path(cwd, "speech.aiff").write_bytes(b"aiff")
                elif Path(argv[0]).name == "afconvert":
                    with wave.open(str(Path(cwd, "audio.wav")), "wb") as wav:
                        wav.setparams((1, 2, 24000, 0, "NONE", "not compressed"))
                        wav.writeframes(b"\x01\x01" * 24000)
                elif "-f" in argv and "null" in argv:
                    pass
                else:
                    Path(cwd, argv[-1]).write_bytes(b"test-mp4")
            scenes = [{"title": "VLAN", "body": "Two broadcast domains", "narration": "A VLAN separates broadcast domains."}]
            work = root / "work"
            result = media.render_selected(True, True, scenes, config, work, lambda: True, run)
            self.assertEqual(result["duration_ms"], 1000)
            self.assertTrue((work / "captions.vtt").read_text().startswith("WEBVTT\n"))
            self.assertIn("00:00:01.000", (work / "captions.vtt").read_text())
            self.assertIn("broadcast domains", (work / "transcript.txt").read_text())
            before = len(calls)
            media.render_selected(True, True, scenes, config, work, lambda: True, run)
            self.assertEqual(len(calls), before, "verified completed checkpoints must not dispatch again")
            (work / "scene-000" / "audio.wav").write_bytes(b"corrupt")
            media.render_selected(True, True, scenes, config, work, lambda: True, run)
            self.assertGreater(len(calls), before)
            self.assertNotIn("shell", json.dumps(calls))

    def test_superseding_off_stops_next_stage(self):
        with tempfile.TemporaryDirectory() as root:
            with self.assertRaisesRegex(ValueError, "approval"):
                media.render_selected(True, True, [{"title": "T", "body": "B", "narration": "N"}], {}, Path(root), lambda: False)


if __name__ == "__main__":
    unittest.main()
