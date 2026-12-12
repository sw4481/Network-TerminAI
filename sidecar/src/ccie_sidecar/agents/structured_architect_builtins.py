"""Mixed-mode Architect reads, without a Python namespace or general API door.

Standalone agents retain their existing clients and behavior. Only this assembly
injects the fixed-origin, DNS-pinned transport and immutable inventory allowlist.
"""
from __future__ import annotations

import base64
import importlib
import ipaddress
import json
import re
import socket
import time
from http.cookiejar import DefaultCookiePolicy
from types import MappingProxyType
from urllib.parse import parse_qsl, urlsplit

import requests
from langchain_core.tools import StructuredTool
from pydantic import BaseModel, ConfigDict, Field
from requests.adapters import HTTPAdapter


# These are deliberately NOT the full editable/discoverable vendor catalogs.
READ_PATHS = MappingProxyType({
    "aci": ("/api/node/class/fabricNode.json", "/api/class/fvTenant.json"),
    "cml": ("/labs",),
    "ise": ("/ers/config/networkdevice", "/ers/config/endpoint", "/admin/API/mnt/Session/ActiveList"),
    "fmc": ("/api/fmc_platform/v1/info/serverversion", "/api/fmc_config/v1/domain/{domainUUID}/devices/devicerecords"),
    "catalyst_center": ("/dna/intent/api/v1/network-device", "/dna/intent/api/v1/site", "/dna/intent/api/v1/network-health"),
    "splunk": ("/services/server/info", "/services/data/indexes"),
    "stealthwatch": ("/sw-reporting/v1/tenants",),
    "thousandeyes": ("/v7/account-groups", "/v7/agents", "/v7/tests"),
    "meraki": ("/organizations", "/organizations/{id}/networks", "/organizations/{id}/devices", "/networks/{id}/devices"),
    "mist": ("/api/v1/self", "/api/v1/orgs/{id}/inventory", "/api/v1/orgs/{id}/sites"),
    "grafana": ("/api/health", "/api/search"),
    "prometheus": ("/api/v1/status/buildinfo", "/api/v1/targets"),
    "netbox": ("/api/dcim/devices/", "/api/dcim/sites/", "/api/ipam/prefixes/"),
    "secure_endpoint": ("/v1/computers", "/v1/groups", "/v3/computers"),
    "cisco_xdr": ("/api/v1/workflows",),
    "cisco_sse": ("/deployments/v2/networktunnelgroups",),
    "cisco_workflows": ("/v1/workflows", "/v1/instances", "/v1/targets"),
    "zabbix": ("apiinfo.version", "host.get", "hostgroup.get"),
    "sketchfab": ("/search",),
    "devnet": ("/search/",),
})
_CLIENTS = MappingProxyType({
    "aci": "AciClient", "cml": "CmlClient", "ise": "IseClient", "fmc": "FmcClient",
    "catalyst_center": "CatalystCenterClient", "splunk": "SplunkClient",
    "stealthwatch": "StealthwatchClient", "thousandeyes": "ThousandEyesClient",
    "meraki": "MerakiClient", "mist": "MistClient", "grafana": "GrafanaClient",
    "prometheus": "PrometheusClient", "netbox": "NetboxClient",
    "secure_endpoint": "SecureEndpointClient", "cisco_xdr": "CiscoXdrClient",
    "cisco_sse": "CiscoSseClient", "cisco_workflows": "CiscoWorkflowsClient",
    "zabbix": "ZabbixClient", "sketchfab": "SketchfabClient", "devnet": "DevnetClient",
})
_MAX_BYTES = 1024 * 1024


def _host(value: str) -> str:
    value = value.rstrip(".").lower()
    try:
        address = ipaddress.ip_address(value)
        return str(address.ipv4_mapped or address) if isinstance(address, ipaddress.IPv6Address) else str(address)
    except ValueError:
        return value.encode("idna").decode("ascii")


