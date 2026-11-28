"""Source-operation boundary: bad media fails visibly, not as unsupported IPC."""
import json
from ccie_sidecar.courses.worker import respond


def test_source_decoder_rejects_missing_capabilities_visibly():
    request = dict(protocol=1, job_id="import", task_id="source", attempt=1,
                   operation="decode_source", source=dict(path="/ignored", kind="audio", sha256="0" * 64),
                   output_path="/ignored-output")
    result = respond(json.dumps(request).encode())
    assert result["type"] == "error"
    assert result["error"]["code"] == "source_decode"
    assert "configuration" in result["error"]["message"]


def source_worker(data, kind, config):
    import hashlib
    import os
    from pathlib import Path
    import subprocess
    import sys
    import tempfile
    with tempfile.TemporaryDirectory() as root:
        source = tempfile.TemporaryFile(dir=root)
        output = tempfile.TemporaryFile(dir=root)
        source.write(data)
        source.flush()
        request = dict(protocol=1, job_id="import", task_id="source", attempt=1,
                       operation="decode_source", source=dict(path="/must-not-open", kind=kind,
                       sha256=hashlib.sha256(data).hexdigest()), output_path="/must-not-write")
        env = dict(CCIE_COURSE_INPUT_FD=str(source.fileno()), CCIE_COURSE_OUTPUT_FD=str(output.fileno()),
                   CCIE_COURSE_SOURCE_DECODER=json.dumps(config), LC_ALL="C")
        path = str(Path(__file__).resolve().parents[2] / "src")
        process = subprocess.run([sys.executable, "-I", "-B", "-c",
            "import sys,runpy;sys.path.insert(0,sys.argv[1]);runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", path],
            input=json.dumps(request).encode() + b"\n", capture_output=True, env=env,
            pass_fds=(source.fileno(), output.fileno()), start_new_session=True, timeout=150)
        assert process.returncode == 0, process.stderr
        output.seek(0)
        return json.loads(process.stdout), output.read()


def test_mp4_external_reference_fails_before_tool_launch():
    # Even an acknowledged tool cannot authorize a source-owned file reference.
    import hashlib
    import tempfile
    from pathlib import Path
    def box(name, data):
        return (len(data) + 8).to_bytes(4, "big") + name + data
    dref = bytes(4) + b"\0\0\0\1" + box(b"url ", bytes(4) + b"file:///private/forbidden\0")
    data = box(b"ftyp", b"isom" + bytes(12)) + box(b"moov", box(b"trak", box(b"mdia", box(b"minf", box(b"dinf", box(b"dref", dref)))))) + box(b"mdat", b"bytes")
    with tempfile.TemporaryDirectory() as root:
        tool = Path(root) / "tool"
        marker = Path(root) / "launched"
        tool.write_text("#!/bin/sh\n/usr/bin/touch '" + str(marker) + "'\nexit 99\n")
        tool.chmod(0o700)
        result, wav = source_worker(data, "video", {"ffmpeg": {"path": str(tool), "sha256": hashlib.sha256(tool.read_bytes()).hexdigest()}})
        assert result["type"] == "error" and result["error"]["code"] == "source_decode"
        assert wav == b""
        assert not marker.exists(), "external reference must reject before executing decoder"
        for data, kind in [(b"#EXTM3U\nhttps://example.com/audio.mp3\n", "audio"), (b"RIFFbad", "video")]:
            result, wav = source_worker(data, kind, {"ffmpeg": {"path": str(tool), "sha256": hashlib.sha256(tool.read_bytes()).hexdigest()}})
            assert result["type"] == "error" and wav == b""
            assert not marker.exists()
        # An MPEG-4 ES descriptor may itself carry an external URL, separately from dref.
        url = b"https://example.com/audio"
        es = b"\0\1\x40" + bytes([len(url)]) + url
        esds = box(b"esds", bytes(4) + bytes([3, len(es)]) + es)
        sample = box(b"mp4a", bytes(6) + b"\0\1" + bytes(20) + esds)
        stsd = box(b"stsd", bytes(4) + b"\0\0\0\1" + sample)
        dref = box(b"dref", bytes(4) + b"\0\0\0\1" + box(b"url ", b"\0\0\0\1"))
        data = box(b"ftyp", b"isom" + bytes(12)) + box(b"moov", box(b"trak", box(b"mdia", box(b"minf", box(b"dinf", dref) + box(b"stbl", stsd))))) + box(b"mdat", b"bytes")
        result, wav = source_worker(data, "video", {"ffmpeg": {"path": str(tool), "sha256": hashlib.sha256(tool.read_bytes()).hexdigest()}})
        assert result["type"] == "error" and wav == b""
        assert not marker.exists(), "ES descriptor external URL must reject before decoder launch"


