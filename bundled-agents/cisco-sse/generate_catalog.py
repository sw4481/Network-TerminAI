"""Offline SSE catalog generation using the existing updater normalizer.

Run from a trusted checkout with the sidecar interpreter and -I. Arguments:
  generate_catalog.py DOWNLOAD_MANIFEST OUTPUT_DIRECTORY
Manifest: [{"url": exact_official_download_url, "path": isolated_local_yaml}, ...].
Downloads are data only. This script makes no network calls and installs nothing.
"""
from __future__ import annotations

import hashlib
import json
import sys
from collections import Counter
from pathlib import Path
from urllib.parse import urlsplit

import yaml

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "sidecar" / "src"))
from ccie_sidecar.agents.api_catalog_update import ApiCatalogUpdater  # noqa: E402


def main():
    manifest, output = Path(sys.argv[1]), Path(sys.argv[2])
    updater = ApiCatalogUpdater()
    config = updater.sources["cisco_sse"]
    records, sources, seen = [], [], set()
    for source in json.loads(manifest.read_text()):
        url = source["url"]
        # Auth is inspected during discovery, never exposed as an operation.
        if "/reference/auth/" in url:
            continue
        updater._approved_url(url, config)
        raw = Path(source["path"]).read_bytes()
        document = yaml.safe_load(raw)
        provenance = {"source_url": url, "source_sha256": hashlib.sha256(raw).hexdigest(),
                      "retrieved_at": config["verified_at"]}
        generated, warnings = updater._spec_records(document, config, provenance)
        # Manifest order defines precedence: subfamily specifications before aggregates.
        additions = []
        for record in generated:
            key = (record["endpoint"]["method"], record["endpoint"]["path"])
            if key not in seen:
                seen.add(key)
                additions.append(record)
        records.extend(additions)
        included = {(r["endpoint"]["method"], r["endpoint"]["path"]) for r in generated}
        server = document["servers"][0]
        server_url = server["url"]
        for variable, definition in server.get("variables", {}).items():
            server_url = server_url.replace("{" + variable + "}", str(definition.get("default", "")))
        base = urlsplit(server_url).path.rstrip("/")
        omitted = [{"method": method.upper(), "path": base + path}
                   for path, item in document["paths"].items() for method in item
                   if method.upper() in updater.HTTP_METHODS and (method.upper(), base + path) not in included]
        sources.append({**provenance, "title": document["info"]["title"], "excluded_operations": omitted,
                        "published_operations": sum(method.upper() in updater.HTTP_METHODS
                            for item in document["paths"].values() for method in item),
                        "normalized_operations": len(generated), "included_operations": len(additions),
                        "duplicate_operations": len(generated) - len(additions), "warnings": warnings})
    records.sort(key=lambda r: (r["endpoint"]["path"], r["endpoint"]["method"]))
    keys = [(r["endpoint"]["method"], r["endpoint"]["path"]) for r in records]
    if len(keys) != len(set(keys)) or not records:
        raise ValueError("Empty or duplicate generated operation inventory")
    coverage = {"overview": "https://developer.cisco.com/docs/cloud-security/secure-access-api-reference-overview/",
                "verified_at": config["verified_at"], "deployment": "Commercial Global",
                "family_counts": dict(sorted(Counter(r["endpoint"]["path"].split("/")[1] for r in records).items())),
                "operation_count": len(records), "sources": sources,
                "exclusions": config["warnings"],
                "references": "All downloaded specifications use local # references; existing normalizer resolves input refs. Response schemas are not executable inputs.",
                "coverage": "Partial: current downloadable resource specifications only; not a complete product inventory. Australia operation parity is not asserted."}
    output.mkdir(parents=True, exist_ok=True)
    (output / "tools.json").write_text(json.dumps(records, indent=2) + "\n")
    (output / "sources.json").write_text(json.dumps(coverage, indent=2) + "\n")
    print(json.dumps({"operations": len(records), "families": coverage["family_counts"],
                      "published": sum(s["published_operations"] for s in sources),
                      "skipped": sum(len(s["warnings"]) for s in sources)}, indent=2))


if __name__ == "__main__":
    main()
