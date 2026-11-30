#!/usr/bin/env python3
"""Opt-in ACTUAL debug-app check. Run only after coordinator confirms BINARY READY.
No builds, provider calls, pointer movement, production profile discovery, or third-party packages.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request
import uuid

ROOT = Path(__file__).resolve().parents[2]
SWIFT = Path(__file__).with_suffix(".swift")
COMMON = """
const invoke=(command,args={})=>window.__TAURI_INTERNALS__.invoke(command,args);
const wait=async (predicate,budget=5000)=>{const until=Date.now()+budget;do{const v=await predicate();if(v)return v;await new Promise(r=>setTimeout(r,80));}while(Date.now()<until);throw Error('bounded-check');};
const checkbox=()=>{const label=[...document.querySelectorAll('.settings-overlay label[for]')].find(e=>e.textContent.trim()==='Desktop attention companion');return label&&document.getElementById(label.htmlFor);};
const settings=async value=>{document.querySelector('.tab-settings')?.click();const box=await wait(()=>{const b=checkbox();return b&&!b.disabled&&b;});if(box.checked===value)throw Error('unexpected-setting');box.click();await wait(()=>box.checked===value&&!box.disabled);const s=await invoke('attention_get_state');document.querySelector('.settings-overlay .close-btn')?.click();return s;};
"""
STEPS = {
    "ready": "await wait(()=>document.querySelector('.tab-settings')&&window.__TAURI_INTERNALS__,20000);return {ok:true};",
    "enable": "const s=await settings(true);const p=await invoke('attention_set_response_previews',{enabled:true});return {ok:s.enabled===true&&p.response_previews_enabled===true};",
    "waiting": """const {useTabs}=await import('/src/state/tabsStore.ts');const tab=await wait(()=>useTabs.getState().activeTabId);const s=await invoke('attention_get_state');
const source={kind:'agent_panel',tab_id:tab,agent_id:'general'};const sequence=await invoke('attention_source_sequence',{source});if(sequence!=null&&sequence!==0)throw Error('source-not-fresh');
const f={source,epoch:s.epoch,run_id:'attention-runtime-'+crypto.randomUUID()};window.__attentionRuntimeFixture=f;
await invoke('attention_publish',{publication:{...f,sequence:1,signal:'started',incident_id:null,reason:null}});
const result=await invoke('attention_publish',{publication:{...f,sequence:2,signal:'needs_input',incident_id:'runtime-approval',reason:'approval_required'}});
return {ok:result.notices.some(n=>n.run_id===f.run_id&&n.kind==='needs_input')};""",
    "expand": "await invoke('attention_set_expanded',{expanded:true,keyboard:true});return {ok:true};",
    "input_visit": """const f=window.__attentionRuntimeFixture;const key=f.source.tab_id+'::general';const focused=()=>document.activeElement?.closest('[data-attention-bucket]')?.getAttribute('data-attention-bucket')===key;
try{await wait(()=>document.hasFocus()&&focused());}catch{}const s=await invoke('attention_get_state');const pending=s.notices.some(n=>n.run_id===f.run_id&&n.kind==='needs_input');
return {ok:document.hasFocus()&&focused()&&pending,bucket_rendered:[...document.querySelectorAll('[data-attention-bucket]')].some(e=>e.getAttribute('data-attention-bucket')===key),bucket_focused:focused(),input_pending:pending,document_focused:document.hasFocus()};""",
    "finished": """const f=window.__attentionRuntimeFixture;
await invoke('attention_publish',{publication:{...f,sequence:3,signal:'resumed',incident_id:'runtime-approval',reason:null}});
await invoke('attention_publish',{publication:{...f,sequence:4,signal:'finished',incident_id:null,reason:'run_finished'},responsePreview:'Synthetic preview: OSPF neighbors synchronized and the requested checks completed.'});
await new Promise(r=>setTimeout(r,250));const s=await invoke('attention_get_state');return {ok:s.notices.some(n=>n.run_id===f.run_id&&n.kind==='finished'&&n.preview==='Synthetic preview: OSPF neighbors synchronized and the requested checks completed.')};""",
    "finished_visit": """const f=window.__attentionRuntimeFixture;const focused=()=>document.activeElement?.closest('[data-attention-bucket]')?.getAttribute('data-attention-bucket')===f.source.tab_id+'::general';