def _origin(url: str) -> tuple[str, str, int]:
    parsed = urlsplit(url)
    if (parsed.scheme not in ("http", "https") or not parsed.hostname
            or parsed.username is not None or parsed.password is not None
            or "\\" in url or any(ord(c) <= 32 or ord(c) == 127 for c in url)):
        raise ValueError("Invalid builtin origin.")
    return parsed.scheme, _host(parsed.hostname), parsed.port or (443 if parsed.scheme == "https" else 80)


def _resolve(host: str) -> list[str]:
    return list({_host(item[4][0]) for item in socket.getaddrinfo(host, None, type=socket.SOCK_STREAM)})


def _require_active(cancel_check):
    if cancel_check is None:
        return
    try:
        active = cancel_check()
    except Exception:
        raise ValueError("Builtin run cancelled or its control authority is unavailable.") from None
    if active is not True:
        raise ValueError("Builtin run cancelled or its control authority is unavailable.")


class _Policy:
    def __init__(self, allowed, blocked, resolver):
        self.allowed = frozenset(_origin(url) for url in allowed)
        self.blocked = tuple(_origin(url) for url in blocked)
        self.resolver = resolver

    def pin(self, url):
        origin = _origin(url)
        if origin not in self.allowed:
            raise ValueError("Builtin destination is not approved.")
        _, host, port = origin
        addresses = {_host(ip) for ip in self.resolver(host)}
        if not addresses:
            raise ValueError("Builtin destination did not resolve.")
        for address in addresses:
            ip = ipaddress.ip_address(address)
            if ip.is_link_local or ip.is_unspecified or ip.is_multicast or (ip.is_reserved and not ip.is_loopback) or str(ip) in {"100.100.100.200", "fd00:ec2::254"}:
                raise ValueError("Builtin metadata or unsafe destination is forbidden.")
        for _, blocked_host, blocked_port in self.blocked:
            if blocked_port != port:
                continue
            if blocked_host == host:
                raise ValueError("Builtin destination overlaps a native custom integration.")
            # Fail closed if exclusion DNS is unavailable; never resolve-then-send
            # the original hostname through a second, potentially different DNS lookup.
            blocked_addresses = {_host(ip) for ip in self.resolver(blocked_host)}
            if not blocked_addresses:
                raise ValueError("Cannot verify native custom destination exclusion.")
            if addresses & blocked_addresses:
                raise ValueError("Builtin destination overlaps a native custom integration.")
        return origin, sorted(addresses)[0]


class _PinnedAdapter(HTTPAdapter):
    def __init__(self, policy, cancel_check=None):
        self._policy = policy
        self._cancel_check = cancel_check
        super().__init__(max_retries=0)
        self._no_retry = self.max_retries

    def init_poolmanager(self, connections, maxsize, block=False, **pool_kwargs):
        super().init_poolmanager(connections, maxsize, block=block, **pool_kwargs)
        # Reuse the application's TLS opt-out compatibility without allowing a
        # legacy client to replace this adapter's fixed-origin/pinned pools.
        from ccie_sidecar.tls import _UnverifiedHttpsPool
        self.poolmanager.pool_classes_by_scheme = {
            **self.poolmanager.pool_classes_by_scheme, "https": _UnverifiedHttpsPool,
        }

    def get_connection(self, url, proxies=None):
        # Requests before its TLS pool-key API must fail closed, not silently
        # bypass DNS pinning through the legacy connection lookup.
        raise ValueError("Unpinned legacy builtin transport is unavailable.")

    def build_connection_pool_key_attributes(self, request, verify, cert=None):
        # Legacy clients may set adapter retries; urllib3-internal retries skip
        # fresh cancellation admissions. Only explicit client sends may retry.
        self.max_retries = self._no_retry
        _require_active(self._cancel_check)
        (scheme, host, port), address = self._policy.pin(request.url)
        host_params, pool_kwargs = super().build_connection_pool_key_attributes(request, verify, cert)
        host_params.update(scheme=scheme, host=address, port=port)
        if scheme == "https":
            pool_kwargs.update(server_hostname=host, assert_hostname=host if verify else False)
        # DNS/control may change while resolving exclusions. Check immediately
        # before Requests admits the validated numeric address to its pool.
        _require_active(self._cancel_check)
        return host_params, pool_kwargs