def real_decoder_smoke():
    """Explicit disposable-evaluator smoke; no downloads, no production adoption."""
    import hashlib
    import io
    import os
    from pathlib import Path
    import subprocess
    import tempfile
    import wave
    ffmpeg = Path(__file__).resolve().parents[3] / ".course-evaluation-20261118/tools/ffmpeg"
    assert ffmpeg.is_file(), "Provision evaluator FFmpeg explicitly"
    config = {"ffmpeg": {"path": str(ffmpeg), "sha256": hashlib.sha256(ffmpeg.read_bytes()).hexdigest()}}
    with tempfile.TemporaryDirectory() as root:
        for kind, suffix, extra in (("audio", "mp3", ["-c:a", "libmp3lame"]),
                                    ("video", "mp4", ["-c:a", "aac"])):
            path = Path(root) / ("source." + suffix)
            video = ["-f", "lavfi", "-i", "color=c=blue:s=64x64:r=10:d=0.25", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-t", "0.25"] if kind == "video" else []
            subprocess.run([str(ffmpeg), "-nostdin", "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.25", *video, *extra, str(path)], check=True, timeout=20)
            result, wav = source_worker(path.read_bytes(), kind, config)
            assert result["type"] == "completed", result
            assert result["result"]["sha256"] == hashlib.sha256(wav).hexdigest()
            assert result["result"]["bytes"] == len(wav)
            with wave.open(io.BytesIO(wav), "rb") as audio:
                assert audio.getparams()[:3] == (1, 2, 16000)
                assert 3000 <= audio.getnframes() <= 6000
            print(suffix, "finite decode verified", len(wav), result["result"]["sha256"])
        path = Path(root) / "delayed.mp4"
        subprocess.run([str(ffmpeg), "-nostdin", "-v", "error", "-itsoffset", "0.5", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.25", "-f", "lavfi", "-i", "color=c=blue:s=64x64:r=10:d=0.8", "-c:v", "libx264", "-c:a", "aac", "-t", "0.8", str(path)], check=True, timeout=20)
        result, wav = source_worker(path.read_bytes(), "video", config)
        assert result["type"] == "completed", result
        with wave.open(io.BytesIO(wav), "rb") as audio:
            assert 11000 <= audio.getnframes() <= 14000, "decoded transcript clock must preserve delayed audio onset"
            assert audio.readframes(6000) == bytes(12000), "leading source timeline must remain silent"
        print("mp4 delayed audio source clock verified")
        path = Path(root) / "over-limit.mp3"
        subprocess.run([str(ffmpeg), "-nostdin", "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=600.05", "-c:a", "libmp3lame", str(path)], check=True, timeout=30)
        result, wav = source_worker(path.read_bytes(), "audio", config)
        assert result["type"] == "error" and result["error"]["code"] == "source_decode" and wav == b"", "over-duration audio must reject, never silently truncate"
        print("over-ten-minute source rejected without publishing partial WAV")


if __name__ == "__main__":
    test_source_decoder_rejects_missing_capabilities_visibly()
    test_mp4_external_reference_fails_before_tool_launch()
    real_decoder_smoke()
