//! Explicit public URL snapshots only; never crawl or execute fetched content.
use std::fs::File;
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use url::{Host, Url};

pub struct FetchedSource {
    pub file: File,
    pub sha256: String,
    pub bytes: u64,
    pub content_type: Option<String>,
    pub display_url: String,
    pub origin_hash: String,
    pub query_omitted: bool,
}

/// Crawl authorization, checked before every hop; not server-filesystem authorization.
#[derive(Clone, Debug)]
pub struct FetchScope {
    origin: url::Origin,
    path: Option<String>,
    urls: Option<std::collections::BTreeSet<String>>,
}
impl FetchScope {
    pub fn origin(root: &str) -> io::Result<Self> {
        let url = scoped_url(root)?;
        Ok(Self {
            origin: url.origin(),
            path: None,
            urls: None,
        })
    }
    pub fn pages(root: &str, prefix: &str) -> io::Result<Self> {
        let mut scope = Self::origin(root)?;
        if !prefix.starts_with('/') || prefix.contains(['?', '#']) {
            return Err(invalid("Invalid crawl path scope"));
        }
        reject_scope_escapes(prefix)?;
        scope.path = Some(normalize_path(prefix)?.trim_end_matches('/').to_owned());
        scope.check(root)?;
        Ok(scope)
    }
    pub fn restrict(mut self, urls: &[String]) -> io::Result<Self> {
        if urls.is_empty() || urls.len() > 50 {
            return Err(invalid("Invalid approved crawl URL count"));
        }
        for url in urls {
            self.check(url)?;
        }
        self.urls = Some(urls.iter().cloned().collect());
        Ok(self)
    }
    pub fn resolve(&self, base: &Url, reference: &str) -> io::Result<String> {
        reject_scope_escapes(reference)?;
        let mut url = base
            .join(reference)
            .map_err(|_| invalid("Invalid crawl link"))?;
        // Fragments identify locations within the same document, not new requests.
        url.set_fragment(None);
        self.check(url.as_str())?;
        Ok(url.to_string())
    }
    pub fn check(&self, input: &str) -> io::Result<()> {
        let url = scoped_url(input)?;
        let path = normalize_path(url.path())?;
        if url.origin() != self.origin
            || self
                .path
                .as_ref()
                .is_some_and(|p| !p.is_empty() && path != *p && !path.starts_with(&format!("{p}/")))
            || self
                .urls
                .as_ref()
                .is_some_and(|set| !set.contains(url.as_str()))
        {
            return Err(invalid("URL is outside the approved crawl scope"));
        }
        Ok(())
    }
}
fn reject_scope_escapes(value: &str) -> io::Result<()> {
    let lower = value.to_ascii_lowercase();
    if value.contains('\\')
        || ["%2f", "%5c", "%2e", "%25", "%00"]
            .iter()
            .any(|s| lower.contains(s))
    {
        return Err(invalid("Encoded crawl path escapes are forbidden"));
    }
    Ok(())
}
fn scoped_url(input: &str) -> io::Result<Url> {
    reject_scope_escapes(input)?;
    let url = validate_url(input)?;
    // Inspect original too: validate_url intentionally removes single-source fragments.
    let original = Url::parse(input).map_err(|_| invalid("Invalid crawl URL"))?;
    if original.query().is_some() || original.fragment().is_some() {
        return Err(invalid("Crawl URLs cannot contain queries or fragments"));
    }
    Ok(url)
}
/// RFC9309-style UTF-8 matching form: decode unreserved octets, uppercase other escapes.
pub(crate) fn normalize_path(value: &str) -> io::Result<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::new();
    let mut output = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let escaped = bytes[i] == b'%';
        let b = if escaped {
            if i + 2 >= bytes.len() {
                return Err(invalid("Invalid percent encoding"));
            }
            let h = std::str::from_utf8(&bytes[i + 1..i + 3])
                .map_err(|_| invalid("Invalid percent encoding"))?;
            i += 2;
            u8::from_str_radix(h, 16).map_err(|_| invalid("Invalid percent encoding"))?
        } else {
            bytes[i]
        };
        decoded.push(b);
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) || (!escaped && b.is_ascii()) {
            output.push(b as char);
        } else {
            output.push_str(&format!("%{b:02X}"));
        }
        i += 1;
    }
    std::str::from_utf8(&decoded).map_err(|_| invalid("Crawl paths must be UTF-8"))?;
    Ok(output)
}
#[derive(Default)]
pub struct SourceFetcher {
    #[cfg(test)]
    pub(crate) test: Option<TestNetwork>,
}

