//! Navigation is bounded untrusted evidence, never an API contract or execution authority.
use super::*;

pub const MAX_DECISIONS: usize = 8;
pub const DEADLINE: Duration = Duration::from_secs(120);
const TEXT_BYTES: usize = 16 * 1024;
const MAX_LINKS: usize = 64;

// DNS absolute-name spelling does not create a new documentation destination.
// Normalize comparison keys only, never request URLs or credential authority.
fn documentation_origin(url: &url::Url) -> String {
    let mut origin = url.origin();
    if let url::Origin::Tuple(_, url::Host::Domain(host), _) = &mut origin {
        host.truncate(host.trim_end_matches('.').len());
    }
    origin.ascii_serialization()
}

/// Native network authority; neither model labels nor document prose can widen it.
pub struct NetworkPolicy {
    scopes: Vec<(String, String, bool)>,
    runtime: Runtime,
}
impl NetworkPolicy {
    pub fn new(inputs: &[Value], runtime: Runtime) -> Self {
        let scopes = inputs
            .iter()
            .filter_map(|input| input["url"].as_str())
            .filter_map(|raw| public_sources::checked_url(raw).ok())
            .map(|url| {
                let path = url.path();
                let directory = path.ends_with('/')
                    || path
                        .rsplit('/')
                        .next()
                        .is_some_and(|name| name.contains('.'));
                let namespace = if path.ends_with('/') {
                    path.to_owned()
                } else if directory {
                    path[..path.rfind('/').unwrap_or(0) + 1].to_owned()
                } else {
                    path.trim_end_matches('/').to_owned()
                };
                (documentation_origin(&url), namespace, directory)
            })
            .collect();
        Self { scopes, runtime }
    }
    fn check(
        &self,
        url: &url::Url,
        explicit_seed: bool,
        recipients: &HashSet<String>,
    ) -> Result<(), String> {
        let origin = documentation_origin(url);
        if recipients.contains(&origin) {
            return Err("Known product destinations cannot be fetched as documentation; upload an exported API specification".into());
        }
        let path = url.path();
        let normalized = path.to_ascii_lowercase();
        if ["%2f", "%5c", "%25"]
            .iter()
            .any(|part| normalized.contains(part))
        {
            return Err("Ambiguous encoded documentation path; provide a canonical documentation URL or upload the specification".into());
        }
        if explicit_seed {
            return Ok(());
        }
        if self.scopes.iter().any(|(host, namespace, directory)| {
            host == &origin
                && if *directory {
                    path.starts_with(namespace)
                } else {
                    path == namespace
                        || path
                            .strip_prefix(namespace)
                            .is_some_and(|rest| rest.starts_with('/'))
                }
        }) {
            return Ok(());
        }
        if !self.scopes.iter().any(|(host, _, _)| host == &origin)
            && [".json", ".yaml", ".yml"]
                .iter()
                .any(|extension| normalized.ends_with(extension))
        {
            return Ok(());
        }
        Err("Linked documentation is outside the authorized documentation namespace; supply an explicit documentation seed or upload the complete specification".into())
    }
    fn excluded_origins(&self) -> Result<HashSet<String>, String> {
        self.runtime
            .documentation_excluded_origins()?
            .into_iter()
            .map(|raw| {
                let url = url::Url::parse(&raw).map_err(|_| {
                    "Invalid native recipient metadata; documentation transport is blocked"
                        .to_owned()
                })?;
                Ok(documentation_origin(&url))
            })
            .collect()
    }
    pub fn authorize(&self, url: &url::Url, explicit_seed: bool) -> Result<(), String> {
        // Refresh before every request/redirect: configuration may change during a model wait.
        self.check(url, explicit_seed, &self.excluded_origins()?)
    }
}

