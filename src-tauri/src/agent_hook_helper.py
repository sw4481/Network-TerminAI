"""App-managed hook transport: bounded metadata and explicitly opted-in final text."""
import json
import os
import sys
import urllib.request

MAX_INPUT = 1024 * 1024


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, response, code, message, headers, new_url):
        # Never forward this loopback-only bearer, even to another loopback port.
        return None


def identity(value):
    return isinstance(value, str) and 0 < len(value.encode("utf-8")) <= 128 and all(ord(c) >= 32 and ord(c) != 127 for c in value)


def payload(agent, event, epoch, raw, env, response_previews=False):
    if agent not in ("claude-code", "codex") or not isinstance(raw, dict):
        return None
    pane, generation = env.get("CCIE_PANE_ID"), env.get("CCIE_PTY_GENERATION")
    if agent == "codex":
        if raw.get("type") != "agent-turn-complete":
            return None
        session, mapped, state = raw.get("thread-id"), "codex_turn_complete", "waiting"
    else:
        if raw.get("hook_event_name") != event:
            return None
        session = raw.get("session_id")
        mapping = {"UserPromptSubmit": ("user_prompt_submit", "working"), "PreToolUse": ("pre_tool_use", "working"), "PostToolUse": ("post_tool_use", "working"), "PostToolUseFailure": ("post_tool_use_failure", "working"), "PermissionRequest": ("permission_request", "waiting"), "Stop": ("stop", "idle")}
        if event == "Notification":
            if raw.get("notification_type") != "permission_prompt":
                return None
            mapped, state = "permission_prompt", "waiting"
        else:
            mapped, state = mapping.get(event, (None, None))
        if not state:
            return None
    if not identity(pane):
        return None
    body = {"paneId": pane, "agentType": agent, "state": state}
    # Bad/missing companion metadata must not suppress legacy activity dots.
    if mapped and all(identity(v) for v in (generation, session, epoch)):
        body["companion"] = {"epoch": epoch, "pty_generation": generation, "session_id": session, "event": mapped}
        if response_previews and mapped in ("stop", "codex_turn_complete"):
            field = "last-assistant-message" if agent == "codex" else "last_assistant_message"
            answer = raw.get(field)
            if isinstance(answer, str):
                # Never consult transcripts, paths, tool arguments or terminal buffers.
                try:
                    excerpt = answer.encode("utf-8")[:16000].decode("utf-8", errors="ignore")
                except UnicodeError:
                    excerpt = ""
                if excerpt:
                    body["companion"]["response_preview"] = excerpt
    return body


def main():
    # Fixed argv captured at installation; never read epoch from discovery or stdin.
    if len(sys.argv) < 6:
        return
    _, port, token, epoch, agent, event, *extra = sys.argv
    response_previews = bool(extra and extra[0] == "--response-previews")
    if response_previews:
        extra = extra[1:]
    if agent == "codex":
        text = extra[0] if len(extra) == 1 else ""
    else:
        text = sys.stdin.buffer.read(MAX_INPUT + 1)
    try:
        if len(text.encode("utf-8") if isinstance(text, str) else text) > MAX_INPUT:
            return
        body = payload(agent, event, epoch, json.loads(text), os.environ, response_previews)
        if body is None:
            return
        request = urllib.request.Request("http://127.0.0.1:" + str(int(port)) + "/agent_status", data=json.dumps(body).encode("utf-8"), headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"})
        # No environment proxy: token is for the authenticated loopback route only.
        with urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect()).open(request, timeout=2) as response:
            response.read(4096)
    except (ValueError, OSError, TypeError, RecursionError):
        return


if __name__ == "__main__":
    main()