// Test peers replace the connection target only AFTER the real policy checks.
// This type and field do not exist in production builds.
#[cfg(test)]
pub(crate) struct TestNetwork {
    pub answers: Vec<Vec<IpAddr>>,
    pub peer: SocketAddr,
    pub max_bytes: u64,
    pub budget: Duration,
    pub dns_delay: Duration,
}

impl SourceFetcher {
    /// The caller authorizes exactly this URL. Redirects do not authorize crawling.
    /// All errors are deliberately URL/header/body-free, including Debug chains.
    pub async fn fetch(&self, input: &str) -> io::Result<FetchedSource> {
        self.bounded(input, 256 * 1024 * 1024, None).await
    }
    pub async fn fetch_scoped(
        &self,
        input: &str,
        scope: &FetchScope,
        max_bytes: u64,
    ) -> io::Result<FetchedSource> {
        if max_bytes == 0 || max_bytes > 8 * 1024 * 1024 {
            return Err(invalid("Invalid lowered crawl byte limit"));
        }
        scope.check(input)?;
        self.bounded(input, max_bytes, Some(scope)).await
    }
    async fn bounded(
        &self,
        input: &str,
        max_bytes: u64,
        scope: Option<&FetchScope>,
    ) -> io::Result<FetchedSource> {
        if !crate::logging::http_privacy_installed() {
            return Err(invalid(
                "Source fetch requires the HTTP logging privacy guard",
            ));
        }
        let (limit, budget) = (max_bytes, Duration::from_secs(60));
        #[cfg(test)]
        let (limit, budget) = self
            .test
            .as_ref()
            .map(|t| (t.max_bytes.min(limit), t.budget))
            .unwrap_or((limit, budget));
        tokio::time::timeout(budget, self.transfer(input, limit, scope))
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "Source fetch deadline exceeded")
            })?
    }

    async fn transfer(
        &self,
        input: &str,
        limit: u64,
        scope: Option<&FetchScope>,
    ) -> io::Result<FetchedSource> {
        use reqwest::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, LOCATION};
        use sha2::{Digest, Sha256};
        use std::io::{Seek, SeekFrom, Write};
        let mut url = validate_url(input)?;
        for hop in 0..=5 {
            if let Some(scope) = scope {
                scope.check(url.as_str())?;
            }
            let port = url
                .port_or_known_default()
                .ok_or_else(|| invalid("Invalid source port"))?;
            let addresses = self.resolve(&url, hop, port).await?;
            validate_addresses(&addresses)?;
            #[cfg(test)]
            let addresses = self
                .test
                .as_ref()
                .map(|t| vec![t.peer])
                .unwrap_or(addresses);
            // New client per hop: no prior pool, DNS result, proxy or redirect policy
            // can select a destination different from this hop's validated answers.
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .referer(false)
                .no_gzip()
                .no_brotli()
                .no_deflate()
                .connect_timeout(Duration::from_secs(10))
                .user_agent("PublicSourceFetcher/1.0")
                .resolve_to_addrs(url.host_str().unwrap(), &addresses)
                .build()
                .map_err(|_| invalid("Source HTTP client initialization failed"))?;
            let mut response = client
                .get(url.as_str())
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .await
                .map_err(|_| invalid("Source HTTP request failed"))?;
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                if hop == 5 {
                    return Err(invalid("Source redirect limit exceeded"));
                }
                let location = bounded_header(response.headers(), LOCATION, 8192)?
                    .ok_or_else(|| invalid("Source redirect location missing"))?;
                if scope.is_some() {
                    reject_scope_escapes(&location)?;
                }
                let next = url
                    .join(&location)
                    .map_err(|_| invalid("Invalid source redirect"))?;
                // Join can erase empty userinfo; inspect raw authority first.
                if has_userinfo(&location)
                    || location.bytes().any(|b| b.is_ascii_control() || b == b'\\')
                {
                    return Err(invalid(
                        "Source redirect userinfo or invalid characters forbidden",
                    ));
                }
                url = validate_url(next.as_str())?;
                continue;
            }
            if !response.status().is_success() {
                return Err(io::Error::new(
                    if response.status().as_u16() == 404 {
                        io::ErrorKind::NotFound
                    } else {
                        io::ErrorKind::Other
                    },
                    format!("Source HTTP status {}", response.status().as_u16()),
                ));
            }
            for encoding in response.headers().get_all(CONTENT_ENCODING) {
                if !encoding
                    .to_str()
                    .map(|s| s.trim().eq_ignore_ascii_case("identity"))
                    .unwrap_or(false)
                {
                    return Err(invalid("Encoded source bodies are unsupported"));
                }
            }
            if response
                .content_length()
                .map(|n| n > limit)
                .unwrap_or(false)
            {
                return Err(invalid("Source body exceeds byte limit"));
            }
            let content_type = bounded_header(response.headers(), CONTENT_TYPE, 256)?;
            if let Some(value) = &content_type {
                let mime = value.split(';').next().unwrap().trim();
                if !mime
                    .split_once('/')
                    .map(|(a, b)| mime_token(a) && mime_token(b))
                    .unwrap_or(false)
                {
                    return Err(invalid("Invalid source content type"));
                }
            }
            let mut file = tokio::task::spawn_blocking(tempfile::tempfile)
                .await
                .map_err(|_| invalid("Source temporary file task failed"))?
                .map_err(|_| invalid("Source temporary file creation failed"))?;
            let mut hash = Sha256::new();
            let mut bytes = 0u64;
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| invalid("Source body read failed"))?
            {
                bytes = bytes
                    .checked_add(chunk.len() as u64)
                    .filter(|n| *n <= limit)
                    .ok_or_else(|| invalid("Source body exceeds byte limit"))?;
                hash.update(&chunk);
                // Anonymous file ownership follows the blocking write, so deadline
                // cancellation cannot leave a named partial download behind.
                file = tokio::task::spawn_blocking(move || file.write_all(&chunk).map(|_| file))
                    .await
                    .map_err(|_| invalid("Source file write task failed"))?
                    .map_err(|_| invalid("Source file write failed"))?;
            }
            file = tokio::task::spawn_blocking(move || file.seek(SeekFrom::Start(0)).map(|_| file))
                .await
                .map_err(|_| invalid("Source file rewind task failed"))?
                .map_err(|_| invalid("Source file rewind failed"))?;
            let origin_hash = format!("{:x}", Sha256::digest(url.as_str().as_bytes()));
            let query_omitted = url.query().is_some();
            url.set_query(None);
            return Ok(FetchedSource {
                file,
                sha256: format!("{:x}", hash.finalize()),
                bytes,
                content_type,
                display_url: url.to_string(),
                origin_hash,
                query_omitted,
            });
        }
        unreachable!("Redirect loop is bounded")
    }

    async fn resolve(&self, url: &Url, _hop: usize, port: u16) -> io::Result<Vec<SocketAddr>> {
        #[cfg(test)]
        if let Some(test) = &self.test {
            tokio::time::sleep(test.dns_delay).await;
            return Ok(test
                .answers
                .get(_hop)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|ip| SocketAddr::new(ip, port))
                .collect());
        }
        match url.host().unwrap() {
            Host::Ipv4(ip) => Ok(vec![SocketAddr::new(IpAddr::V4(ip), port)]),
            Host::Ipv6(ip) => Ok(vec![SocketAddr::new(IpAddr::V6(ip), port)]),
            Host::Domain(host) => tokio::net::lookup_host((host, port))
                .await
                .map(|answers| answers.collect())
                .map_err(|_| invalid("Source DNS resolution failed")),
        }
    }
}

