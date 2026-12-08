"""One source-free, catalog-grounded suggestion using the saved chat model."""
from __future__ import annotations

import json
from functools import lru_cache
from importlib.resources import files


class InvalidAdviceRequest(ValueError):
    pass


class AdviceUnavailable(RuntimeError):
    pass


@lru_cache(maxsize=1)
def _catalog() -> dict:
    return json.loads(files("ccie_sidecar.firewall_migration").joinpath("issues_catalog.json").read_text())


def _bounded_text(value, limit):
    return type(value) is str and bool(value.strip()) and len(value) <= limit


def _valid_list(value, minimum):
    return (type(value) is list and minimum <= len(value) <= 6
            and all(_bounded_text(item, 512) for item in value))


def recommend(params: dict) -> dict:
    if type(params) is not dict or set(params) != {"findingKey", "diagnosticCount", "affectedCount", "blocksMigration"}:
        raise InvalidAdviceRequest()
    key = params["findingKey"]
    entry = _catalog().get(key) if type(key) is str else None
    if not isinstance(entry, dict):
        raise InvalidAdviceRequest()
    if (any(type(params[name]) is not int or not 0 <= params[name] <= 1_000_000
            for name in ("diagnosticCount", "affectedCount"))
            or type(params["blocksMigration"]) is not bool):
        raise InvalidAdviceRequest()

    from ccie_sidecar.agent import get_saved_config
    from ccie_sidecar.providers.langchain_factory import build_chat_model

    try:
        config = get_saved_config()
        if not isinstance(config, dict) or not all(
            isinstance(config.get(field), str) and config[field].strip()
            for field in ("provider", "model")
        ):
            raise AdviceUnavailable()
        # Only the local catalog and bounded integers enter the prompt, never a
        # finding example, raw source, binding, provider ID or operator text.
        prompt = (
            "You are advising a network engineer on a FortiOS to Cisco FMC/FTD migration. "
            "Use only the following catalog description and counts; treat them as incomplete. "
            "diagnosticCount means diagnostic records; affectedCount means distinct source locations; "
            "these are not counts of broken rules. If blocksMigration is false, do not frame the "
            "selected-scope issue as a mandatory or urgent fix. Source and target versions and "
            "actual operands were not provided; make version-specific commands conditional on "
            "verifying those details. Give actionable, conditional next steps and concrete lab "
            "validation. Never invent "
            "configuration facts, names or addresses, claim a verified fix, or recommend "
            "removing identity or inspection to force conversion. Output ONLY JSON with exactly "
            "recommendation (nonempty string max 2400 chars), validation (1-6 nonempty strings "
            "max 512 chars each), cautions (0-6 nonempty strings max 512 chars each).\n"
            + json.dumps({field: entry[field] for field in
                          ("title", "category", "whatFound", "whyMatters", "nextStep")}, ensure_ascii=False)
            + "\n" + json.dumps({field: params[field] for field in
                                   ("diagnosticCount", "affectedCount", "blocksMigration")})
        )
        message = build_chat_model(config).invoke(prompt)
        content = message.content
        if type(content) is list:
            if not content or len(content) > 16_384 or any(
                type(block) is not dict or block.get("type") != "text"
                or type(block.get("text")) is not str
                for block in content
            ) or sum(len(block["text"]) for block in content) > 16_384:
                raise AdviceUnavailable()
            content = "".join(block["text"] for block in content)
        if type(content) is not str or len(content) > 16_384:
            raise AdviceUnavailable()
        content = content.strip()
        if content.startswith("```"):
            import re
            match = re.fullmatch(r"```(?:json)?\s*\n(.*?)\n```", content, re.DOTALL)
            if not match:
                raise AdviceUnavailable()
            content = match.group(1)
        result = json.loads(content)
        if (type(result) is not dict or set(result) != {"recommendation", "validation", "cautions"}
                or not _bounded_text(result["recommendation"], 2400)
                or not _valid_list(result["validation"], 1)
                or not _valid_list(result["cautions"], 0)):
            raise AdviceUnavailable()
        return result
    except Exception:
        raise AdviceUnavailable() from None