class _NoCookies(DefaultCookiePolicy):
    def set_ok(self, cookie, request):
        return False


class BuiltinSession(requests.Session):
    """Constructor-owned dependency; models never receive this object.

    Only ACI/Stealthwatch get a private cookie jar for their vetted auth origin.
    No ambient proxies, netrc, browser cookies, redirects or replaceable adapters.
    """
    def __init__(self, allowed_origins, blocked_origins, *, resolver=_resolve, auth_cookies=False, request_rules=None, cancel_check=None):
        super().__init__()
        self.trust_env = False
        self._policy = _Policy(allowed_origins, blocked_origins, resolver)
        self._auth_cookies = auth_cookies
        self._request_rules = request_rules
        self._cancel_check = cancel_check
        if not auth_cookies:
            self.cookies.set_policy(_NoCookies())
        self.mount("http://", _PinnedAdapter(self._policy, cancel_check))
        self.mount("https://", _PinnedAdapter(self._policy, cancel_check))
        self._transport_locked = True

    def mount(self, prefix, adapter):
        # Legacy clients may request a TLS-compatibility adapter. Their verify=
        # setting is still honored, but cannot replace the pinned egress policy.
        if getattr(self, "_transport_locked", False):
            return
        super().mount(prefix, adapter)

    def send(self, request, **kwargs):
        _require_active(self._cancel_check)
        if kwargs.get("proxies") or self.proxies:
            raise ValueError("Builtin proxies are forbidden.")
        if request.method not in ("GET", "POST"):
            raise ValueError("Mixed builtin transport permits only reads and internal authentication.")
        (scheme, host, port), _ = self._policy.pin(request.url)
        _require_active(self._cancel_check)
        if self._request_rules is not None:
            path = urlsplit(request.url).path
            if any(c in path for c in "%\\") or not any(
                request.method == method and re.fullmatch(pattern, path)
                for method, pattern in self._request_rules
            ):
                raise ValueError("Builtin request is outside its inventory/authentication allowlist.")
            for name, value in parse_qsl(urlsplit(request.url).query, keep_blank_values=True, max_num_fields=20):
                if name in {"limit", "offset", "page", "page-size", "perPage", "size", "count", "aid"}:
                    valid = value.isascii() and value.isdigit() and len(value) <= 12
                elif name in {"startingAfter", "endingBefore"}:
                    valid = bool(re.fullmatch(r"[A-Za-z0-9_.:-]{1,200}", value))
                else:
                    valid = (name, value) in {("output_mode", "json"), ("type", "models"), ("downloadable", "true"), ("q", "network")}
                if not valid:
                    raise ValueError("Builtin server-provided query is outside the read allowlist.")
        authority = f"[{host}]" if ":" in host else host
        default_port = 443 if scheme == "https" else 80
        request.headers["Host"] = authority if port == default_port else f"{authority}:{port}"
        request.headers.pop("Proxy-Authorization", None)
        if not self._auth_cookies:
            request.headers.pop("Cookie", None)
        kwargs.update(allow_redirects=False, proxies={}, stream=True, timeout=(5, 15))
        started = time.monotonic()
        response = super().send(request, **kwargs)
        try:
            if 300 <= response.status_code < 400:
                self.cookies.clear()
                raise ValueError("Builtin redirect rejected.")
            content = bytearray()
            for chunk in response.iter_content(chunk_size=1):
                if len(content) + len(chunk) > _MAX_BYTES or time.monotonic() - started > 45:
                    raise ValueError("Builtin response exceeded its byte or progress limit.")
                content.extend(chunk)
            response._content = bytes(content)
            response._content_consumed = True
            return response
        finally:
            response.close()


