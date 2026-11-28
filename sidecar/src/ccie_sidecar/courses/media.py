"""Fixed slide/narration renderer, called ONLY inside an owned isolated course worker.

No tool discovery, downloads, provider calls, arbitrary filters, HTML or source code.
Caller owns the private work directory, process-group/deadline/resource supervisor,
immutable approval checks and publication via ArtifactStore. This is not an IPC API.

Integration: render_selected(generate_videos, selected, scenes, config, directory,
approval_current) returns None when off/unselected, otherwise hash/bytes references
for video.mp4, captions.vtt and transcript.txt plus canonical MediaOutput metadata.
Caller adds schema_version=1, approved lesson_id/citations, publishes the three
fixed files through ArtifactStore, validates media::validate_output, and commits
through the existing attempt-owned complete_with_assets seam. Never mark ready
from this function's return alone. approval_current must consult the parent for
ACTIVE immutable revision/selection/provider fingerprint BEFORE EVERY dispatch;
a captured constant True is valid only in deterministic tests, not production.
The owned Rust WorkerSupervisor exposes the duplex media operation through
media_worker.py: every callback blocks on an identity/sequence-bound parent ACK.
Only the parent's inherited directory FD and operator configuration grant authority.

Capability: macOS stock English Samantha via say/afconvert; explicitly trusted
user-supplied FFmpeg with drawtext, h264_videotoolbox and AAC plus a trusted local
font. Exact path/SHA256 is required for every tool/font. license_acknowledged is
an explicit parent-owned disclosure, NOT inferred permission to redistribute.
No FFmpeg, voices, font or model is downloaded/bundled by this module. Approved
user encoder/font bytes are copied into exclusive private snapshots before use.
Only fixed /usr/bin/say and /usr/bin/afconvert execute canonical system paths,
after root-only nofollow ownership/ACL/hash verification before every launch.
Root malware is outside that stock-system trust boundary; current-UID/root
malicious processes remain outside the private snapshot boundary. User encoders
must tolerate relocation; failure never falls back to their original paths or
an unproven FD-execution mechanism.
macOS system/font terms and the supplied encoder's build/codec licenses remain
the operator's responsibility. The earlier disposable GPL-enabled evaluation
binary is not adopted. No Windows/Linux renderer, general decoder or media URL
support is implied. No provider calls or paid inference occur here.

Fixed plain-text slide scenes (including indented code/process/equation text),
1280x720/24fps H264+AAC; 1..24 scenes, <=180s per scene, <=600s total. A slide has
at most 20 wrapped lines; narration uses one scene-aligned caption cue (NOT word
alignment). Narration, PCM conversion, per-scene render and final mux/decode are
independently hash-checkpointed. No generated filter/HTML/shell/code is executed.
The outer worker needs process-group ownership, absolute deadline, CPU<=900s,
file-size<=256MiB and core=0. No hard macOS RSS guarantee is claimed. Stop before
the next tool above 512MiB of work files (one output can transiently add256MiB).
"""
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import textwrap
import wave

MAX_BYTES = 256 * 1024 * 1024
VERSION = "macos-say-fixed-slides-v1"
TOOL_BINDING = "root-stock-speech-private-encoder-v2"


def validate_scenes(scenes):
    if not isinstance(scenes, list) or not 1 <= len(scenes) <= 24:
        raise ValueError("Media requires 1..24 approved scenes")
    for scene in scenes:
        if not isinstance(scene, dict) or set(scene) != {"title", "body", "narration"}:
            raise ValueError("Invalid declarative scene")
        for key, limit in (("title", 100), ("body", 700), ("narration", 1800)):
            value = scene[key]
            if not isinstance(value, str) or not value.strip() or len(value.encode()) > limit:
                raise ValueError("Scene text exceeds its limit")
            if any(ord(c) < 32 and c not in "\n\t" for c in value) or (key == "narration" and ("<" in value or ">" in value)):
                raise ValueError("Scene text must be plain text; speak comparison operators as words")
        _slide_text(scene)
    return scenes