fn bounded_header(
    headers: &reqwest::header::HeaderMap,
    name: reqwest::header::HeaderName,
    max: usize,
) -> io::Result<Option<String>> {
    let mut values = headers.get_all(name).iter();
    let value = values
        .next()
        .map(|v| v.to_str().map_err(|_| invalid("Invalid source header")))
        .transpose()?;
    if values.next().is_some() || value.map(|s| s.len() > max).unwrap_or(false) {
        return Err(invalid("Duplicate or oversized source header"));
    }
    Ok(value.map(str::to_owned))
}

fn mime_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Conservative public-unicast policy, including transition/embedded IPv4 traps.
fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let n = u32::from(ip);
            ![
                (0, 8),
                (0x0a000000, 8),
                (0x64400000, 10),
                (0x7f000000, 8),
                (0xa9fe0000, 16),
                (0xac100000, 12),
                (0xc0000000, 24),
                (0xc0000200, 24),
                (0xc01fc400, 24), // AS112
                (0xc034c100, 24), // AMT
                (0xc0586300, 24),
                (0xc0af3000, 24), // AS112
                (0xc0a80000, 16),
                (0xc6120000, 15),
                (0xc6336400, 24),
                (0xcb007100, 24),
                (0xe0000000, 3),
            ]
            .iter()
            .any(|&(base, bits)| n >> (32 - bits) == base >> (32 - bits))
        }
        IpAddr::V6(ip) => {
            let n = u128::from(ip);
            // Only current global unicast space; deny IANA special-use, Teredo,
            // 6to4 and documentation. Mapped/NAT64/ULA/link-local fall outside it.
            n >> 125 == 1
                && n >> 105 != u128::from(Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0)) >> 105
                && n >> 96 != u128::from(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0)) >> 96
                && n >> 112 != 0x2002
                && n >> 80 != u128::from(Ipv6Addr::new(0x2620, 0x4f, 0x8000, 0, 0, 0, 0, 0)) >> 80
                && n >> 108 != u128::from(Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0)) >> 108
        }
    }
}

