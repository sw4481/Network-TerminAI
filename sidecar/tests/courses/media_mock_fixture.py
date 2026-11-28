"""Mock ONLY the stock macOS filesystem boundary in fake-runner tests.

Canonical stock argv paths remain real policy inputs. Private fixture bytes stand
in for root-owned OS files, so mutation/hash checks still execute. Encoder/font
filesystem, hashes, snapshots, links and actual helper launches are never mocked.
Dedicated stock-policy tests must not use this helper.
"""
from pathlib import Path
from unittest.mock import patch


def bind_stock_fixture(case, media, root, tools):
    digest = media._digest
    stock = {}
    for name in ("say", "afconvert"):
        reference = tools[name]
        case.assertEqual(Path(reference["path"]), root / name)
        stock[f"/usr/bin/{name}"] = Path(reference["path"])
        tools[name] = {**reference, "path": f"/usr/bin/{name}"}

    def stock_digest(path):
        return digest(stock.get(str(path), path))

    def verify_stock(name, tool):
        # Only these fixed identities cross the simulated OS trust boundary.
        if name not in {"say", "afconvert"} or tool["path"] != f"/usr/bin/{name}":
            raise ValueError("Only canonical stock macOS speech tools supported")
        if stock_digest(Path(tool["path"]))["sha256"] != tool["sha256"]:
            raise ValueError("Stock speech integrity mismatch")

    case.enterContext(patch.object(media, "_digest", side_effect=stock_digest))
    case.enterContext(patch.object(media, "_verify_stock_tool", side_effect=verify_stock))
    return {"tools": tools, "voice": "Samantha", "license_acknowledged": True}