def _slide_text(scene):
    # Preserve explicit process/code lines and indentation; never silently clip.
    lines = []
    for text in (scene["title"], "", scene["body"]):
        for line in text.expandtabs(4).split("\n"):
            lines.extend(textwrap.wrap(line, 46, replace_whitespace=False, drop_whitespace=False) or [""])
    if len(lines) > 20:
        raise ValueError("Scene exceeds the fixed slide height; split it into scenes")
    return "\n".join(lines)


def _digest(path):
    # Caller directory is private, but reject symlinks even for checkpoint reads.
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        meta = os.fstat(stream.fileno())
        if not stat.S_ISREG(meta.st_mode) or not 0 < meta.st_size <= MAX_BYTES:
            raise ValueError("Invalid media file")
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return {"sha256": digest, "bytes": meta.st_size}


def _verify_stock_tool(name, tool):
    """Explicit macOS root-system policy, not fallback when relocation fails.

    Only root can replace these verified paths; root malware is out of scope.
    Hash the same nofollow-opened final descriptor after checking every ancestor.
    """
    import ctypes
    import errno
    import sys
    if sys.platform != "darwin" or name not in {"say", "afconvert"} or tool["path"] != f"/usr/bin/{name}":
        raise ValueError("Only canonical stock macOS speech tools supported")
    libc = ctypes.CDLL(None, use_errno=True)
    libc.acl_get_fd_np.argtypes = [ctypes.c_int, ctypes.c_int]
    libc.acl_get_fd_np.restype = ctypes.c_void_p
    libc.acl_get_entry.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.POINTER(ctypes.c_void_p)]
    libc.acl_get_tag_type.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_int)]
    libc.acl_free.argtypes = [ctypes.c_void_p]
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC
    fd = os.open("/", flags | os.O_DIRECTORY)
    try:
        for index, component in enumerate((None, "usr", "bin", name)):
            directory = index < 3
            if component is not None:
                child = os.open(component, flags | (os.O_DIRECTORY if directory else 0), dir_fd=fd)
                os.close(fd)
                fd = child
            meta = os.fstat(fd)
            if (meta.st_uid != 0 or meta.st_mode & 0o022
                    or not (stat.S_ISDIR(meta.st_mode) if directory else
                            stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1
                            and meta.st_mode & 0o111 and 0 < meta.st_size <= MAX_BYTES)):
                raise ValueError("Stock speech requires root-owned non-writable system paths")
            acl = libc.acl_get_fd_np(fd, 0x100)
            if not acl:
                if ctypes.get_errno() != errno.ENOENT:
                    raise ValueError("Cannot inspect stock speech ACL")
            else:
                try:
                    for entry_index in range(170):
                        entry = ctypes.c_void_p()
                        if libc.acl_get_entry(acl, entry_index, ctypes.byref(entry)) != 0:
                            if ctypes.get_errno() != errno.EINVAL:
                                raise ValueError("Cannot inspect stock speech ACL entry")
                            break
                        tag = ctypes.c_int()
                        if libc.acl_get_tag_type(entry, ctypes.byref(tag)) != 0 or tag.value != 2:
                            raise ValueError("Stock speech cannot have allow ACL grants")
                    else:
                        raise ValueError("Stock speech ACL exceeds bound")
                finally:
                    libc.acl_free(acl)
        with os.fdopen(os.dup(fd), "rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != tool["sha256"]:
                raise ValueError("Stock speech integrity mismatch")
    finally:
        os.close(fd)


def _snapshot_tools(tools, directory):
    """Pin encoder/font bytes; stock speech uses the explicit root-system policy.

    Rust has already rejected foreign/writable/symlink/allow-ACL ancestors of this
    capability directory. Malicious current-UID/root processes are out of scope.
    A standalone encoder must work relocated; never fall back to its original path.
    """
    directory = Path(directory).resolve(strict=True)
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
    root = os.open(directory, flags)
    snapshots = None
    result = {}
    total = _work_bytes(directory)
    try:
        meta = os.fstat(root)
        if meta.st_uid != os.geteuid() or meta.st_mode & 0o077:
            raise ValueError("Private owned media capability directory required")
        try:
            os.mkdir(".tools", 0o700, dir_fd=root)
        except FileExistsError:
            pass
        snapshots = os.open(".tools", flags, dir_fd=root)
        meta = os.fstat(snapshots)
        if meta.st_uid != os.geteuid() or stat.S_IMODE(meta.st_mode) != 0o700:
            raise ValueError("Private owned tool snapshot directory required")
        for name, tool in tools.items():
            if name not in {"say", "afconvert", "ffmpeg", "font"}:
                raise ValueError("Invalid fixed tool identity")
            if name in {"say", "afconvert"}:
                _verify_stock_tool(name, tool)
                result[name] = dict(tool)
                continue
            mode = 0o400 if name == "font" else 0o500
            try:
                target = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=snapshots)
            except FileNotFoundError:
                source = os.open(tool["path"], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
                try:
                    meta = os.fstat(source)
                    if (not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1
                            or meta.st_uid not in {0, os.geteuid()} or meta.st_mode & 0o022
                            or not 0 < meta.st_size <= MAX_BYTES):
                        raise ValueError("Unsafe trusted tool source")
                    stage = ".stage-" + name
                    try:
                        stale = os.open(stage, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=snapshots)
                    except FileNotFoundError:
                        pass
                    else:
                        try:
                            old = os.fstat(stale)
                            if (not stat.S_ISREG(old.st_mode) or old.st_nlink != 1 or old.st_uid != os.geteuid()
                                    or stat.S_IMODE(old.st_mode) not in {0o600, mode} or old.st_size > MAX_BYTES):
                                raise ValueError("Unsafe interrupted snapshot stage")
                        finally:
                            os.close(stale)
                        os.unlink(stage, dir_fd=snapshots)
                        total -= old.st_size
                    if total + meta.st_size > 2 * MAX_BYTES:
                        raise ValueError("Media snapshots exceed working-set limit")
                    target = os.open(stage, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC,
                                     0o600, dir_fd=snapshots)
                    try:
                        digest = hashlib.sha256()
                        count = 0
                        with os.fdopen(os.dup(target), "wb") as output:
                            while True:
                                chunk = os.read(source, min(65536, MAX_BYTES + 1 - count))
                                if not chunk:
                                    break
                                count += len(chunk)
                                if count > MAX_BYTES:
                                    raise ValueError("Tool source exceeds snapshot limit")
                                output.write(chunk)
                                digest.update(chunk)
                            output.flush()
                        if count != meta.st_size or digest.hexdigest() != tool["sha256"]:
                            raise ValueError("Trusted tool snapshot integrity mismatch")
                        os.fchmod(target, mode)
                        os.fsync(target)
                        # Atomic publication only after verified bytes, mode and fsync.
                        # The owned single-writer directory excludes other local UIDs.
                        os.rename(stage, name, src_dir_fd=snapshots, dst_dir_fd=snapshots)
                        total += count
                    except BaseException:
                        os.unlink(stage, dir_fd=snapshots)  # Only our exclusively created entry.
                        raise
                    finally:
                        os.close(target)
                finally:
                    os.close(source)
                target = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=snapshots)
            try:
                meta = os.fstat(target)
                if (not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1 or meta.st_uid != os.geteuid()
                        or stat.S_IMODE(meta.st_mode) != mode or not 0 < meta.st_size <= MAX_BYTES):
                    raise ValueError("Unsafe existing tool snapshot")
                with os.fdopen(os.dup(target), "rb") as stream:
                    if hashlib.file_digest(stream, "sha256").hexdigest() != tool["sha256"]:
                        raise ValueError("Tool snapshot integrity mismatch")
            finally:
                os.close(target)
            result[name] = {"path": str(directory / ".tools" / name), "sha256": tool["sha256"]}
        os.fsync(snapshots)
        os.fsync(root)
    finally:
        if snapshots is not None:
            os.close(snapshots)
        os.close(root)
    return result


