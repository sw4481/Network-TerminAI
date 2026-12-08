"""Bounded native-only read candidates. No persistence or target certification.

Construct only from a future native approved-origin/vault channel, never from
source text, agent arguments, settings, or environment. Python types are not
capabilities and cannot authenticate that caller. Not wired to any dispatcher.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from datetime import timezone
from email.utils import parsedate_to_datetime
import ipaddress
import json
import math
import re
import time
from urllib.parse import urlsplit
from uuid import UUID

import requests

_PLATFORM = "/api/fmc_platform/v1"
_AUTH = _PLATFORM + "/auth/generatetoken"
_REGIONS = frozenset(("us", "eu", "apj", "au", "in", "uae"))
_BYTES = 1_048_576
_ITEMS = 1000
_PAGES = 40
_LIMIT = 25
_REQUESTS = 128
_TOTAL = 120.0


class TargetReadError(ValueError):
    """Fixed diagnostics only; callers must not log raw exception context."""

    def __init__(self, code: str):
        # Only private call sites supply these codes.
        super().__init__("Target read blocked.")
        self.code = code


def _fail(code):
    raise TargetReadError(code) from None


def _cleanup(action):
    """Return failure only; never expose cleanup exceptions or their chains."""
    try:
        action()
    except Exception:
        return True
    return False


def _uuid(value):
    if not isinstance(value, str) or not re.fullmatch(
        r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}", value
    ):
        _fail("invalid_context")
    return str(UUID(value))


def _opaque(value):
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,128}", value):
        _fail("invalid_context")
    return value


def _secret(value, *, basic=False):
    # Requests Basic uses Latin-1; headers deliberately accept ASCII only.
    # Check ordinals, not encode(): UnicodeEncodeError itself retains secrets.
    ceiling = 255 if basic else 126
    if type(value) is not str or not value or len(value) > 8192 or any(
        ord(c) < 32 or ord(c) == 127 or ord(c) > ceiling for c in value
    ):
        _fail("credential_action")
    return value


@dataclass(frozen=True, repr=False)
class TargetOrigin:
    """Native-approved exact origin; cloud region is mandatory and explicit."""
    mode: str
    origin: str = field(repr=False)
    region: str | None = None
    ca_path: str | None = field(default=None, repr=False)

    def __post_init__(self):
        if self.mode not in ("on_prem_fmc", "cdfmc") or not isinstance(self.origin, str):
            _fail("invalid_origin")
        invalid_origin = False
        try:
            p = urlsplit(self.origin)
            port = p.port
            host = p.hostname
        except ValueError:
            invalid_origin = True
        if invalid_origin:
            _fail("invalid_origin")
        if (p.scheme != "https" or not host or p.username is not None or
                p.password is not None or p.path or p.query or p.fragment or
                any(ord(c) <= 32 or ord(c) >= 127 for c in self.origin) or
                "\\" in self.origin or "%" in self.origin):
            _fail("invalid_origin")
        is_ip = True
        try:
            ipaddress.ip_address(host)
        except ValueError:
            is_ip = False
        if not is_ip and (len(host) > 253 or not all(re.fullmatch(
            r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?", x
        ) for x in host.split("."))):
            _fail("invalid_origin")
        authority = ("[" + host + "]") if ":" in host else host
        if port is not None:
            if port < 1:
                _fail("invalid_origin")
            authority += ":" + str(port)
        if self.origin != "https://" + authority:
            _fail("invalid_origin")
        if self.mode == "cdfmc":
            if self.region not in _REGIONS or self.origin != (
                "https://api." + self.region + ".security.cisco.com"
            ):
                _fail("invalid_origin")
        elif self.region is not None:
            _fail("invalid_origin")
        if self.ca_path is not None and (not isinstance(self.ca_path, str) or
                not self.ca_path.startswith("/") or "\x00" in self.ca_path):
            _fail("invalid_tls")


@dataclass(frozen=True, repr=False)
class EphemeralSecrets:
    username: str | None = field(default=None, repr=False)
    password: str | None = field(default=None, repr=False)
    bearer: str | None = field(default=None, repr=False)


@dataclass(frozen=True, repr=False)
class ReadEvidence:
    """Private protected-evidence candidate, never ordinary JSON/event output."""
    _data: object = field(repr=False)


@dataclass(frozen=True)
class PreflightEvidence:
    connected: bool
    inventory_complete: bool
    context_matches_inventory: bool | None
    target_binding_valid: bool = False
    feature_status: str = "unknown"
    blockers: tuple[str, ...] = ("native_binding_evidence_required",)


class TargetReadClient:
    """Single-use bounded operation budget; serial use via a context manager."""

    def __init__(self, origin: TargetOrigin, secrets: EphemeralSecrets,
                 *, domain_id: str, manager_id: str | None = None):
        if type(origin) is not TargetOrigin or type(secrets) is not EphemeralSecrets:
            _fail("invalid_context")
        self._domain = _uuid(domain_id)
        self._manager = _opaque(manager_id) if manager_id is not None else None
        if origin.mode == "cdfmc":
            if self._manager is None or secrets.username is not None or secrets.password is not None:
                _fail("invalid_context")
            _secret(secrets.bearer)
        else:
            if secrets.bearer is not None:
                _fail("invalid_context")
            _secret(secrets.username, basic=True)
            _secret(secrets.password, basic=True)
        self._origin = origin
        self._secrets = secrets
        self._token = None
        # Private deterministic test seam; never accepted as agent configuration.
        self._clock = time.monotonic
        self._wall = time.time
        self._sleep = time.sleep
        self._end = None
        self._calls = 0
        self._closed = False
        self._session = requests.Session()
        self._session.trust_env = False
        self._session.auth = None
        self._session.proxies.clear()
        self._session.headers.clear()
        if _cleanup(self._session.cookies.clear):
            self._close()
            _fail("cleanup")

    def __enter__(self):
        return self

    def __exit__(self, exc_type, *_):
        failed = self._close()
        if failed and exc_type is None:
            _fail("cleanup")

    def _close(self):
        if self._closed:
            return False
        # Release owned secret references even if resource cleanup fails. This
        # does not securely erase strings or locals in a Python traceback.
        self._closed = True
        self._token = None
        self._secrets = None
        cookies_failed = _cleanup(self._session.cookies.clear)
        session_failed = _cleanup(self._session.close)
        return cookies_failed or session_failed

    def close(self):
        if self._close():
            _fail("cleanup")

    def _remaining(self):
        if self._closed:
            _fail("closed")
        if self._end is None:
            self._end = self._clock() + _TOTAL
        remaining = self._end - self._clock()
        if remaining <= 0:
            _fail("deadline")
        return remaining

    def _pause(self, delay):
        if not math.isfinite(delay) or delay >= self._remaining():
            _fail("deadline")
        self._sleep(max(0.0, delay))
        self._remaining()

    def _once(self, path, *, auth=False, params=None):
        responses = []
        result = None
        primary = None
        try:
            if _cleanup(self._session.cookies.clear):
                primary = "cleanup"
            else:
                result = self._once_impl(path, auth=auth, params=params, responses=responses)
        except TargetReadError as error:
            primary = error.code
        finally:
            response_failed = _cleanup(responses[0].close) if responses else False
            cookies_failed = _cleanup(self._session.cookies.clear)
        # Cleanup never replaces an earlier owned error (including HTTP status
        # results classified by the caller). Raise outside every raw handler.
        if primary is not None:
            _fail(primary)
        if response_failed or cookies_failed:
            if result is not None and result[0] not in (200, 204):
                _fail("credential_action" if auth or result[0] == 401 else "http_status")
            _fail("cleanup")
        return result

    def _once_impl(self, path, *, auth, params, responses):
        remaining = self._remaining()
        if self._calls >= _REQUESTS:
            _fail("request_bound")
        self._calls += 1
        headers = {"Accept": "application/json"}
        kwargs = {}
        if auth:
            kwargs["auth"] = (self._secrets.username, self._secrets.password)
            kwargs["data"] = b""
        elif self._origin.mode == "cdfmc":
            headers["Authorization"] = "Bearer " + self._secrets.bearer
        else:
            headers["X-auth-access-token"] = self._token
        prefix = "/firewall/v1/cdfmc" if self._origin.mode == "cdfmc" else ""
        if path == "/v1/inventory/managers":
            prefix = "/firewall"
        try:
            # No session cookies/auth, netrc, proxy or redirect propagation.
            response = self._session.request(
                "POST" if auth else "GET", self._origin.origin + prefix + path,
                headers=headers, params=params, stream=True, allow_redirects=False,
                verify=self._origin.ca_path or True,
                timeout=(min(10.0, remaining / 2), min(10.0, remaining / 2)),
                **kwargs,
            )
            responses.append(response)
            self._remaining()
            status = response.status_code
            if 300 <= status < 400:
                _fail("redirect")
            if status != 200 and not (auth and status == 204):
                return status, None, response.headers.get("Retry-After")
            if auth:
                token = _secret(response.headers.get("X-auth-access-token"))
                return status, token, None
            raw = bytearray()
            for chunk in response.iter_content(chunk_size=8192):
                self._remaining()
                if len(raw) + len(chunk) > _BYTES:
                    _fail("response_bound")
                raw.extend(chunk)
            invalid_json = False
            try:
                def pairs(entries):
                    obj = {}
                    for key, value in entries:
                        if key in obj:
                            raise ValueError()
                        obj[key] = value
                    return obj
                def constant(_):
                    raise ValueError()
                data = json.loads(raw.decode("utf-8"), object_pairs_hook=pairs,
                                  parse_constant=constant)
                def validate(value, depth=0):
                    if depth > 32:
                        raise ValueError()
                    if isinstance(value, str):
                        value.encode("utf-8")
                    elif isinstance(value, float) and not math.isfinite(value):
                        raise ValueError()
                    elif isinstance(value, dict):
                        for key, child in value.items():
                            key.encode("utf-8")
                            validate(child, depth + 1)
                    elif isinstance(value, list):
                        for child in value:
                            validate(child, depth + 1)
                validate(data)
            except (ValueError, RecursionError):
                invalid_json = True
            if invalid_json:
                _fail("invalid_json")
            if type(data) is not dict:
                _fail("unknown_schema")
            self._remaining()
            return status, data, None
        except requests.exceptions.SSLError:
            error_code = "tls"
        except requests.exceptions.Timeout:
            error_code = "timeout"
        except requests.exceptions.RequestException:
            error_code = "transport"
        # Raise only after the raw handler has exited: `from None` suppresses
        # display but does not remove __context__. Traceback locals are NOT
        # securely erased; native must expose owned codes, never tracebacks.
        _fail(error_code)

    def _authenticate(self):
        status, token, _ = self._once(_AUTH, auth=True)
        if status not in (200, 204) or not token:
            _fail("credential_action")
        self._token = token

    def _get(self, path, params=None):
        if self._origin.mode == "on_prem_fmc" and not self._token:
            self._authenticate()
        replayed = False
        retries = 0
        while True:
            status, data, retry_after = self._once(path, params=params)
            if status == 200:
                return data
            if status == 401:
                if self._origin.mode == "cdfmc" or replayed:
                    _fail("credential_action")
                replayed = True
                self._authenticate()
                continue
            # Only read status 429/502/503/504 is retried, at most twice.
            if status not in (429, 502, 503, 504) or retries >= 2:
                _fail("http_status")
            delay = float(2 ** retries)
            if status == 429 and isinstance(retry_after, str):
                if re.fullmatch(r"[0-9]+", retry_after):
                    # Arbitrarily long valid seconds must not become an early retry.
                    digits = retry_after.lstrip("0") or "0"
                    if len(digits) > 6:
                        _fail("deadline")
                    delay = float(digits)
                else:
                    try:
                        date = parsedate_to_datetime(retry_after)
                        if date.tzinfo is not None:
                            delay = max(0.0, date.astimezone(timezone.utc).timestamp() - self._wall())
                    except (ValueError, TypeError, OverflowError):
                        pass
            self._pause(delay)
            retries += 1

    def server_version(self):
        return ReadEvidence(self._get(_PLATFORM + "/info/serverversion"))

    def domains(self):
        # Exact on-prem release schema not established; never certify bindings.
        return ReadEvidence(self._get(_PLATFORM + "/info/domain"))

    def _pages(self, path, *, cloud=False):
        result = []
        seen = set()
        count = None
        offset = 0
        for _ in range(_PAGES):
            params = {"offset": offset, "limit": _LIMIT}
            if cloud:
                params["q"] = "deviceType:CDFMC"
            page = self._get(path, params)
            items, paging = page.get("items"), page.get("paging")
            if type(items) is not list or type(paging) is not dict:
                _fail("unknown_schema")
            c, o, limit = (paging.get(k) for k in ("count", "offset", "limit"))
            if (any(type(x) is not int for x in (c, o, limit)) or
                    not 0 <= c <= _ITEMS or o != offset or limit != _LIMIT or
                    len(items) > _LIMIT or offset + len(items) > c):
                _fail("inconsistent_paging")
            pages = paging.get("pages")
            if pages is not None and (type(pages) is not int or
                    pages != (c + _LIMIT - 1) // _LIMIT):
                _fail("inconsistent_paging")
            if count is not None and count != c:
                _fail("inconsistent_paging")
            count = c
            for item in items:
                if type(item) is not dict:
                    _fail("unknown_schema")
                identity = _opaque(item.get("uid")) if cloud else _uuid(item.get("id"))
                if identity in seen:
                    _fail("duplicate_inventory")
                seen.add(identity)
                if cloud:
                    _uuid(item.get("fmcDomainUid"))
                result.append(item)
            if len(result) == count:
                return ReadEvidence(result)
            if len(items) != _LIMIT:
                _fail("incomplete_inventory")
            offset += _LIMIT
        _fail("page_bound")

    def cloud_managers(self):
        if self._origin.mode != "cdfmc":
            _fail("invalid_context")
        return self._pages("/v1/inventory/managers", cloud=True)

    def _config(self, suffix):
        return self._pages("/api/fmc_config/v1/domain/" + self._domain + suffix)

    def devices(self):
        return self._config("/devices/devicerecords")

    def ha_pairs(self):
        return self._config("/devicehapairs/ftddevicehapairs")

    def realms(self):
        return self._config("/object/realms")

    def realm_user_groups(self):
        return self._config("/object/realmusergroups")

    def device_subinterfaces(self, device_id):
        device_id = _uuid(device_id)
        return self._config("/devices/devicerecords/" + device_id + "/subinterfaces")

    def security_zones(self):
        return self._config("/object/securityzones")

    def device_global_ipv4_static_routes(self, device_id):
        device_id = _uuid(device_id)
        return self._config("/devices/devicerecords/" + device_id + "/routing/ipv4staticroutes")

    def preflight(self, selected_device_ids: tuple[str, ...]):
        if (type(selected_device_ids) is not tuple or not 1 <= len(selected_device_ids) <= 128):
            _fail("invalid_context")
        selected = tuple(_uuid(x) for x in selected_device_ids)
        if len(set(selected)) != len(selected):
            _fail("invalid_context")
        context = None
        if self._origin.mode == "cdfmc":
            managers = self.cloud_managers()._data
            context = any(m["uid"] == self._manager and
                          _uuid(m["fmcDomainUid"]) == self._domain for m in managers)
            if not context:
                return PreflightEvidence(True, True, False, blockers=("context_mismatch",))
        else:
            self.domains()
        self.server_version()
        devices = self.devices()._data
        pairs = self.ha_pairs()._data
        if not set(selected) <= {_uuid(d["id"]) for d in devices}:
            return PreflightEvidence(True, True, context, blockers=("device_mismatch",))
        # HA shape/release contract is unverified. Presence OR absence proves no
        # selected-device relationship or standalone role in this first slice.
        del pairs
        return PreflightEvidence(True, True, context, blockers=(
            "native_binding_evidence_required", "ha_relationship_unknown",
            "tenant_ownership_unknown" if self._origin.mode == "cdfmc" else "domain_schema_unknown",
        ))
