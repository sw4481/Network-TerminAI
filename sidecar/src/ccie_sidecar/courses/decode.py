"""Finite MP3 / self-contained AAC-in-MP4 -> PCM, never a media renderer."""
import hashlib
import json
import os
from pathlib import Path
import resource
import stat
import tempfile
import wave

from .media import _snapshot_tools, _run

MAX_INPUT = 256 * 1024 * 1024
MAX_PCM = 600 * 16000 * 2
SETTINGS = "source-decode-v1-mp3-aac-pcm16-mono16k-600s"


def _aac_descriptor(data):
    """Accept only a finite self-contained MPEG-4 AAC ES descriptor, never ES URLs."""
    def descriptor(start, end, tag):
        if start >= end or data[start] != tag:
            raise ValueError("Unsupported MPEG-4 descriptor")
        position, size = start + 1, 0
        for _ in range(4):
            if position >= end:
                raise ValueError("Truncated MPEG-4 descriptor")
            byte = data[position]
            position += 1
            size = (size << 7) | (byte & 127)
            if not byte & 128:
                if position + size > end:
                    raise ValueError("MPEG-4 descriptor outside box")
                return position, position + size
        raise ValueError("Unbounded MPEG-4 descriptor")
    if len(data) > 1024 or data[:4] != bytes(4):
        raise ValueError("Unsupported MPEG-4 descriptor envelope")
    es, end = descriptor(4, len(data), 3)
    if end != len(data) or end - es < 3 or data[es + 2] & 0xe0:
        raise ValueError("External or dependent MPEG-4 elementary stream")
    config, config_end = descriptor(es + 3, end, 4)
    if config_end - config < 13 or data[config] != 0x40 or data[config + 1] >> 2 != 5:
        raise ValueError("Only AAC MPEG-4 audio supported")
    info, info_end = descriptor(config + 13, config_end, 5)
    if info_end != config_end or not 2 <= info_end - info <= 64:
        raise ValueError("Unsupported AAC configuration")
    sl, sl_end = descriptor(config_end, end, 6)
    if sl_end != end or data[sl:sl_end] != b"\x02":
        raise ValueError("External MPEG-4 synchronization unsupported")


def media_format(data, kind):
    if kind == "audio":
        offset = 0
        if data.startswith(b"ID3"):
            if len(data) < 10 or data[3] not in (3, 4) or any(v & 128 for v in data[6:10]):
                raise ValueError("Unsupported ID3")
            offset = 10 + sum(v << shift for v, shift in zip(data[6:10], (21, 14, 7, 0)))
            if data[3] == 4 and data[5] & 16:
                offset += 10
        header = data[offset:offset + 4]
        if (len(header) != 4 or header[0] != 255 or header[1] & 0xe0 != 0xe0
                or header[1] & 0x18 == 8 or header[1] & 6 != 2
                or header[2] >> 4 in (0, 15) or header[2] & 12 == 12):
            raise ValueError("Only finite MPEG Layer III audio supported")
        return "mp3", "mp3"
    if kind != "video" or len(data) < 24 or data[4:8] != b"ftyp":
        raise ValueError("Only MP4 audio-track import supported")
    count = 0
    audio = 0
    refs = 0
    descriptors = 0
    top = set()

    def boxes(start, end, depth=0):
        nonlocal count, audio, refs, descriptors
        if depth > 8:
            raise ValueError("MP4 nesting limit")
        while start < end:
            count += 1
            if count > 10000 or start + 8 > end:
                raise ValueError("MP4 box limit")
            size = int.from_bytes(data[start:start + 4], "big")
            name = data[start + 4:start + 8]
            header = 8
            if size == 1:
                size = int.from_bytes(data[start + 8:start + 16], "big")
                header = 16
            if size < header or start + size > end:
                raise ValueError("Non-finite MP4 box")
            body, stop = start + header, start + size
            if depth == 0:
                top.add(name)
            if name in {b"moof", b"mvex", b"cmov", b"rmra", b"rdrf", b"url ", b"urn ", b"sinf", b"encv", b"enca"}:
                raise ValueError("External, fragmented or encrypted MP4 unsupported")
            if name == b"ftyp":
                if data[body:body + 4] not in {b"isom", b"iso2", b"mp41", b"mp42", b"avc1", b"M4V "}:
                    raise ValueError("Unsupported MP4 brand")
            elif name in {b"moov", b"trak", b"mdia", b"minf", b"dinf", b"stbl"}:
                boxes(body, stop, depth + 1)
            elif name == b"dref":
                # Exactly one empty self-contained URL entry; no filename/URI bytes.
                if data[body:stop] != bytes(4) + b"\0\0\0\1\0\0\0\x0curl \0\0\0\1":
                    raise ValueError("External MP4 data reference")
                refs += 1
            elif name == b"stsd":
                if body + 24 > stop or data[body:body + 8] != bytes(4) + b"\0\0\0\1":
                    raise ValueError("Unsupported sample descriptions")
                entry = body + 8
                if int.from_bytes(data[entry:entry + 4], "big") != stop - entry or data[entry + 14:entry + 16] != b"\0\1":
                    raise ValueError("Unsupported sample reference")
                codec = data[entry + 4:entry + 8]
                if codec == b"mp4a":
                    if entry + 36 > stop or data[entry + 16:entry + 20] != bytes(4):
                        raise ValueError("Unsupported AAC sample entry")
                    audio += 1
                    boxes(entry + 36, stop, depth + 1)
                elif codec != b"avc1":
                    raise ValueError("Unsupported MP4 sample codec")
            elif name == b"esds":
                _aac_descriptor(data[body:stop])
                descriptors += 1
            start = stop
    boxes(0, len(data))
    if not {b"ftyp", b"moov", b"mdat"} <= top or audio != 1 or refs == 0 or descriptors != 1:
        raise ValueError("One self-contained AAC audio track required")
    return "mov", "aac"


