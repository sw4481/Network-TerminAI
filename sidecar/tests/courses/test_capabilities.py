"""Local capability discovery never imports model SDKs, reads provider config or networks."""
import importlib.metadata
import socket
from ccie_sidecar.courses.worker import respond


def test_capabilities_report_missing_pins_without_network_or_provider_configuration(monkeypatch):
    versions = {"pypdf": "6.12.2", "docling": "2.150.1", "onnxruntime": "1.28.0", "torch": "2.15.0", "torchvision": "0.29.2"}
    def version(name):
        if name not in versions:
            raise importlib.metadata.PackageNotFoundError(name)
        return versions[name]
    monkeypatch.setattr(importlib.metadata, "version", version)
    def forbidden(*args, **kwargs):
        raise AssertionError("capabilities may not contact a network")
    monkeypatch.setattr(socket, "socket", forbidden)
    request = b'{"protocol":1,"job_id":"capabilities","task_id":"local","attempt":1,"operation":"capabilities"}'
    reply = respond(request)
    assert reply["type"] == "completed"
    assert reply["result"] == {"basic_documents": True, "advanced_documents": True}
    versions["torch"] = "2.15.0+cpu"
    assert respond(request)["result"]["advanced_documents"] is True
    del versions["docling"]
    assert respond(request)["result"] == {"basic_documents": True, "advanced_documents": False}
    versions["pypdf"] = "old"
    assert respond(request)["result"]["basic_documents"] is False