class _ReadInput(BaseModel):
    model_config = ConfigDict(extra="forbid", strict=True)
    method: str = "GET"
    path: str = Field(max_length=1024)
    body: None = None
    query_params: dict | None = None


def _read_parameters(vendor, path, query_params):
    params = query_params or {}
    if len(params) > 10:
        raise ValueError("Too many builtin read parameters.")
    # No free-form search languages, URL/header/authentication selectors or
    # server-side proxy/query/script endpoints. Pagination only unless explicitly
    # bounded below. The transport also checks Meraki's server-provided links.
    pagination = {"limit", "offset", "page", "page-size", "perPage", "startingAfter", "endingBefore", "size"}
    result = {}
    for name, value in params.items():
        if name not in pagination or isinstance(value, bool):
            raise ValueError("Builtin read parameter is not approved.")
        if name in {"startingAfter", "endingBefore"}:
            if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9_.:-]{1,200}", value):
                raise ValueError("Invalid builtin pagination cursor.")
        elif not isinstance(value, int) or not 0 <= value <= (10000 if name in {"offset", "page"} else 1000):
            raise ValueError("Invalid builtin pagination limit.")
        result[name] = value
    if vendor == "sketchfab":
        result.update(type="models", downloadable="true", count=20)
    return result or None


def _safe_result(client, value):
    text = json.dumps(value, ensure_ascii=False, default=str)
    config = getattr(client, "_config", {}) or {}
    secrets = []
    for name, secret in config.items():
        if any(part in name.lower() for part in ("password", "secret", "token", "api_key", "client_id")) and isinstance(secret, str) and secret:
            secrets.append(secret)
    for name in ("_token", "_bearer"):
        secret = getattr(client, name, None)
        if isinstance(secret, str) and secret:
            secrets.append(secret)
    session = getattr(client, "_session", None)
    if session is not None:
        secrets.extend(cookie.value for cookie in session.cookies)
        if isinstance(session.auth, tuple):
            secrets.append(base64.b64encode(":".join(session.auth).encode()).decode())
    for secret in sorted(set(secrets), key=len, reverse=True):
        text = text.replace(json.dumps(secret, ensure_ascii=False)[1:-1], "[REDACTED]").replace(secret, "[REDACTED]")
    if len(text.encode()) > 65536:
        return json.dumps({"error": "Builtin result exceeds the mixed-mode output limit; use bounded pagination."})
    return text


def _meraki_page(client, path, params):
    params = dict(params or {})
    params["perPage"] = max(3, min(params.get("perPage", 10), 100))
    result = client.call("GET", path, query_params=params, paginate=False, include_pagination=True)
    link = result.pop("next_link", None)
    if result.get("error") or not isinstance(result.get("data"), list):
        return result
    pagination = {"has_more": bool(link), "next": None}
    result["pagination"] = pagination
    if not link:
        return result
    try:
        expected, actual = urlsplit(client._url(path)), urlsplit(link)
        if (_origin(link) != _origin(client._url(path)) or actual.path != expected.path
                or actual.fragment or len(link) > 2048):
            raise ValueError("Unsafe continuation.")
        pairs = parse_qsl(actual.query, keep_blank_values=True, max_num_fields=10)
        if len({name for name, _ in pairs}) != len(pairs):
            raise ValueError("Duplicate continuation parameter.")
        continuation = {}
        for name, value in pairs:
            if name in {"startingAfter", "endingBefore"}:
                continuation[name] = value
            elif name == "perPage" and value.isascii() and value.isdigit() and len(value) <= 4:
                continuation[name] = int(value)
            else:
                raise ValueError("Unsafe continuation parameter.")
        if not ({"startingAfter", "endingBefore"} & continuation.keys()):
            raise ValueError("Missing continuation cursor.")
        continuation.setdefault("perPage", params["perPage"])
        continuation = _read_parameters("meraki", path, continuation)
        pagination["next"] = {"method": "GET", "path": path, "query_params": continuation}
    except (TypeError, ValueError, UnicodeError):
        pagination["error"] = "Server continuation was not safe; no next request was made."
    return result


