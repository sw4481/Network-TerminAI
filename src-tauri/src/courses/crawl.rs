//! One-level, explicitly reviewed crawling. No recursive discovery or model calls.
use super::{
    artifacts::Artifact,
    fetch::{normalize_path, FetchScope, FetchedSource, SourceFetcher},
    runtime::CourseRuntime,
    sources::CourseSources,
    store::{CrawlPlan, CrawlStatus, TaskAsset, CRAWL_BUDGET},
    worker::{ExtractionRequest, ProbeCancellation, WorkerSupervisor},
};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;
use url::Url;

#[derive(Clone)]
struct Rule {
    allow: bool,
    weight: usize,
    pattern: regex::Regex,
}
#[derive(Default)]
struct Group {
    agents: Vec<String>,
    rules: Vec<Rule>,
    delay: f64,
    started: bool,
}
pub struct RobotsPolicy {
    rules: Vec<Rule>,
    pub delay_secs: u32,
}
impl RobotsPolicy {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 512 * 1024, "robots exceeds 512 KiB");
        let text = std::str::from_utf8(bytes).context("robots must be UTF-8")?;
        let (mut content, mut nonpolicy, mut unknown) = (false, false, false);
        let mut groups = vec![Group::default()];
        let mut rules = 0;
        for (line_number, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            ensure!(
                line_number < 4096 && line.len() <= 8192,
                "robots rule/line limit exceeded"
            );
            let line = line.split('#').next().unwrap().trim();
            if line.is_empty() {
                continue;
            }
            content = true;
            let Some((key, value)) = line.split_once(':') else {
                unknown = true;
                continue;
            };
            let value = value.trim();
            if key.trim().eq_ignore_ascii_case("user-agent") {
                ensure!(
                    !value.is_empty()
                        && value.len() <= 128
                        && value.is_ascii()
                        && !value
                            .bytes()
                            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace()),
                    "invalid robots user agent"
                );
                if groups.last().unwrap().started {
                    groups.push(Group::default());
                }
                groups
                    .last_mut()
                    .unwrap()
                    .agents
                    .push(value.to_ascii_lowercase());
                continue;
            }
            // Sitemap is recognized as inert metadata only; it never expands approved URLs.
            if key.trim().eq_ignore_ascii_case("sitemap") {
                let url = Url::parse(value).context("invalid robots Sitemap record")?;
                ensure!(
                    value.len() <= 2048
                        && matches!(url.scheme(), "http" | "https")
                        && url.host_str().is_some()
                        && url.username().is_empty()
                        && url.password().is_none(),
                    "invalid robots Sitemap record"
                );
                nonpolicy = true;
                continue;
            }
            let group = groups.last_mut().unwrap();
            if group.agents.is_empty() {
                unknown = true;
                continue;
            }
            if key.trim().eq_ignore_ascii_case("allow")
                || key.trim().eq_ignore_ascii_case("disallow")
            {
                group.started = true;
                if value.is_empty() {
                    continue;
                }
                ensure!(value.starts_with('/'), "robots paths must start with slash");
                rules += 1;
                ensure!(rules <= 2048, "too many robots rules");
                let normalized = normalize_path(value)?;
                let end = normalized.ends_with('$');
                let path = if end {
                    &normalized[..normalized.len() - 1]
                } else {
                    &normalized
                };
                let expression = format!(
                    "^{}{}",
                    path.split('*')
                        .map(regex::escape)
                        .collect::<Vec<_>>()
                        .join(".*"),
                    if end { "\\z" } else { "" }
                );
                let pattern = regex::RegexBuilder::new(&expression)
                    .size_limit(1024 * 1024)
                    .build()
                    .context("robots pattern exceeds limit")?;
                group.rules.push(Rule {
                    allow: key.trim().eq_ignore_ascii_case("allow"),
                    weight: path.bytes().filter(|b| *b != b'*').count(),
                    pattern,
                });
            } else if key.trim().eq_ignore_ascii_case("crawl-delay") {
                group.started = true;
                let delay = value.parse::<f64>().context("invalid robots crawl-delay")?;
                ensure!(
                    delay.is_finite() && delay >= 0.0,
                    "invalid robots crawl-delay"
                );
                group.delay = group.delay.max(delay);
            } else {
                unknown = true;
            }
        }
        ensure!(
            !content || groups.iter().any(|g| !g.agents.is_empty()) || (nonpolicy && !unknown),
            "robots body has no recognized policy records"
        );
        let agent = "publicsourcefetcher/1.0";
        let scores = groups
            .iter()
            .map(|g| {
                g.agents
                    .iter()
                    .filter_map(|a| {
                        if a == "*" {
                            Some(0)
                        } else if agent.contains(a) {
                            Some(a.len())
                        } else {
                            None
                        }
                    })
                    .max()
            })
            .collect::<Vec<_>>();
        let best = scores.iter().flatten().copied().max();
        let mut selected = Vec::new();
        let mut delay = 1f64;
        for (group, score) in groups.into_iter().zip(scores) {
            if score.is_some() && score == best {
                selected.extend(group.rules);
                delay = delay.max(group.delay);
            }
        }
        ensure!(
            delay <= 30.0,
            "robots crawl-delay exceeds 30 seconds; a new manual review is required"
        );
        Ok(Self {
            rules: selected,
            delay_secs: delay.ceil() as u32,
        })
    }
    pub fn allows(&self, url: &str) -> Result<bool> {
        let url = Url::parse(url).context("invalid robots URL")?;
        let path = normalize_path(url.path())?;
        let matching = self.rules.iter().filter(|r| r.pattern.is_match(&path));
        Ok(matching
            .max_by_key(|r| (r.weight, r.allow))
            .is_none_or(|r| r.allow))
    }
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
struct Active<'a> {
    runtime: &'a CourseRuntime,
    id: String,
    claim: Option<String>,
}
impl Drop for Active<'_> {
    fn drop(&mut self) {
        if let Some(claim) = &self.claim {
            if self
                .runtime
                .store
                .stop_crawl(&self.id, claim, CrawlStatus::Interrupted, "interrupted")
                .is_err()
            {
                log::warn!("crawl interruption persistence failed: crawl={}", self.id);
            }
        }
    }
}
struct FetchClock<'a>(&'a CourseRuntime);
impl Drop for FetchClock<'_> {
    fn drop(&mut self) {
        *self.0.crawl_last.lock() = Instant::now();
    }
}
pub struct SourceCrawl {
    runtime: Arc<CourseRuntime>,
    sources: CourseSources,
    fetcher: SourceFetcher,
}
impl SourceCrawl {
    pub fn new(runtime: Arc<CourseRuntime>, worker: WorkerSupervisor) -> Self {
        Self {
            sources: CourseSources::new(runtime.clone(), worker),
            runtime,
            fetcher: SourceFetcher::default(),
        }
    }
    #[cfg(test)]
    pub fn with_fetcher_for_test(
        runtime: Arc<CourseRuntime>,
        worker: WorkerSupervisor,
        fetcher: SourceFetcher,
    ) -> Self {
        Self {
            sources: CourseSources::new(runtime.clone(), worker),
            runtime,
            fetcher,
        }
    }
    pub fn get(&self, id: &str) -> Result<CrawlPlan> {
        self.runtime.store.get_crawl(id)
    }
    pub fn approve(&self, id: &str, selected: &[usize]) -> Result<CrawlPlan> {
        self.runtime.store.approve_crawl(id, selected)
    }
    async fn fetch(
        &self,
        url: &str,
        scope: &FetchScope,
        limit: u64,
        delay: u32,
    ) -> Result<FetchedSource> {
        let last = *self.runtime.crawl_last.lock();
        tokio::time::sleep_until(last + Duration::from_secs(u64::from(delay))).await;
        // Space requests from response completion (or cancellation), not from slow DNS start.
        let _clock = FetchClock(&self.runtime);
        Ok(self.fetcher.fetch_scoped(url, scope, limit).await?)
    }
    async fn robots(
        &self,
        root: &str,
        delay: u32,
    ) -> Result<(RobotsPolicy, String, Option<TaskAsset>)> {
        let mut url = Url::parse(root)?;
        url.set_path("/robots.txt");
        url.set_query(None);
        url.set_fragment(None);
        // No policy redirect may authorize a third preview URL before review.
        let scope = FetchScope::origin(root)?.restrict(&[url.to_string()])?;
        let fetched = match self.fetch(url.as_str(), &scope, 512 * 1024, delay).await {
            Ok(file) => file,
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                return Ok((RobotsPolicy::parse(b"")?, hash(b"robots-missing-404"), None))
            }
            Err(_) => bail!("robots fetch failed; crawl is blocked"),
        };
        let mime = fetched
            .content_type
            .as_deref()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap()
            .trim()
            .to_ascii_lowercase();
        ensure!(
            matches!(mime.as_str(), "" | "text/plain"),
            "robots must be a plain-text policy, not an HTML challenge"
        );
        let mut file = fetched.file;
        let mut bytes = Vec::new();
        (&mut file).take(512 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 512 * 1024, "robots exceeds limit");
        // Headerless empty policy is allowed; nonempty policies require an explicit plain-text MIME.
        ensure!(
            mime == "text/plain" || bytes.is_empty(),
            "nonempty robots requires text/plain Content-Type"
        );
        let policy = RobotsPolicy::parse(&bytes)?;
        let runtime = self.runtime.clone();
        let digest = fetched.sha256.clone();
        let count = fetched.bytes;
        tokio::task::spawn_blocking(move || runtime.assets.publish(file, count, &digest))
            .await
            .context("robots publication task failed")??;
        Ok((
            policy,
            fetched.sha256.clone(),
            Some(TaskAsset {
                name: "crawl_robots".into(),
                sha256: fetched.sha256,
                bytes: fetched.bytes,
            }),
        ))
    }
    pub async fn preview(
        &self,
        course: &str,
        root: &str,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<CrawlPlan> {
        self.preview_with_limit(course, root, 50, deadline, cancel)
            .await
    }
    pub async fn preview_with_limit(
        &self,
        course: &str,
        root: &str,
        max_pages: u32,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<CrawlPlan> {
        ensure!((1..=50).contains(&max_pages), "invalid crawl page limit");
        let _slot = self
            .runtime
            .active_job
            .try_lock()
            .map_err(|_| anyhow::anyhow!("a course job is already active"))?;
        ensure!(root.len() <= 2048, "crawl root exceeds URL limit");
        let revision = self.runtime.store.get(course)?.revision;
        let scope = FetchScope::origin(root)?;
        scope.check(root)?;
        let root = Url::parse(root)?;
        let path = root.path();
        let prefix = if path.ends_with('/') {
            path.to_owned()
        } else if std::path::Path::new(path).extension().is_some() {
            path.rsplit_once('/')
                .map(|(p, _)| format!("{p}/"))
                .unwrap_or_else(|| "/".into())
        } else {
            path.to_owned()
        };
        let scope = FetchScope::pages(root.as_str(), &prefix)?;
        let end = Instant::now()
            .checked_add(deadline)
            .context("invalid crawl deadline")?;
        let work = async {
            let (policy, robots_hash, robots_asset) = self.robots(root.as_str(), 1).await?;
            ensure!(
                policy.allows(root.as_str())?,
                "robots disallows the explicit root"
            );
            // Preview follows no root redirect to a different URL: only the explicit root is authorized.
            let exact = scope.clone().restrict(&[root.to_string()])?;
            let fetched = self
                .fetch(root.as_str(), &exact, 8 * 1024 * 1024, policy.delay_secs)
                .await?;
            let mime = fetched
                .content_type
                .as_deref()
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap()
                .trim()
                .to_ascii_lowercase();
            ensure!(
                matches!(mime.as_str(), "text/html" | "application/xhtml+xml") && fetched.bytes > 0,
                "crawl root must be nonempty HTML"
            );
            let input = fetched.file.try_clone()?;
            let fetched_at = now();
            let asset = TaskAsset {
                name: "crawl_root".into(),
                sha256: fetched.sha256.clone(),
                bytes: fetched.bytes,
            };
            ensure!(
                !cancel.is_cancelled() && Instant::now() < end,
                "crawl preview cancelled or deadline exceeded"
            );
            let runtime = self.runtime.clone();
            tokio::task::spawn_blocking(move || {
                runtime
                    .assets
                    .publish(fetched.file, fetched.bytes, &fetched.sha256)
            })
            .await
            .context("root publication task failed")??;
            let (report, hrefs) = self
                .discover(course, input, &asset, end, cancel.clone())
                .await?;
            let base = match report.base_href.as_ref() {
                Some(value) => root.join(value).ok(),
                None => Some(root.clone()),
            };
            let mut candidates = vec![root.to_string()];
            let mut truncated = report.truncated;
            for href in hrefs {
                let candidate = if let Some(base) = &base {
                    scope.resolve(base, &href)
                } else {
                    Url::parse(&href)
                        .map_err(|_| std::io::Error::other("invalid absolute link"))
                        .and_then(|url| scope.check(url.as_str()).map(|_| url.to_string()))
                };
                if let Ok(url) = candidate {
                    if policy.allows(&url)? && !candidates.contains(&url) {
                        if candidates.len() == max_pages as usize {
                            truncated = true;
                        } else {
                            candidates.push(url);
                        }
                    }
                }
            }
            ensure!(
                !cancel.is_cancelled() && Instant::now() < end,
                "crawl preview cancelled or deadline exceeded"
            );
            self.runtime.store.create_crawl(CrawlPlan {
                id: uuid::Uuid::new_v4().to_string(),
                course_id: course.into(),
                expected_revision: revision,
                root: root.to_string(),
                scope_path: prefix,
                root_asset: asset.clone(),
                root_fetched_at: fetched_at,
                robots_asset: robots_asset.clone(),
                robots_hash,
                delay_secs: policy.delay_secs,
                max_pages,
                page_bytes: 8 * 1024 * 1024,
                body_budget: CRAWL_BUDGET,
                candidates,
                discovery_truncated: truncated,
                approved: None,
                status: CrawlStatus::Preview,
                bytes_reserved: asset.bytes + robots_asset.map(|a| a.bytes).unwrap_or(0),
                robots_reserved: 0,
                claim: None,
            })
        };
        tokio::select! {biased;_=cancel.cancelled()=>bail!("crawl preview cancelled"),result=tokio::time::timeout_at(end,work)=>result.context("crawl preview deadline exceeded")?}
    }
    async fn discover(
        &self,
        course: &str,
        mut source: File,
        asset: &TaskAsset,
        end: Instant,
        cancel: ProbeCancellation,
    ) -> Result<(super::worker::DiscoveryReport, Vec<String>)> {
        let staged = tokio::task::spawn_blocking(move || -> Result<_> {
            let dir = tempfile::tempdir()?;
            let mut input = tempfile::NamedTempFile::new_in(dir.path())?;
            let output = tempfile::NamedTempFile::new_in(dir.path())?;
            source.seek(SeekFrom::Start(0))?;
            std::io::copy(&mut source, &mut input)?;
            input.flush()?;
            Ok((dir, input, output))
        })
        .await
        .context("discovery staging task failed")??;
        let report = self
            .sources
            .worker()
            .discover_links(
                course,
                "crawl_discovery",
                1,
                ExtractionRequest {
                    input_path: staged.1.path().to_owned(),
                    output_path: staged.2.path().to_owned(),
                    kind: "html".into(),
                    sha256: asset.sha256.clone(),
                },
                end.saturating_duration_since(Instant::now()),
                cancel,
            )
            .await
            .map_err(|e| anyhow::anyhow!("{}", e.message))?;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Link {
            href: String,
        }
        let file = staged.2.as_file().try_clone()?;
        let expected = report.links;
        let hrefs = tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
            ensure!(
                file.metadata()?.len() <= 2 * 1024 * 1024,
                "discovery output exceeds limit"
            );
            let mut reader = BufReader::new(file);
            let mut rows = Vec::new();
            let mut count = 0;
            loop {
                let mut line = Vec::new();
                (&mut reader)
                    .take(16 * 1024 + 1)
                    .read_until(b'\n', &mut line)?;
                if line.is_empty() {
                    break;
                }
                count += line.len();
                ensure!(
                    line.len() <= 16 * 1024
                        && count <= 2 * 1024 * 1024
                        && line.last() == Some(&b'\n')
                        && rows.len() < 512,
                    "invalid discovery frame bounds"
                );
                let row: Link = serde_json::from_slice(&line)
                    .map_err(|_| anyhow::anyhow!("invalid discovery row"))?;
                ensure!(row.href.len() <= 2048, "discovery link exceeds limit");
                rows.push(row.href);
            }
            ensure!(rows.len() == expected as usize, "discovery count mismatch");
            Ok(rows)
        })
        .await
        .context("discovery validation task failed")??;
        Ok((report, hrefs))
    }
    pub async fn run(
        &self,
        id: &str,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<CrawlPlan> {
        let _slot = self
            .runtime
            .active_job
            .try_lock()
            .map_err(|_| anyhow::anyhow!("a course job is already active"))?;
        let existing = self.get(id)?;
        if existing.status == CrawlStatus::Completed {
            return Ok(existing);
        }
        let plan = self.runtime.store.claim_crawl(id)?;
        let claim = plan.claim.clone().unwrap();
        let mut active = Active {
            runtime: &self.runtime,
            id: id.into(),
            claim: Some(claim.clone()),
        };
        let end = Instant::now()
            .checked_add(deadline)
            .context("invalid crawl deadline")?;
        let pages = self.runtime.store.crawl_pages(id)?;
        if !pages.is_empty() && pages.iter().all(|page| page.status == "completed") {
            self.runtime
                .store
                .stop_crawl(id, &claim, CrawlStatus::Completed, "")?;
            active.claim = None;
            return self.get(id);
        }
        let work = async {
            let runtime = self.runtime.clone();
            let root_asset = plan.root_asset.clone();
            tokio::task::spawn_blocking(move || {
                runtime.assets.verify(&Artifact {
                    sha256: root_asset.sha256,
                    bytes: root_asset.bytes,
                })
            })
            .await
            .context("root snapshot validation task failed")??;
            self.runtime.store.reserve_crawl_robots(id, &claim)?;
            let (policy, fingerprint, robots_asset) =
                self.robots(&plan.root, plan.delay_secs).await?;
            self.runtime.store.settle_crawl_robots(
                id,
                &claim,
                robots_asset.map(|a| a.bytes).unwrap_or(0),
            )?;
            if fingerprint != plan.robots_hash {
                self.runtime.store.stop_crawl(
                    id,
                    &claim,
                    CrawlStatus::NeedsReview,
                    "robots_changed",
                )?;
                active.claim = None;
                bail!("robots policy changed; create a new preview and approval");
            }
            let scope = FetchScope::pages(&plan.root, &plan.scope_path)?
                .restrict(plan.approved.as_ref().unwrap())?;
            for page in self.runtime.store.crawl_pages(id)? {
                if page.status == "completed" {
                    continue;
                }
                ensure!(
                    policy.allows(&page.url)?,
                    "robots disallows an approved page"
                );
                let allowance = self
                    .runtime
                    .store
                    .start_crawl_page(id, &claim, page.ordinal)?;
                let (fetched, fetched_at) = if page.url == plan.root {
                    let runtime = self.runtime.clone();
                    let asset = plan.root_asset.clone();
                    let file = tokio::task::spawn_blocking(move || {
                        runtime.assets.open(&Artifact {
                            sha256: asset.sha256,
                            bytes: asset.bytes,
                        })
                    })
                    .await
                    .context("root cache read task failed")??;
                    (
                        FetchedSource {
                            file,
                            sha256: plan.root_asset.sha256.clone(),
                            bytes: plan.root_asset.bytes,
                            content_type: Some("text/html".into()),
                            display_url: plan.root.clone(),
                            origin_hash: hash(plan.root.as_bytes()),
                            query_omitted: false,
                        },
                        plan.root_fetched_at.clone(),
                    )
                } else {
                    (
                        self.fetch(
                            &page.url,
                            &scope.clone().restrict(std::slice::from_ref(&page.url))?,
                            allowance,
                            policy.delay_secs,
                        )
                        .await?,
                        now(),
                    )
                };
                let (draft, sections) = self
                    .sources
                    .prepare_crawl_page(&plan.course_id, fetched, fetched_at, end, cancel.clone())
                    .await?;
                ensure!(
                    !cancel.is_cancelled() && Instant::now() < end,
                    "crawl cancelled or deadline exceeded"
                );
                self.runtime.store.complete_crawl_page(
                    id,
                    &claim,
                    page.ordinal,
                    draft,
                    sections,
                )?;
            }
            self.runtime
                .store
                .stop_crawl(id, &claim, CrawlStatus::Completed, "")?;
            active.claim = None;
            self.get(id)
        };
        tokio::select! {biased;_=cancel.cancelled()=>bail!("crawl cancelled"),result=tokio::time::timeout_at(end,work)=>result.context("crawl deadline exceeded")?}
    }
}