def decode_source(request):
    from .worker import unique_object, reject_constant
    if "CCIE_COURSE_SOURCE_DECODER" not in os.environ:
        raise ValueError("Trusted decoder configuration unavailable")
    # Darwin rejects AS/DATA ceilings; bounded bytes/max_alloc/deadline are not an RSS sandbox.
    import sys
    ceilings = [(resource.RLIMIT_CPU, 120), (resource.RLIMIT_FSIZE, MAX_INPUT),
                (resource.RLIMIT_CORE, 0), (resource.RLIMIT_NOFILE, 64)]
    if sys.platform != "darwin":
        ceilings += [(resource.RLIMIT_AS, 1536 * 1024 * 1024),
                     (resource.RLIMIT_DATA, 768 * 1024 * 1024)]
    for kind, maximum in ceilings:
        soft, hard = resource.getrlimit(kind)
        maximum = min([maximum] + [v for v in (soft, hard) if v != resource.RLIM_INFINITY])
        resource.setrlimit(kind, (maximum, maximum))
    config = json.loads(os.environ.pop("CCIE_COURSE_SOURCE_DECODER"),
                        object_pairs_hook=unique_object, parse_constant=reject_constant)
    if not isinstance(config, dict) or set(config) != {"ffmpeg"}:
        raise ValueError("Trusted decoder configuration required")
    tool = config["ffmpeg"]
    if (not isinstance(tool, dict) or set(tool) != {"path", "sha256"}
            or not isinstance(tool["path"], str) or not Path(tool["path"]).is_absolute()
            or not isinstance(tool["sha256"], str) or len(tool["sha256"]) != 64
            or any(c not in "0123456789abcdef" for c in tool["sha256"])):
        raise ValueError("Invalid trusted decoder identity")
    source_fd = int(os.environ["CCIE_COURSE_INPUT_FD"])
    output_fd = int(os.environ["CCIE_COURSE_OUTPUT_FD"])
    if source_fd <= 2 or output_fd <= 2 or source_fd == output_fd:
        raise ValueError("Separate inherited capabilities required")
    for fd in (source_fd, output_fd):
        meta = os.fstat(fd)
        if not stat.S_ISREG(meta.st_mode) or meta.st_uid != os.geteuid() or meta.st_mode & 0o077:
            raise ValueError("Private regular capabilities required")
    os.lseek(source_fd, 0, os.SEEK_SET)
    with os.fdopen(os.dup(source_fd), "rb") as source:
        data = source.read(MAX_INPUT + 1)
    if not 0 < len(data) <= MAX_INPUT or hashlib.sha256(data).hexdigest() != request["source"]["sha256"]:
        raise ValueError("Source identity mismatch")
    demuxer, codec = media_format(data, request["source"]["kind"])
    with tempfile.TemporaryDirectory(prefix="course-source-decode-") as root:
        directory = Path(root)
        tools = _snapshot_tools({"ffmpeg": tool}, directory)
        # Only a private seekable copy is reachable by FFmpeg; never the selected path.
        path = directory / "source.bin"
        with path.open("xb") as source:
            source.write(data)
        path.chmod(0o400)
        del data
        args = [tools["ffmpeg"]["path"], "-nostdin", "-v", "error", "-xerror", "-max_alloc", "67108864",
                "-threads", "1", "-filter_threads", "1", "-protocol_whitelist", "file", "-format_whitelist", demuxer,
                "-probesize", "1048576", "-analyzeduration", "5000000", "-f", demuxer]
        if demuxer == "mov":
            args += ["-enable_drefs", "0", "-use_absolute_path", "0"]
        args += ["-c:a", codec, "-i", "source.bin", "-map", "0:a:0", "-vn", "-sn", "-dn", "-map_metadata", "-1",
                 "-t", "600.001", "-af", "aresample=16000:async=1:first_pts=0", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-threads", "1", "-f", "wav", "decoded.wav"]
        _run(args, directory, 120)
        decoded = directory / "decoded.wav"
        if not 44 < decoded.stat().st_size <= MAX_PCM + 65536:
            raise ValueError("Decoded byte limit")
        with wave.open(str(decoded), "rb") as audio:
            if (audio.getparams()[:3] != (1, 2, 16000) or audio.getcomptype() != "NONE"
                    or not 0 < audio.getnframes() <= 600 * 16000):
                raise ValueError("Decoded sample/duration limit")
        wav = decoded.read_bytes()
        digest = hashlib.sha256(wav).hexdigest()
        os.lseek(output_fd, 0, os.SEEK_SET)
        os.ftruncate(output_fd, 0)
        with os.fdopen(os.dup(output_fd), "wb") as output:
            output.write(wav)
            output.flush()
            os.fsync(output.fileno())
        return {"sha256": digest, "bytes": len(wav), "extractor_version": SETTINGS + ":" + tool["sha256"]}
