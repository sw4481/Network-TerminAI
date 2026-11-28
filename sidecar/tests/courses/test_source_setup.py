"""Public source-setup CLI with tool-boundary stubs; no real install/download/profile writes."""
import os
from pathlib import Path
import shutil
import subprocess

import pytest

pytestmark = pytest.mark.skipif(os.name != "posix", reason="Bash source-setup fixture requires a POSIX host")

ROOT = Path(__file__).resolve().parents[3]


def fixture(tmp_path):
    project = tmp_path / "project"
    project.mkdir()
    (project / "sidecar").mkdir()
    (project / ".env.example").write_text("# synthetic fixture, no credentials\n")
    shutil.copy2(ROOT / "setup.sh", project / "setup.sh")
    binaries = tmp_path / "bin"
    binaries.mkdir()
    for name in ("bun", "uv", "rustup", "cargo", "python3.12"):
        tool = binaries / name
        tool.write_text('#!/bin/sh\nprintf "%s\\n" "$0 $*" >> "$CALLS_LOG"\nexit 0\n')
        tool.chmod(0o700)
    env = {"PATH": f"{binaries}:{os.defpath}", "HOME": str(tmp_path / "home"), "CALLS_LOG": str(tmp_path / "calls")}
    return project, env


def test_clean_source_setup_creates_non_executable_resource_placeholder(tmp_path):
    project, env = fixture(tmp_path)
    subprocess.run(["/bin/bash", str(project / "setup.sh")], env=env, cwd=tmp_path, check=True, capture_output=True)
    assert (project / "sidecar/dist/python").is_dir()
    assert not (project / "sidecar/dist/python/bin/python3").exists()
    assert (project / ".env").is_file()
    calls = Path(env["CALLS_LOG"]).read_text()
    assert "install --frozen-lockfile" in calls
    assert "sync --frozen --extra dev" in calls
    assert "scripts/fetch-whisper-model.mjs" in calls


def test_source_setup_never_overwrites_a_preexisting_portable_runtime(tmp_path):
    project, env = fixture(tmp_path)
    executable = project / "sidecar/dist/python/bin/python3"
    executable.parent.mkdir(parents=True)
    executable.write_bytes(b"preserve pre-existing runtime")
    subprocess.run(["/bin/bash", str(project / "setup.sh")], env=env, cwd=tmp_path, check=True, capture_output=True)
    assert executable.read_bytes() == b"preserve pre-existing runtime"