fn has_userinfo(input: &str) -> bool {
    input
        .split_once("://")
        .map(|(_, rest)| rest)
        .or_else(|| input.strip_prefix("//"))
        .map(|rest| {
            rest.trim_start_matches('/')
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("")
                .contains('@')
        })
        .unwrap_or(false)
}

/// Parses/canonicalizes without disclosing the input in errors. No DNS here.
pub fn validate_url(input: &str) -> io::Result<Url> {
    if input.len() > 8192
        || !input.contains("://")
        || has_userinfo(input)
        || input.bytes().any(|b| b.is_ascii_control() || b == b'\\')
    {
        return Err(invalid("Invalid source URL"));
    }
    let mut url = Url::parse(input).map_err(|_| invalid("Invalid source URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port() == Some(0)
    {
        return Err(invalid("Source URL requires HTTP(S) without userinfo"));
    }
    match url.host().ok_or_else(|| invalid("Source host missing"))? {
        Host::Ipv4(ip) if public_ip(IpAddr::V4(ip)) => {}
        Host::Ipv6(ip) if public_ip(IpAddr::V6(ip)) => {}
        Host::Domain(domain) => {
            let host = domain.strip_suffix('.').unwrap_or(domain).to_owned();
            let reserved = concat!(
                "localhost local localdomain internal intranet lan home arpa invalid test ",
                "example onion alt corp private localnet example.com example.net example.org"
            );
            if host.len() > 253
                || !host.contains('.')
                || host.split('.').any(|label| {
                    label.is_empty()
                        || label.len() > 63
                        || label.starts_with('-')
                        || label.ends_with('-')
                        || !label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
                || reserved
                    .split_ascii_whitespace()
                    .any(|suffix| host == suffix || host.ends_with(&format!(".{suffix}")))
                || host
                    .rsplit('.')
                    .next()
                    .unwrap()
                    .bytes()
                    .all(|b| b.is_ascii_digit())
            {
                return Err(invalid("Source host is not public"));
            }
            url.set_host(Some(&host))
                .map_err(|_| invalid("Invalid source host"))?;
        }
        _ => return Err(invalid("Source address is not public")),
    }
    url.set_fragment(None);
    Ok(url)
}

/// Fail closed on *any* nonpublic DNS answer, not just the selected address.
pub fn validate_addresses(addresses: &[SocketAddr]) -> io::Result<()> {
    if addresses.is_empty() || addresses.iter().any(|a| !public_ip(a.ip())) {
        return Err(invalid("Source DNS must contain only public addresses"));
    }
    Ok(())
}
