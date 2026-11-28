"""Tool boundaries are mocked: these tests do not claim new encoded MP4 proof."""
import hashlib
import importlib.util
from pathlib import Path
import tempfile
import unittest
import wave
from media_mock_fixture import bind_stock_fixture

spec = importlib.util.spec_from_file_location(
    "supervised_course_media", Path(__file__).parents[2] / "src/ccie_sidecar/courses/media.py")
media = importlib.util.module_from_spec(spec)
spec.loader.exec_module(media)
SCENES = [{"title": "VLAN", "body": "Separate broadcast domains", "narration": "A VLAN separates broadcast domains."}]


class SupervisedMediaTests(unittest.TestCase):
    def setup_tools(self, root):
        tools = {}
        for name in ("say", "afconvert", "ffmpeg", "font"):
            path = root / name
            path.write_bytes(name.encode())
            tools[name] = {"path": str(path), "sha256": hashlib.sha256(name.encode()).hexdigest()}
        return bind_stock_fixture(self, media, root, tools)

    def runner(self, calls):
        def run(argv, cwd, timeout):
            calls.append(Path(argv[0]).name)
            if calls[-1] == "say":
                Path(cwd, "speech.aiff").write_bytes(b"speech fixture")
            elif calls[-1] == "afconvert":
                with wave.open(str(Path(cwd, "audio.wav")), "wb") as wav:
                    wav.setparams((1, 2, 24000, 0, "NONE", "not compressed"))
                    wav.writeframes(b"\x01\x01" * 24000)
            elif "null" not in argv:
                Path(cwd, argv[-1]).write_bytes(b"mock envelope, not real MP4")
        return run

    def test_revocation_before_each_tool_blocks_exact_next_stage(self):
        # Initial check, capability, TTS, conversion, render, mux, decode, final check.
        for denied in range(1, 9):
            with self.subTest(denied=denied), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                config = self.setup_tools(root)
                calls = []
                checks = 0

                def authorize():
                    nonlocal checks
                    checks += 1
                    return checks != denied

                with self.assertRaisesRegex(ValueError, "approval"):
                    media.render_selected(True, True, SCENES, config, root / "work", authorize, self.runner(calls))
                self.assertEqual(len(calls), min(6, max(0, denied - 2)))

    def test_retry_keeps_successful_tts_conversion_and_render_checkpoints(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = self.setup_tools(root)
            calls = []
            runner = self.runner(calls)

            def fail_mux(argv, cwd, timeout):
                if argv[-1] == "video.mp4":
                    raise ValueError("mock mux failure")
                runner(argv, cwd, timeout)

            with self.assertRaisesRegex(ValueError, "mux failure"):
                media.render_selected(True, True, SCENES, config, root / "work", lambda: True, fail_mux)
            self.assertEqual(calls, ["ffmpeg", "say", "afconvert", "ffmpeg"])
            media.render_selected(True, True, SCENES, config, root / "work", lambda: True, runner)
            self.assertEqual(calls, ["ffmpeg", "say", "afconvert", "ffmpeg", "ffmpeg", "ffmpeg"])
            media.render_selected(True, True, SCENES, config, root / "work", lambda: True, runner)
            self.assertEqual(len(calls), 6)

    def test_failed_decode_retry_does_not_remux_verified_video(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = self.setup_tools(root)
            calls = []
            runner = self.runner(calls)

            def fail_decode(argv, cwd, timeout):
                if "null" in argv:
                    raise ValueError("mock decode failure")
                runner(argv, cwd, timeout)

            with self.assertRaisesRegex(ValueError, "decode failure"):
                media.render_selected(True, True, SCENES, config, root / "work", lambda: True, fail_decode)
            self.assertEqual(len(calls), 5)
            video = (root / "work/video.mp4").read_bytes()
            media.render_selected(True, True, SCENES, config, root / "work", lambda: True, runner)
            self.assertEqual(len(calls), 6, "only decode should rerun")
            self.assertEqual((root / "work/video.mp4").read_bytes(), video)

    def test_tool_mutation_after_parent_check_prevents_tool_execution(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = self.setup_tools(root)
            calls = []
            checks = 0

            def authorize():
                nonlocal checks
                checks += 1
                if checks == 3:  # TTS dispatch, after capability.
                    (root / "say").write_bytes(b"changed")
                return True

            with self.assertRaisesRegex(ValueError, "integrity"):
                media.render_selected(True, True, SCENES, config, root / "work", authorize, self.runner(calls))
            self.assertEqual(calls, ["ffmpeg"])

    def test_off_and_unselected_make_zero_configuration_or_tool_requests(self):
        def forbidden(*args):
            self.fail("off/unselected requested authorization/tool")
        for enabled, selected in ((False, False), (False, True), (True, False)):
            self.assertIsNone(media.render_selected(enabled, selected, None, None, None, forbidden, forbidden))


if __name__ == "__main__":
    unittest.main()
