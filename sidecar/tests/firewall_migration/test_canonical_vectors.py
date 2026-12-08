"""Python alone produces canonical bytes; other languages consume those bytes."""
import hashlib
import json
from pathlib import Path

import pytest

from ccie_sidecar.firewall_migration.models import canonical_digest


VECTORS = json.loads((Path(__file__).parent / "fixtures/canonical_vectors.json").read_text(encoding="utf-8"))


@pytest.mark.parametrize("vector", VECTORS, ids=lambda vector: vector["id"])
def test_canonical_vectors(vector):
    canonical = vector["canonical_utf8"].encode("utf-8")
    assert hashlib.sha256(canonical).hexdigest() == vector["sha256"]
    assert canonical_digest(vector["source"]) == vector["sha256"]
    # Pin the producer's specified serialization, not a cross-language canonicalizer.
    assert json.dumps(vector["source"], sort_keys=True, ensure_ascii=False,
                      separators=(",", ":"), allow_nan=False).encode("utf-8") == canonical


def test_documented_hash_anchor():
    anchor = next(vector for vector in VECTORS if vector["id"] == "documented")
    assert anchor["canonical_utf8"] == '{"a":1,"b":2}'
    assert anchor["sha256"] == "43258cff783fe7036d8a43033f830adfc60ec037382473548ac742b888292777"