def _path_pattern(path, *, configured_domain=False):
    identifier = r"[A-Za-z0-9_-]{1,128}"
    domain = rf"(?:{identifier}|\{{domainUUID\}})" if configured_domain else identifier
    return re.escape(path).replace(r"\{id\}", identifier).replace(r"\{domainUUID\}", domain)


def _build_read_tool(vendor, client, *, cancel_check=None):
    paths = READ_PATHS[vendor]

    def read_builtin(method="GET", path="", body=None, query_params=None):
        _require_active(cancel_check)
        if method != "GET" or body is not None or any(c in path for c in "%\\?#"):
            raise ValueError("Mixed builtin tools permit only approved inventory GETs without bodies.")
        matches = any(re.fullmatch(_path_pattern(template, configured_domain=True), path) for template in paths)
        if not matches:
            raise ValueError("Builtin path is not in the mixed inventory allowlist.")
        params = _read_parameters(vendor, path, query_params)
        try:
            if vendor == "zabbix":
                params = {"limit": min((params or {}).get("limit", 100), 100)}
                if path == "host.get":
                    params["output"] = ["hostid", "host", "name", "status"]
                elif path == "hostgroup.get":
                    params["output"] = ["groupid", "name"]
                else:
                    params = {}
                result = client.call(path, params)
            elif vendor == "meraki":
                result = _meraki_page(client, path, params)
            else:
                result = client.call("GET", path, query_params=params)
            return _safe_result(client, result)
        except Exception:
            # Transport/config exceptions must not reveal hosts or credential
            # material. Ordinary client envelopes still report their status.
            return json.dumps({"error": "Builtin read failed or was blocked by mixed-mode transport policy."})

    return StructuredTool.from_function(
        func=read_builtin, name=f"{vendor}_api_call", args_schema=_ReadInput,
        description=(f"Constrained {vendor} inventory reads only. method must be GET; body must be null. "
                     f"Approved paths: {', '.join(paths)}. Replace {{id}} with a known identifier; "
                     "pagination parameters only. No other endpoints, queries, proxies, scripts or writes. "
                     + ("For Zabbix, path is a listed JSON-RPC read method; HTTP authentication/RPC is internal." if vendor == "zabbix" else "")
                     + (" FMC {domainUUID} accepts a known domain identifier or can remain literal for configured-domain auto-fill." if vendor == "fmc" else "")
                     + (" Meraki returns ONE page only (perPage default 10, maximum 100), never an automatic aggregate. "
                        "Inspect pagination.has_more and pagination.next; pass its safe method/path/query_params to request another page explicitly." if vendor == "meraki" else "")),
    )


def _client_origins(vendor, client, module):
    if vendor in {"aci", "cml", "fmc", "splunk"}:
        return [client._base_url()]
    if vendor == "catalyst_center":
        return [client._root_url()]
    if vendor == "ise":
        return [client._url("/", surface) for surface in ("ers", "openapi", "mnt")]
    if vendor == "stealthwatch":
        return [f"https://{client._host}"]
    if vendor in {"grafana", "prometheus", "netbox"}:
        return [client._base]
    if vendor in {"meraki", "thousandeyes", "sketchfab", "devnet"}:
        return [module._BASE_URL if vendor == "meraki" else module._API_BASE]
    if vendor == "mist":
        return [f"https://{module._host(client._region)}"]
    if vendor == "secure_endpoint":
        return [f"https://{module._region_host(client._region)}", f"https://{module._region_token_host(client._region)}"]
    if vendor == "cisco_xdr":
        return [f"https://{module._host_for_path(path, client._region)}" for path in ("/iroh/", "/ctia/", "/v2/", "/api/v1/")]
    if vendor == "cisco_sse":
        return list(module._HOSTS.values())
    if vendor == "cisco_workflows":
        return [module._ROOT]
    if vendor == "zabbix":
        return [client._config["url"]]
    raise ValueError("No approved builtin transport mapping.")


