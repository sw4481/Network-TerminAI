import asyncio
import json

import pytest
from pydantic import ValidationError

from ccie_sidecar.agents import deepagents_tools
from ccie_sidecar.agents.code_exec import _execute_code_with_timeout


@pytest.mark.asyncio
async def test_wait_longer_than_sandbox_budget_does_not_hold_sandbox():
    tool = deepagents_tools.create_wait_for_status_tool()
    waiting = asyncio.create_task(tool.ainvoke({"seconds": 0.15}))
    try:
        await asyncio.sleep(0.01)
        assert not waiting.done()
        result = await asyncio.to_thread(
            _execute_code_with_timeout, "print('independent sandbox')", {}, 0.03
        )
        assert result["success"], result
        assert result["output"].strip() == "independent sandbox"
        outcome = json.loads(await asyncio.wait_for(waiting, timeout=2))
        assert outcome["wait_completed"] is True
        assert outcome["elapsed_seconds"] >= 0.15
    finally:
        if not waiting.done():
            waiting.cancel()
            with pytest.raises(asyncio.CancelledError):
                await waiting


@pytest.mark.asyncio
@pytest.mark.parametrize("seconds", [-1, 301, float("inf"), float("nan"), True, "150"])
async def test_wait_rejects_invalid_or_unbounded_duration(seconds):
    with pytest.raises(ValidationError):
        await deepagents_tools.create_wait_for_status_tool().ainvoke({"seconds": seconds})


@pytest.mark.asyncio
async def test_wait_is_cancellable_and_zero_is_valid():
    tool = deepagents_tools.create_wait_for_status_tool()
    assert json.loads(await tool.ainvoke({"seconds": 0}))["wait_completed"] is True
    waiting = asyncio.create_task(tool.ainvoke({"seconds": 300}))
    await asyncio.sleep(0.01)
    waiting.cancel()
    with pytest.raises(asyncio.CancelledError):
        await asyncio.wait_for(waiting, timeout=1)


@pytest.mark.parametrize("flag", [True, False, "true", None])
def test_rpc_passes_only_explicit_kanban_context(monkeypatch, flag):
    import io
    from ccie_sidecar.agents import deepagents_runtime as runtime
    from ccie_sidecar.server import run_loop

    captured = {}

    async def capture(**kwargs):
        captured.update(kwargs)
        return {"interrupted": False}

    monkeypatch.setattr(runtime, "deepagents_react_code_loop", capture)
    request = {"id": "synthetic", "method": "agent.react_code_loop", "params": {
        "agent_id": "network-architect", "message": "synthetic status check",
        "engine": "deepagents", "kanban_task": flag,
    }}
    run_loop(io.StringIO(json.dumps(request) + "\n"), io.StringIO())
    assert captured["ctx"]["kanban_task"] is (flag is True)


@pytest.mark.asyncio
@pytest.mark.parametrize("kanban,architect,budget", [(True, True, None), (True, False, None), (False, True, None), ("true", False, None), (True, True, 5), (True, False, 5)])
async def test_runtime_wires_wait_to_kanban_parent_and_specialists_only(monkeypatch, kanban, architect, budget):
    from langchain_core.language_models.fake_chat_models import FakeListChatModel
    from langchain_core.tools import StructuredTool
    from ccie_sidecar import agent
    from ccie_sidecar.agents import architect_subagents, deepagents_runtime as runtime, deepagents_stream

    tool = StructuredTool.from_function(lambda: "synthetic", name="execute_python_code", description="Synthetic execution")
    monkeypatch.setattr(agent, "get_saved_config", lambda: {"provider": "openai", "model": "synthetic", "max_agent_steps": budget})
    monkeypatch.setattr(runtime, "build_chat_model", lambda config: FakeListChatModel(responses=["unused"]))
    monkeypatch.setattr(runtime, "create_execute_python_code_tool", lambda **kwargs: tool)
    monkeypatch.setattr(runtime, "create_catalog_search_tool", lambda *_: None)
    monkeypatch.setattr(architect_subagents, "build_architect_direct_tool", lambda **kwargs: (tool, []))
    monkeypatch.setattr(architect_subagents, "build_vendor_subagents", lambda **kwargs: [{
        "name": "synthetic-specialist", "description": "Synthetic", "system_prompt": "Synthetic", "tools": [tool],
    }])
    captured = {}

    def construct(**kwargs):
        captured.update(kwargs)
        return object()

    async def stream(*args, **kwargs):
        return {"interrupted": False, "final_emitted": True, "steps": 1}

    monkeypatch.setattr(runtime, "create_deep_agent", construct)
    monkeypatch.setattr(deepagents_stream, "run_and_stream", stream)
    events = []
    await runtime.deepagents_react_code_loop(
        {"agent_id": "network-architect" if architect else "synthetic", "system_prompt": "Synthetic"},
        "synthetic check", {"kanban_task": kanban}, events.append,
    )
    assert "tools" in captured, events
    assert ("wait_for_status" in [t.name for t in captured["tools"]]) is (kanban is True)
    for specialist in captured.get("subagents", []):
        effective_tools = specialist.get("tools", captured["tools"])
        assert "execute_python_code" in [t.name for t in effective_tools]
        assert ("wait_for_status" in [t.name for t in effective_tools]) is (kanban is True)