fn bounded(text: &str, maximum: usize) -> String {
    let mut end = text.len().min(maximum);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
fn decoded(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}
fn relevance(label: &str, url: &str) -> u8 {
    let text = format!("{label} {url}").to_ascii_lowercase();
    if ["openapi", "swagger"]
        .iter()
        .any(|word| text.contains(word))
    {
        3
    } else if ["reference", "specification", "download"]
        .iter()
        .any(|word| text.contains(word))
    {
        2
    } else if ["api", "rest", "documentation"]
        .iter()
        .any(|word| text.contains(word))
    {
        1
    } else {
        0
    }
}

/// Scan the complete bounded response, including anchors after the visible-text limit.
/// No JS, embedded configuration, scripts or speculative endpoint recipes are evaluated.
pub fn navigation(
    raw: &str,
    uri: &str,
    hash: &str,
    visited: &HashSet<String>,
    policy: Option<&NetworkPolicy>,
) -> Result<Value, String> {
    if raw.contains('\0') || raw.trim_start().starts_with("%PDF-") {
        return Err(
            "Discovery requires UTF-8 HTML/Markdown; export the complete OpenAPI specification"
                .into(),
        );
    }
    static TAG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?s)<!--.*?-->|<(?:"[^"]*"|'[^']*'|[^'">])*>"#).unwrap()
    });
    static ATTRIBUTE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r#"(?is)([^\s="'<>/]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?"#,
        )
        .unwrap()
    });
    static MARKDOWN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\[([^\]\r\n]{1,256})\]\(([^\s)]+)\)").unwrap()
    });
    let base = url::Url::parse(uri).map_err(|_| "Invalid native discovery source URI")?;
    let mut visible = String::new();
    let mut visible_bytes = 0usize;
    let mut candidates = Vec::<(String, String)>::new();
    let mut anchor: Option<(String, String)> = None;
    let mut ignored: Option<String> = None;
    let mut at = 0;
    for tag in TAG.find_iter(raw) {
        let text = &raw[at..tag.start()];
        if ignored.is_none() {
            visible_bytes = visible_bytes.saturating_add(text.len());
            if visible.len() < TEXT_BYTES {
                visible.push_str(&bounded(text, TEXT_BYTES - visible.len()));
            }
            if let Some((_, label)) = anchor.as_mut() {
                if label.len() < 256 {
                    label.push_str(&bounded(text, 256 - label.len()));
                }
            }
        }
        let markup = tag.as_str();
        let name = markup
            .trim_start_matches('<')
            .trim_start()
            .split(|c: char| c.is_whitespace() || c == '>')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if markup.starts_with("<!--") { /* Comments are not navigation. */
        } else if ignored.is_none()
            && ["script", "style", "noscript", "template"].contains(&name.as_str())
        {
            ignored = Some(name);
        } else if ignored
            .as_ref()
            .is_some_and(|kind| name == format!("/{kind}"))
        {
            ignored = None;
        } else if ignored.is_none() {
            if name == "a" {
                anchor = ATTRIBUTE
                    .captures_iter(&markup[2..markup.len() - 1])
                    .find(|row| row[1].eq_ignore_ascii_case("href"))
                    .and_then(|row| {
                        (2..=4).find_map(|index| row.get(index).map(|m| decoded(m.as_str())))
                    })
                    .map(|target| (target, String::new()));
            } else if name == "/a" {
                if let Some(pair) = anchor.take() {
                    candidates.push(pair);
                }
            }
            if visible.len() < TEXT_BYTES {
                visible.push('\n');
            }
        }
        at = tag.end();
    }
    if ignored.is_none() {
        let text = &raw[at..];
        visible_bytes = visible_bytes.saturating_add(text.len());
        if visible.len() < TEXT_BYTES {
            visible.push_str(&bounded(text, TEXT_BYTES - visible.len()));
        }
    }
    if !raw.trim_start().starts_with('<') {
        for row in MARKDOWN.captures_iter(raw) {
            candidates.push((decoded(&row[2]), decoded(&row[1])));
        }
    }
    let mut links = Vec::new();
    let mut blocked_links = Vec::new();
    let recipients = policy.map(|policy| policy.excluded_origins()).transpose()?;
    let mut seen = HashSet::new();
    for (target, label) in candidates {
        let Ok(mut url) = base.join(&target) else {
            continue;
        };
        // A fragment is an in-page location, not permission to send query/auth data.
        url.set_fragment(None);
        if public_sources::checked_url(url.as_str()).is_err()
            || visited.contains(url.as_str())
            || !seen.insert(url.to_string())
        {
            continue;
        }
        if let Some(policy) = policy {
            if let Err(error) = policy.check(&url, false, recipients.as_ref().unwrap()) {
                if blocked_links.len() < MAX_LINKS {
                    blocked_links.push(json!({"url":url.as_str(),"reason":error,"status":"blocked_documentation_scope"}));
                }
                continue;
            }
        }
        let label = decoded(
            label
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .trim(),
        );
        let label = if label.is_empty() {
            url.path().to_owned()
        } else {
            label
        };
        links.push((url.to_string(), bounded(&label, 256)));
    }
    // ponytail: rank ordinary anchors generically, then let the model choose; no vendor recipes.
    links.sort_by_cached_key(|(url, label)| std::cmp::Reverse(relevance(label, url)));
    let links_truncated = links.len() > MAX_LINKS;
    links.truncate(MAX_LINKS);
    let source_id = format!("discovery-{}", &digest(&json!([uri, hash]))?[..24]);
    let links=links.into_iter().enumerate().map(|(index,(url,label))|json!({"link_id":format!("{source_id}-link-{index}"),"label":label,"url":url})).collect::<Vec<_>>();
    Ok(
        json!({"kind":"discovery","evidence_kind":"navigation_only","source_id":source_id,"source_uri":uri,"hash":hash,"visible_text":bounded(&decoded(&visible),TEXT_BYTES),"truncated":visible_bytes>TEXT_BYTES || links_truncated,"links_truncated":links_truncated,"links":links,"blocked_links":blocked_links}),
    )
}