def _request_rules(vendor, client, module, origins):
    prefix = ""
    if vendor in {"meraki", "cml", "grafana", "prometheus", "netbox", "sketchfab"}:
        prefix = urlsplit(origins[0]).path.rstrip("/")
    if vendor == "cisco_workflows":
        org = str(client._config.get("org_id") or "")
        if not re.fullmatch(r"[A-Za-z0-9_-]+", org):
            raise ValueError("Invalid configured organization.")
        prefix = urlsplit(module._ROOT).path.rstrip("/") + "/" + org
    if vendor == "zabbix":
        return (("POST", _path_pattern(urlsplit(module._normalise_url(client._config["url"])).path)),)
    rules = [("GET", _path_pattern(prefix + path)) for path in READ_PATHS[vendor]]
    auth_paths = {
        "aci": "/api/aaaLogin.json", "cml": "/api/v0/authenticate",
        "fmc": "/api/fmc_platform/v1/auth/generatetoken",
        "catalyst_center": "/dna/system/api/v1/auth/token",
        "stealthwatch": "/token/v2/authenticate", "secure_endpoint": "/iroh/oauth2/token",
        "cisco_xdr": "/iroh/oauth2/token", "cisco_sse": "/auth/v2/token",
    }
    if vendor in auth_paths:
        rules.append(("POST", _path_pattern(auth_paths[vendor])))
    return tuple(rules)


def build_structured_builtin_tools(blocked_origins: list[str], *, cancel_check=None) -> tuple[list[StructuredTool], list[str]]:
    """Internal origins are NEVER placed in descriptions, diagnostics or prompts."""
    # Validate even with no configured vendors; malformed exclusions cannot make
    # the factory silently drop a native integration's network authority.
    tuple(_origin(url) for url in blocked_origins)
    tools, diagnostics = [], [
        "Mixed-mode builtin integrations expose ONLY immutable inventory/health read paths, not their full standalone APIs. "
        "No builtin writes, SPL/PromQL/free-form queries, proxy/script/job endpoints or Python execution are available.",
        "pyATS, gNMI, Proxmox/agent computers, Blender, generic MCP/browser/shell and global sandbox utilities "
        "are unavailable in mixed mode: their protocols/execution surfaces have no approved structured boundary.",
    ]
    for vendor, class_name in _CLIENTS.items():
        try:
            module = importlib.import_module(f"ccie_sidecar.{vendor}")
            if vendor == "devnet":
                config = {}
            else:
                source = "meraki" if vendor == "cisco_workflows" else vendor
                loader = importlib.import_module(f"ccie_sidecar.{source}_config")
                config = getattr(loader, f"get_{source}_config")()
                if not config and vendor != "sketchfab":
                    continue
            # Reuse client normalization with a deny-all transport, including
            # clients such as SSE which eagerly configure their private session.
            client_type = getattr(module, class_name)
            probe = client_type(config, session_factory=lambda: BuiltinSession([], blocked_origins))
            origins = tuple(_client_origins(vendor, probe, module))
            tuple(_origin(url) for url in origins)
            rules = _request_rules(vendor, probe, module, origins)
            def factory(origins=origins, vendor=vendor, rules=rules):
                return BuiltinSession(origins, blocked_origins, auth_cookies=vendor in {"aci", "stealthwatch"}, request_rules=rules, cancel_check=cancel_check)
            client = client_type(config, session_factory=factory)
            tools.append(_build_read_tool(vendor, client, cancel_check=cancel_check))
        except Exception:
            diagnostics.append(f"{vendor} is unavailable in mixed mode because its configured transport could not be safely initialized.")
    return tools, diagnostics