await wait(async()=>{const s=await invoke('attention_get_state');return document.hasFocus()&&focused()&&!s.notices.some(n=>n.run_id===f.run_id);});
const cleared=!(await invoke('attention_get_state')).notices.some(n=>n.run_id===f.run_id);return {ok:document.hasFocus()&&focused()&&cleared,document_focused:document.hasFocus(),bucket_focused:focused(),finished_cleared:cleared};""",
    "preview_off": "const f=window.__attentionRuntimeFixture;const s=await invoke('attention_set_response_previews',{enabled:false});return {ok:s.response_previews_enabled===false&&s.notices.some(n=>n.run_id===f.run_id&&n.kind==='finished'&&n.preview==null)};",
    "disable": "const s=await settings(false);return {ok:s.enabled===false&&s.notices.length===0};",
    "cleanup": "await invoke('attention_set_enabled',{enabled:false});return {ok:true};",
}

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_args, **_kwargs):
        raise RuntimeError("redirect-rejected")


def validate_snapshot(value):
    def pid(number):
        return type(number) is int and 0 < number <= 2147483647

    if not isinstance(value, dict) or value.get("ok") is not True:
        raise ValueError("invalid-prelaunch-snapshot")
    existing, protected, original = (value.get(key) for key in ("existing_pids", "protected_pids", "pid"))
    for numbers in (existing, protected):
        if type(numbers) is not list or not all(pid(number) for number in numbers) or len(set(numbers)) != len(numbers):
            raise ValueError("invalid-prelaunch-pid-list")
    if not existing or not set(protected) <= set(existing) or not pid(original) or original not in existing:
        raise ValueError("inconsistent-prelaunch-snapshot")
    return original, existing, protected


def self_check():
    valid = {"ok": True, "pid": 100, "existing_pids": [100, 200], "protected_pids": [200]}
    assert validate_snapshot(valid) == (100, [100, 200], [200])
    for update in ({"ok": 1}, {"pid": True}, {"pid": 300}, {"existing_pids": []},
                   {"existing_pids": [100, True]}, {"existing_pids": [100, 100]},
                   {"existing_pids": [100, 2147483648]}, {"existing_pids": "100,200"},
                   {"protected_pids": [300]}, {"protected_pids": [0]}, {"protected_pids": None}):
        try:
            validate_snapshot({**valid, **update})
        except ValueError:
            continue
        raise AssertionError("invalid snapshot accepted")
    print("PASS prelaunch_snapshot_validation")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary-ready", action="store_true", help="explicit coordinator authorization; never builds")
    parser.add_argument("--self-test", action="store_true", help="pure validation checks; no app or profile access")
    args = parser.parse_args()
    if args.self_test:
        self_check()
        return 0
    if not args.binary_ready:
        parser.error("Coordinator must confirm BINARY READY before --binary-ready is used")
    binary = (ROOT / "src-tauri/target/debug/TerminAI").resolve()
    if not binary.is_file() or str(binary).startswith("/Applications/"):
        parser.error("Expected prebuilt repository debug executable is unavailable")
    bun = shutil.which("bun")
    if not bun:
        parser.error("bun is unavailable; no dependency installation attempted")
    try:
        for family, host in [(socket.AF_INET, "127.0.0.1"), (socket.AF_INET6, "::1")]:
            with socket.socket(family) as port:
                if family == socket.AF_INET6:
                    port.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
                port.bind((host, 1420))  # Never reuse either loopback family's dev server.
    except OSError:
        parser.error("Port 1420 is occupied; existing processes were not touched")
    profile = Path(tempfile.mkdtemp(prefix="terminai-attention-app-"))
    print(f"PROFILE {profile}", flush=True)
    env = {key: os.environ[key] for key in ("PATH", "SHELL", "TMPDIR", "LANG") if key in os.environ}
    env.update(HOME=str(profile), CODEX_HOME=str(profile / ".codex"),
               CLAUDE_CONFIG_DIR=str(profile / ".claude"), PYTHON_DOTENV_DISABLED="1",
               CCIE_REPO_ROOT=str(ROOT), SWIFT_MODULECACHE_PATH=str(profile / "swift-cache"),
               CLANG_MODULE_CACHE_PATH=str(profile / "clang-cache"))
    # Keep Bun AND Vite from loading repository dotenv files; cache stays in this profile.
    config = profile / "vite.config.mjs"
    config.write_text("import base from " + json.dumps((ROOT / "vite.config.ts").as_uri())
        + ";export default env=>({...base(env),envDir:false,cacheDir:"
        + json.dumps(str(profile / "node_modules/.vite")) + "});")
    processes, logs = [], []
    phase = "preflight"
    app = None
    connection = None
    original = 0
    existing_pids, protected_pids = [], []
    deadline = time.monotonic() + 180
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())

    def native(command):
        nonlocal phase
        phase = "AX_" + command
        if app is not None and (app.poll() is not None or os.getpgid(app.pid) != app.pid):
            raise RuntimeError("own-app-exited-or-group-mismatch")
        command_args = ["/usr/bin/swift", str(SWIFT), command]
        if command != "frontmost":
            if app is None or not existing_pids or app.pid in existing_pids:
                raise RuntimeError("invalid-own-app-target")
            command_args += [str(app.pid), str(binary),
                             ",".join(map(str, existing_pids)), ",".join(map(str, protected_pids))]
            if command == "restore":
                command_args += [str(original)]
        remaining = 10 if command == "restore" else deadline - time.monotonic()
        if remaining <= 0:
            raise RuntimeError("overall-timeout")
        result = subprocess.run(command_args, env=env, cwd=profile, capture_output=True, timeout=min(35, remaining))
        with (profile / "ax-driver.log").open("ab") as log:
            log.write(result.stderr)
        value = json.loads(result.stdout)
        if result.returncode or not value.get("ok"):
            raise RuntimeError("own-app-AX-check-failed")
        return value

    def post(route, body):
        if time.monotonic() > deadline:
            raise RuntimeError("overall-timeout")
        port, token = connection
        request = urllib.request.Request(f"http://127.0.0.1:{port}/{route}",
            json.dumps(body).encode(), {"Content-Type": "application/json", "Authorization": "Bearer " + token})
        with http.open(request, timeout=3) as response:
            return json.loads(response.read(1024 * 1024))

    def evaluate(step):
        nonlocal phase
        phase = step
        nonce = uuid.uuid4().hex
        prefix = "#attention-check-" + nonce + "-"
        report = f"value=>window.location.hash={json.dumps(prefix)}+encodeURIComponent(JSON.stringify(value))"
        script = "(async()=>{" + COMMON + STEPS[step] + "})().then(" + report + ").catch(()=> (" + report + ")({ok:false}));"
        post("eval", {"browserId": "main", "script": script})
        until = min(deadline, time.monotonic() + (24 if step == "ready" else 9))
        while time.monotonic() < until:
            url = urllib.parse.urlsplit(post("get_url", {"browserId": "main"})["url"])
            if url.scheme != "http" or url.hostname not in ("localhost", "127.0.0.1") or url.port != 1420:
                raise RuntimeError("unexpected-own-webview-origin")
            fragment = "#" + url.fragment
            if fragment.startswith(prefix):
                metrics = json.loads(urllib.parse.unquote(fragment[len(prefix):]))
                allowed = {"ok", "bucket_rendered", "bucket_focused", "input_pending", "document_focused", "finished_cleared"}
                if not isinstance(metrics, dict) or not metrics.keys() <= allowed or any(type(value) is not bool for value in metrics.values()):
                    raise RuntimeError("synthetic-boolean-report-invalid")
                if not metrics.get("ok"):
                    print("FAIL " + step + " " + json.dumps(metrics, sort_keys=True), flush=True)
                    raise RuntimeError("synthetic-boolean-check-failed")
                print("PASS " + step + " " + json.dumps(metrics, sort_keys=True), flush=True)
                return
            time.sleep(0.1)
        raise RuntimeError("own-webview-report-timeout")

    def require_native(**expected):
        until = min(deadline, time.monotonic() + 6)
        while time.monotonic() < until:
            actual = native("probe")
            if all(actual.get(key) == value for key, value in expected.items()):
                print("PASS native_state " + json.dumps(expected, sort_keys=True), flush=True)
                return
            time.sleep(0.15)
        print("FAIL native_state " + json.dumps({"expected": expected, "actual": actual}), flush=True)
        raise RuntimeError("native-window-state-failed")

    try:
        original, existing_pids, protected_pids = validate_snapshot(native("frontmost"))
        for name, argv in [("vite", [bun, "--no-env-file", "run", "dev", "--config", str(config)]), ("app", [str(binary)])]:
            phase = name + "_startup"
            log = (profile / (name + ".log")).open("wb")
            logs.append(log)
            process = subprocess.Popen(argv, env=env, cwd=ROOT, stdout=log, stderr=log, start_new_session=True)
            processes.append(process)
            if name == "vite":
                until = time.monotonic() + 20
                while time.monotonic() < until:
                    if process.poll() is not None:
                        raise RuntimeError("own-vite-exited")
                    try:
                        with http.open("http://localhost:1420/", timeout=1):
                            break
                    except OSError:
                        time.sleep(0.15)
                else:
                    raise RuntimeError("own-vite-not-ready")
            else:
                app = process
        phase = "own_profile_control_discovery"
        discovery = profile / "Library/Application Support/ccie-terminal/browser-control.json"
        until = time.monotonic() + 30
        while not discovery.exists() and time.monotonic() < until and app.poll() is None:
            time.sleep(0.15)
        if discovery.is_symlink() or not discovery.is_file():
            raise RuntimeError("own-profile-discovery-unavailable")
        info = json.loads(discovery.read_text())
        if type(info.get("port")) is not int or not 0 < info["port"] < 65536 or not isinstance(info.get("token"), str):
            raise RuntimeError("own-profile-discovery-invalid")
        connection = (info["port"], info["token"])
        for step in ("ready", "enable", "waiting"):
            evaluate(step)
        native("minimize")
        require_native(main_minimized=True, panel_on_screen=True)  # Passive before intentional expansion.
        evaluate("expand")  # Explicit controller expansion, not a fake source activation.
        require_native(main_minimized=True, panel_on_screen=True)
        native("open")
        print("METRICS source_open_native " + json.dumps(native("probe"), sort_keys=True), flush=True)
        require_native(main_minimized=False)
        evaluate("input_visit")
        native("minimize")
        evaluate("finished")
        require_native(main_minimized=True, panel_on_screen=True)
        evaluate("expand")
        require_native(main_minimized=True, panel_on_screen=True)
        evaluate("preview_off")
        native("open")
        evaluate("finished_visit")
        require_native(main_minimized=False)
        evaluate("disable")
        require_native(panel_exists=False, panel_on_screen=False)
        print("PASS actual_app_synthetic_attention_lifecycle", flush=True)
        return 0
    except Exception:
        print("FAIL " + phase + " (inspect only retained own-profile logs)", flush=True)
        return 1
    finally:
        if connection and app and app.poll() is None:
            try:
                evaluate("cleanup")
            except Exception:
                pass
        if app and app.poll() is None:
            try:
                native("restore")
            except Exception:
                pass
        for process in reversed(processes):
            try:
                os.killpg(process.pid, signal.SIGTERM)
                process.wait(timeout=4)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=2)
            except ProcessLookupError:
                pass
        for log in logs:
            log.close()
        print("PASS own_process_roots_stopped" if all(p.poll() is not None for p in processes)
              else "FAIL own_process_roots_stopped", flush=True)
        print(f"RETAINED {profile} (app.log, vite.log, ax-driver.log)", flush=True)


if __name__ == "__main__":
    raise SystemExit(main())
