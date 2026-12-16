"""Native Kanban acceptance with an isolated HOME; no AI or device execution.

Build the development app and start Vite, then run:
  python3 -I scripts/tests/kanban_native_interactions.py [drop|details]
Requires macOS, cliclick, and permission to control/capture the test app.
SQLite is used only for fixture setup; assertions observe the native UI.
"""
import http.server
import json
import os
from pathlib import Path
import plistlib
import queue
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
import uuid

REPO = Path(__file__).resolve().parents[2]
ROOT = Path(tempfile.mkdtemp(prefix="terminai-kanban-interactions."))
HOME = ROOT / "home"
HOME.mkdir()
(HOME / "tmp").mkdir()
BUNDLE_ID = "com.terminai.kanban-test." + uuid.uuid4().hex[:12]
bundle = ROOT / "KanbanAcceptance.app"
contents = bundle / "Contents"
(contents / "MacOS").mkdir(parents=True)
os.link(REPO / "src-tauri/target/debug/TerminAI", contents / "MacOS/TerminAI")
(contents / "Info.plist").write_bytes(plistlib.dumps({
    "CFBundleName": "Kanban Acceptance", "CFBundleIdentifier": BUNDLE_ID,
    "CFBundleExecutable": "TerminAI", "CFBundlePackageType": "APPL",
    "CFBundleVersion": "1", "NSHighResolutionCapable": True,
}))
receipts = queue.Queue()