def _write(path, data):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    with os.fdopen(fd, "wb") as out:
        meta = os.fstat(out.fileno())
        if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1:
            raise ValueError("Unsafe media output")
        out.truncate(0)
        out.write(data)
        out.flush()
        os.fsync(out.fileno())


def _checkpoint(directory, name, fingerprint, outputs, action):
    marker = directory / (name + ".checkpoint.json")
    try:
        if marker.stat().st_size > 16384 or marker.is_symlink():
            raise ValueError("Invalid checkpoint")
        previous = json.loads(marker.read_text())
        if previous == {"fingerprint": fingerprint, "outputs": {n: _digest(directory / n) for n in outputs}}:
            return
    except (OSError, ValueError, KeyError):
        pass
    # Fixed internal filenames only. Remove failed outputs without following them;
    # neither retrying encoders nor afconvert may truncate an old symlink/hardlink.
    for name in outputs:
        if Path(name).name != name:
            raise ValueError("Invalid checkpoint output")
        try:
            (directory / name).unlink()
        except FileNotFoundError:
            pass
    action()
    for name in outputs:
        fd = os.open(directory / name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        try:
            if not stat.S_ISREG(os.fstat(fd).st_mode):
                raise ValueError("Invalid checkpoint output")
            os.fsync(fd)
        finally:
            os.close(fd)
    record = {"fingerprint": fingerprint, "outputs": {n: _digest(directory / n) for n in outputs}}
    _write(directory / ".checkpoint-stage", json.dumps(record, sort_keys=True).encode())
    os.replace(directory / ".checkpoint-stage", marker)
    fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def _run(argv, cwd, timeout):
    # Inherit the OUTER supervisor's process group: cancellation reaps every child.
    # No new session/group here. Never capture source/tool stderr into logs/errors.
    # Fail closed if a caller bypasses the existing owned worker supervisor.
    # Its process group is what reaps tool descendants on cancel/drop/deadline.
    import resource
    if os.getpgrp() != os.getpid():
        raise ValueError("Media requires an owned isolated worker process group")
    for kind, maximum in ((resource.RLIMIT_CPU, 900), (resource.RLIMIT_FSIZE, MAX_BYTES), (resource.RLIMIT_CORE, 0)):
        soft, _ = resource.getrlimit(kind)
        if soft == resource.RLIM_INFINITY or soft > maximum:
            raise ValueError("Media requires bounded worker resource limits")
    try:
        subprocess.run(argv, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL, timeout=timeout, check=True,
                       env={"PATH": "/usr/bin:/bin", "HOME": str(cwd), "TMPDIR": str(cwd), "LANG": "en_US.UTF-8"})
    except (OSError, subprocess.SubprocessError):
        raise ValueError("Local media tool failed or timed out") from None


def _work_bytes(directory):
    pending = [(directory, 0)]
    total = count = 0
    while pending:
        current, depth = pending.pop()
        with os.scandir(current) as entries:
            for entry in entries:
                count += 1
                if count > 512 or entry.is_symlink():
                    raise ValueError("Invalid media working set")
                if entry.is_dir(follow_symlinks=False) and depth == 0:
                    pending.append((entry.path, 1))
                elif entry.is_file(follow_symlinks=False):
                    total += entry.stat(follow_symlinks=False).st_size
                else:
                    raise ValueError("Invalid media working set")
    return total


def _timestamp(ms):
    return f"{ms // 3600000:02}:{ms // 60000 % 60:02}:{ms // 1000 % 60:02}.{ms % 1000:03}"


def render_selected(generate_videos, selected, scenes, config, directory, approval_current, run=_run):
    """Return verified-file descriptors (hash/bytes, NOT open FDs), or None when OFF.

    config is trusted parent-only {tools:{say,afconvert,ffmpeg,font:{path,sha256}},
    voice:'Samantha',license_acknowledged:true}. Never construct it from source/model
    text or expose it as worker/IPC user parameters. Production caller MUST run this
    inside WorkerSupervisor's process group with bounded RLIMIT/outer deadline.
    approval_current rechecks persisted active revision/selection before EACH launch.
    """
    if not generate_videos or not selected:
        return None
    if not approval_current():
        raise ValueError("Media approval is no longer current")
    validate_scenes(scenes)
    if not isinstance(config, dict) or set(config) != {"tools", "voice", "license_acknowledged"}:
        raise ValueError("Configure trusted local media tools first")
    if config["license_acknowledged"] is not True or config["voice"] != "Samantha":
        raise ValueError("Local tool/voice license acknowledgement required")
    tools = config["tools"]
    if not isinstance(tools, dict) or set(tools) != {"say", "afconvert", "ffmpeg", "font"}:
        raise ValueError("Configure trusted local media tools first")
    for tool in tools.values():
        if not isinstance(tool, dict) or set(tool) != {"path", "sha256"}:
            raise ValueError("Invalid trusted tool configuration")
        path = Path(tool["path"])
        # Filters include a font filename: prohibit filter grammar in this trusted path too.
        if not path.is_absolute() or any(c in str(path) for c in "':,;[]\\\n"):
            raise ValueError("Invalid trusted tool path")
        if _digest(path)["sha256"] != tool["sha256"]:
            raise ValueError("Trusted media tool integrity mismatch")
    directory = Path(directory)
    directory.mkdir(mode=0o700, parents=False, exist_ok=True)
    if directory.is_symlink() or directory.stat().st_mode & 0o077:
        raise ValueError("Media work directory must be private")
    fingerprint = hashlib.sha256(json.dumps({"version": VERSION, "tool_binding": TOOL_BINDING, "config": config, "scenes": scenes}, sort_keys=True).encode()).hexdigest()
    original_tools = tools
    tools = _snapshot_tools(original_tools, directory)

    def dispatch(tool, args, cwd):
        # Each supervised child additionally has a 256MiB file-size ceiling.
        # Refuse the next stage above 512MiB; one stage can transiently add 256MiB.
        if _work_bytes(directory) > 2 * MAX_BYTES:
            raise ValueError("Media working set exceeds 512 MiB; retain checkpoints and free space")
        if not approval_current():
            raise ValueError("Media approval is no longer current")
        if tool in {"say", "afconvert"}:
            _verify_stock_tool(tool, original_tools[tool])
        for name in ([tool, "font"] if tool == "ffmpeg" else [tool]):
            for reference in (original_tools[name], tools[name]):
                if _digest(Path(reference["path"]))["sha256"] != reference["sha256"]:
                    raise ValueError("Trusted media tool integrity mismatch")
        # Stock speech follows the explicit root-system policy above, never fallback.
        # User encoder/font original paths are NEVER launched or used as font inputs.
        run([tools[tool]["path"], *args], cwd, 180)

    # Prove the EXACT encoder, audio codec, font and renderer before any TTS.
    # This silent capability probe is never a lesson asset or exported output.
    def capability():
        filter_text = "drawtext=fontfile=.tools/font:text=Local media capability:expansion=none:fontsize=24:fontcolor=white"
        dispatch("ffmpeg", ["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x182336:s=1280x720:r=24", "-f", "lavfi", "-i", "anullsrc=r=24000:cl=mono", "-vf", filter_text, "-t", "0.1", "-c:v", "h264_videotoolbox", "-b:v", "1200k", "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "+faststart", "capability.mp4"], directory)
    capability_fingerprint = hashlib.sha256(json.dumps({"version": VERSION, "tool_binding": TOOL_BINDING, "config": config}, sort_keys=True).encode()).hexdigest()
    _checkpoint(directory, "capability", capability_fingerprint, ["capability.mp4"], capability)

    elapsed = 0
    captions = ["WEBVTT\n"]
    transcript = []
    clips = []
    for index, scene in enumerate(scenes):
        work = directory / f"scene-{index:03}"
        work.mkdir(mode=0o700, exist_ok=True)
        if work.is_symlink() or work.stat().st_mode & 0o077:
            raise ValueError("Media scene directory must be private")
        _write(work / "narration.txt", scene["narration"].encode())
        _write(work / "slide.txt", _slide_text(scene).encode())
        def speak():
            dispatch("say", ["-v", "Samantha", "-r", "165", "-o", "speech.aiff", "-f", "narration.txt"], work)
        _checkpoint(work, "speech", fingerprint, ["speech.aiff"], speak)
        def convert():
            dispatch("afconvert", ["-f", "WAVE", "-d", "LEI16@24000", "-c", "1", "speech.aiff", "audio.wav"], work)
        _checkpoint(work, "narration", fingerprint + _digest(work / "speech.aiff")["sha256"], ["audio.wav"], convert)
        with wave.open(str(work / "audio.wav"), "rb") as audio:
            if audio.getparams()[:3] != (1, 2, 24000) or not 0 < audio.getnframes() <= 180 * 24000:
                raise ValueError("Invalid local narration audio")
            duration = (audio.getnframes() * 1000 + 23999) // 24000
            if not any(audio.readframes(audio.getnframes())):
                raise ValueError("Local narration is silent")
        if elapsed + duration > 600000:
            raise ValueError("Video exceeds ten-minute limit")
        # Every filter byte is constant; the font is the verified private snapshot.
        slide_filter = "drawtext=fontfile=../.tools/font:textfile=slide.txt:expansion=none:fontsize=24:fontcolor=white:x=64:y=40:line_spacing=8"
        def render():
            dispatch("ffmpeg", ["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x182336:s=1280x720:r=24", "-protocol_whitelist", "file", "-i", "audio.wav", "-vf", slide_filter, "-t", f"{duration / 1000:.3f}", "-c:v", "h264_videotoolbox", "-b:v", "1200k", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "96k", "-movflags", "+faststart", "scene.mp4"], work)
        _checkpoint(work, "render", fingerprint + _digest(work / "audio.wav")["sha256"], ["scene.mp4"], render)
        clips.append(f"file 'scene-{index:03}/scene.mp4'\n")
        caption_text = " ".join(scene["narration"].split())
        captions.append(f"{index + 1}\n{_timestamp(elapsed)} --> {_timestamp(elapsed + duration)}\n{caption_text}\n")
        transcript.append(scene["title"] + "\n" + scene["narration"])
        elapsed += duration
    _write(directory / "concat.txt", "".join(clips).encode())
    final_fingerprint = fingerprint + "".join(_digest(directory / f"scene-{i:03}/scene.mp4")["sha256"] for i in range(len(scenes)))
    def mux():
        dispatch("ffmpeg", ["-nostdin", "-v", "error", "-y", "-protocol_whitelist", "file", "-f", "concat", "-safe", "1", "-i", "concat.txt", "-c", "copy", "-movflags", "+faststart", "video.mp4"], directory)
    _checkpoint(directory, "mux", final_fingerprint, ["video.mp4"], mux)
    def decode():
        dispatch("ffmpeg", ["-nostdin", "-v", "error", "-xerror", "-protocol_whitelist", "file", "-i", "video.mp4", "-map", "0:v:0", "-map", "0:a:0", "-f", "null", "-"], directory)
    _checkpoint(directory, "decode", final_fingerprint + _digest(directory / "video.mp4")["sha256"], [], decode)
    _write(directory / "captions.vtt", ("\n".join(captions) + "\n").encode())
    _write(directory / "transcript.txt", ("\n\n".join(transcript) + "\n").encode())
    if not approval_current():
        raise ValueError("Media approval is no longer current")
    return {"duration_ms": elapsed, "width": 1280, "height": 720, "voice": "Samantha", "renderer_version": VERSION,
            "video": _digest(directory / "video.mp4"), "captions": _digest(directory / "captions.vtt"), "transcript": _digest(directory / "transcript.txt")}