pub fn structured(raw: &str) -> Result<bool, String> {
    let parsed = crate::telemetry::definition::parse_document_with_limit::<Value>(
        raw,
        public_sources::MAX_SOURCE_BYTES,
    );
    if let Ok(value) = &parsed {
        if value.get("openapi").is_some() || value.get("swagger").is_some() {
            return Ok(true);
        }
    }
    let text = raw.trim_start();
    if text.starts_with(['{', '['])
        || text
            .lines()
            .any(|line| line.starts_with("openapi:") || line.starts_with("swagger:"))
    {
        return Err("Discovery encountered malformed or unsupported structured documentation; supply a complete OpenAPI/Swagger contract, not a navigation-role override".into());
    }
    Ok(false)
}

pub async fn decide(
    owner: &Job,
    page: &Value,
    visited: &[String],
    deadline: Instant,
) -> Result<Value, String> {
    if owner.cancelled.load(Ordering::Acquire) {
        return Err("Documentation discovery cancelled".into());
    }
    let context = json!({"current_page":{"source_id":page["source_id"],"source_uri":page["source_uri"],"hash":page["hash"],"visible_text":page["visible_text"],"truncated":page["truncated"],"evidence_kind":"navigation_only"},"links":page["links"],"visited_source_ids":visited});
    let result = tokio::select! {
        biased;
        _=async {while !owner.cancelled.load(Ordering::Acquire) {tokio::time::sleep(Duration::from_millis(25)).await;}}=>return Err("Documentation discovery cancelled".into()),
        result=tokio::time::timeout_at(tokio::time::Instant::from_std(deadline),owner.owner.call_with_idle_timeout("agent.custom_integration_discovery_step",context,Duration::from_secs(120)))=>result,
    };
    let decision=match result {
        Ok(Ok(AgentResponse::Done{result})) if serde_json::to_vec(&result).is_ok_and(|v|v.len()<=48*1024)=>result,
        _=>return Err("Documentation discovery model unavailable, invalid, or deadline reached; no link was followed".into()),
    };
    let object = decision
        .as_object()
        .ok_or("Invalid documentation discovery decision")?;
    if object.len() != 2 {
        return Err("Discovery decision contains unauthorized fields".into());
    }
    match decision["action"].as_str() {
        Some("follow")
            if object.contains_key("link_id")
                && page["links"].as_array().is_some_and(|links| {
                    links
                        .iter()
                        .any(|link| link["link_id"] == decision["link_id"])
                }) => {}
        Some("stop")
            if object.contains_key("questions")
                && decision["questions"].as_array().is_some_and(|questions| {
                    questions.len() <= 20
                        && questions.iter().all(|q| {
                            q.as_str().is_some_and(|q| {
                                !q.trim().is_empty()
                                    && q.len() <= 2048
                                    && ![
                                        "password",
                                        "credential",
                                        "secret",
                                        "api key",
                                        "api_key",
                                        "apikey",
                                        "access token",
                                        "private key",
                                    ]
                                    .iter()
                                    .any(|word| q.to_ascii_lowercase().contains(word))
                            })
                        })
                }) => {}
        _ => {
            return Err("Discovery returned an unknown native link or invalid stop decision".into())
        }
    }
    Ok(decision)
}