class Receiver(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        receipts.put(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        self.send_response(200)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()

    def log_message(self, *_):
        pass


server = http.server.HTTPServer(("127.0.0.1", 0), Receiver)
threading.Thread(target=server.serve_forever, daemon=True).start()
env = {"HOME": str(HOME), "TMPDIR": str(HOME / "tmp"),
       "PATH": "/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin",
       "CCIE_REPO_ROOT": str(REPO), "CCIE_FORCE_VENV": "1",
       "RUST_LOG": "warn", "LANG": "en_US.UTF-8"}
launch = ["open", "-n", "-W", "-a", str(bundle),
          "--stdout", str(ROOT / "app.log"), "--stderr", str(ROOT / "app.log")]
for name, value in env.items():
    launch.extend(["--env", name + "=" + value])
app = subprocess.Popen(launch, env=env, cwd=REPO)
info = None
pid = None


def osa(script):
    return subprocess.check_output(["osascript", "-e", script], text=True).strip()


def evaluate(code):
    marker = uuid.uuid4().hex
    script = "(async()=>{let value;try{value={ok:true,result:await(async()=>{" + code + "})()}}catch(e){value={ok:false,error:String(e)}};await fetch(" + json.dumps(f"http://localhost:{server.server_port}/result") + ",{method:'POST',body:JSON.stringify({marker:" + json.dumps(marker) + ",...value})})})()"
    request = urllib.request.Request(f"http://127.0.0.1:{info['port']}/eval",
        data=json.dumps({"browserId": "main", "script": script}).encode(),
        headers={"Authorization": "Bearer " + info["token"], "Content-Type": "application/json"})
    urllib.request.urlopen(request, timeout=3).read()
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        receipt = receipts.get(timeout=max(.01, deadline - time.monotonic()))
        if receipt["marker"] == marker:
            assert receipt["ok"], receipt.get("error")
            return receipt.get("result")
    raise TimeoutError("Native UI did not return a receipt")


def wait_ui(code):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if evaluate(code):
            return
        time.sleep(.05)
    raise AssertionError("Native UI condition was not reached: " + code)


def point(selector, board_only=True):
    # WKWebView does not provide reliable window.outerHeight/screenY values.
    clip = "document.querySelector('.kanban-board').getBoundingClientRect()" if board_only else "({left:0,right:innerWidth,top:0,bottom:innerHeight})"
    x, y, viewport_width, viewport_height = evaluate("const e=document.querySelector(" + json.dumps(selector) + ");if(!e)throw Error('missing target');const r=e.getBoundingClientRect();const b=" + clip + ";const left=Math.max(r.left,b.left),right=Math.min(r.right,b.right,innerWidth),top=Math.max(r.top,b.top),bottom=Math.min(r.bottom,b.bottom,innerHeight);if(right<=left||bottom<=top)throw Error('target outside viewport');return [(left+right)/2,(top+bottom)/2,innerWidth,innerHeight];")
    frame = osa(f'tell application "System Events" to tell (first process whose unix id is {pid}) to return (position of window 1) & (size of window 1)')
    left, top, width, height = [float(value.strip()) for value in frame.split(",")]
    assert abs(width - viewport_width) < 2, "Window changed during pointer calibration"
    return round(left + x), round(top + height - viewport_height + y)


def screenshot(name):
    if pid is None:
        return
    code = "import CoreGraphics; let a=CGWindowListCopyWindowInfo([.optionOnScreenOnly,.excludeDesktopElements],kCGNullWindowID) as! [[String:Any]]; for w in a where w[kCGWindowOwnerPID as String] as? Int == " + str(pid) + " { if (w[kCGWindowLayer as String] as? Int)==0 { print(w[kCGWindowNumber as String]!); break } }"
    window = subprocess.check_output(["swift", "-e", code], text=True, timeout=30).strip()
    if window:
        subprocess.run(["screencapture", "-x", "-l", window, str(ROOT / name)], check=True, capture_output=True)


try:
    discovery = HOME / "Library/Application Support/ccie-terminal/browser-control.json"
    deadline = time.monotonic() + 40
    while not discovery.exists():
        assert app.poll() is None, "Test app exited during launch"
        assert time.monotonic() < deadline, "Test app did not become ready"
        time.sleep(.1)
    info = json.loads(discovery.read_text())
    pid = int(osa('tell application "System Events" to get unix id of first process whose bundle identifier is "' + BUNDLE_ID + '"'))
    osa(f'tell application "System Events" to tell (first process whose unix id is {pid}) to set frontmost to true')
    wait_ui("return !!document.querySelector('[data-tab-type=kanban]');")
    evaluate("document.querySelector('[data-tab-type=kanban]').click();return true;")
    wait_ui("return !!document.querySelector('.kanban-board');")
    wait_ui("return document.visibilityState==='visible';")
    db = HOME / "Library/Application Support/ccie-terminal/sessions.db"
    assert db.is_file(), "Isolated database not created"
    with sqlite3.connect(db) as conn:
        conn.execute("INSERT INTO kanban_tasks(id,title,details,pane_context,status,result) VALUES ('fixture','Controlled task','CONTROLLED FULL INSTRUCTIONS','CONTROLLED TERMINAL CONTEXT','done','CONTROLLED SAVED RESULT')")
        conn.execute("INSERT INTO kanban_runs(id,task_id,generation,attempt,status) VALUES ('fixture-run','fixture',0,1,'done')")
    evaluate("await window.__TAURI__.event.emit('kanban://task_activity',{});return true;")
    wait_ui("return document.querySelector('.kanban-column-done .kanban-lane-count').textContent==='1';")
    evaluate("document.querySelector('.kanban-column-done .kanban-lane-toggle').click();return true;")
    wait_ui("return !!document.querySelector('.kanban-column-done .kanban-card');")
    time.sleep(.25)  # Settle the existing 160ms lane-width transition before pointer input.
    evaluate("const b=document.querySelector('.kanban-board');b.scrollLeft=b.scrollWidth;return true;")
    # Activate the web content with a harmless first click before testing controls.
    hx, hy = point('.kanban-title h1', board_only=False)
    osa(f'tell application "System Events" to tell (first process whose unix id is {pid}) to set frontmost to true')
    subprocess.run(['cliclick', f'c:{hx},{hy}'], check=True)
    wait_ui("return document.hasFocus() && document.visibilityState==='visible';")
    print('Native pointer readiness:', evaluate('return {focused:document.hasFocus(),visible:document.visibilityState};'), flush=True)
    if len(sys.argv) > 1 and sys.argv[1] == "details":
        x, y = point(".kanban-column-done .kanban-card p")
        subprocess.run(["cliclick", f"c:{x},{y}"], check=True)
        wait_ui("return !!document.querySelector('.kanban-detail');")
        state = evaluate("const p=document.querySelector('.kanban-detail');const r=p.getBoundingClientRect();return {focused:document.activeElement===p,visible:r.top>=0&&r.top<innerHeight,instructions:p.textContent.includes('CONTROLLED FULL INSTRUCTIONS'),context:p.textContent.includes('CONTROLLED TERMINAL CONTEXT'),result:p.textContent.includes('CONTROLLED SAVED RESULT')};")
        screenshot("details.png")
        assert all(state.values()), state
        print("PASS: native card-body click reveals/focuses full details", flush=True)
    else:
        evaluate("window.__kanbanDragEvents=[];for(const t of ['pointerdown','pointerup','mousedown','mouseup','dragstart','dragover','drop','dragend'])document.addEventListener(t,e=>{if(window.__kanbanDragEvents.length<60)window.__kanbanDragEvents.push({type:t,trusted:e.isTrusted,x:e.clientX,y:e.clientY,tag:e.target.tagName,cls:e.target.className?.baseVal??e.target.className})},true);return true;")
        x, y = point(".kanban-column-done .kanban-drag-handle")
        tx, ty = point(".kanban-column-cancelled .kanban-lane-toggle")
        subprocess.run(["cliclick", "-w", "150", f"m:{x},{y}", f"dd:{x},{y}", f"dm:{x+12},{y+12}", f"dm:{tx},{ty}", f"du:{tx},{ty}"], check=True)
        time.sleep(.3)
        events = evaluate("return window.__kanbanDragEvents;")
        print("Native drag events:", json.dumps(events), flush=True)
        wait_ui("return document.querySelector('.kanban-column-cancelled .kanban-lane-count').textContent==='1' && !!document.querySelector('.kanban-column-cancelled .kanban-card');")
        screenshot("drop.png")
        print("PASS: physical native drag moves the controlled card from Done to Cancelled", flush=True)
except Exception:
    try:
        screenshot("failure.png")
    except Exception:
        pass
    raise
finally:
    print("Acceptance artifacts:", ROOT, flush=True)
    # Never launch a closed fixture app merely to send its quit event.
    if app.poll() is None:
        subprocess.run(["osascript", "-e", 'if application id "' + BUNDLE_ID + '" is running then\ntell application id "' + BUNDLE_ID + '" to quit\nend if'], capture_output=True, timeout=10)
    try:
        app.wait(timeout=8)
    except subprocess.TimeoutExpired:
        app.terminate()
        app.wait(timeout=5)
    server.shutdown()
