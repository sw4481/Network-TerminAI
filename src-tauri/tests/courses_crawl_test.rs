#![cfg(unix)]
// Compile actual modules with cfg(test) so only the trusted post-policy transport seam exists.
extern crate self as ccie_terminal_lib;
#[path = "../src/courses/artifacts.rs"]
pub mod artifacts;
#[path = "../src/courses/crawl.rs"]
pub mod crawl;
#[path = "../src/courses/engine.rs"]
pub mod engine;
#[path = "../src/courses/export.rs"]
pub mod export;
#[path = "../src/courses/fetch.rs"]
pub mod fetch;
#[path = "../src/courses/jobs.rs"]
pub mod jobs;
#[path = "../src/logging.rs"]
pub mod logging;
#[path = "../src/courses/media.rs"]
pub mod media;
#[path = "../src/courses/runtime.rs"]
pub mod runtime;
#[path = "../src/courses/service.rs"]
pub mod service;
#[path = "../src/courses/sources.rs"]
pub mod sources;
#[path = "../src/courses/store.rs"]
pub mod store;
#[path = "../src/courses/worker.rs"]
pub mod worker;
pub mod courses {
    pub use crate::{
        artifacts, crawl, engine, export, fetch, jobs, media, runtime, service, sources, store,
        worker,
    };
}
pub mod commands {
    pub fn sidecar_spawn_target() -> (String, Vec<String>) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        (
            root.join("sidecar/.venv/bin/python")
                .to_string_lossy()
                .into_owned(),
            vec![],
        )
    }
    pub fn bundled_python_path() -> Option<std::path::PathBuf> {
        None
    }
}
use anyhow::Result;
use crawl::{RobotsPolicy, SourceCrawl};
use fetch::{FetchScope, SourceFetcher, TestNetwork};
use parking_lot::Mutex;
use runtime::CourseRuntime;
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};
use store::{CoverageMode, CrawlStatus, Intake};
use worker::{ProbeCancellation, WorkerSupervisor};
const BUDGET: Duration = Duration::from_secs(30);
pub mod db {
    pub fn open_and_migrate(path: &std::path::Path) -> anyhow::Result<rusqlite::Connection> {
        let conn = rusqlite::Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys=ON")?;
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='courses')",
            [],
            |r| r.get(0),
        )?;
        if !exists {
            for sql in [
                include_str!("../migrations/V0102__courses.sql"),
                include_str!("../migrations/V0103__course_execution.sql"),
                include_str!("../migrations/V0104__course_sources.sql"),
                include_str!("../migrations/V0105__course_crawls.sql"),
                include_str!("../migrations/V0106__course_analysis_progress.sql"),
                include_str!("../migrations/V0107__course_workspace_jobs.sql"),
            ] {
                conn.execute_batch(sql)?;
            }
        }
        Ok(conn)
    }
}
fn logging() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let path = std::env::var_os("COURSE_CRAWL_TEST_LOG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("courses-crawl-logs-{}", std::process::id()))
            });
        logging::init_logging(logging::LogConfig::default().with_log_dir(path)).unwrap();
    });
}
fn open(path: &Path) -> Arc<CourseRuntime> {
    Arc::new(
        CourseRuntime::open(
            Arc::new(Mutex::new(db::open_and_migrate(path).unwrap())),
            path,
        )
        .unwrap(),
    )
}
fn course(r: &CourseRuntime) -> String {
    r.store
        .create(
            "Crawl",
            Intake {
                baseline: String::new(),
                goals: "Routing".into(),
                study_minutes: 30,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap()
        .id
}
fn worker() -> WorkerSupervisor {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned();
    let python = std::env::var_os("COURSE_TEST_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("sidecar/.venv/bin/python"));
    WorkerSupervisor::trusted_script(python,format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')",serde_json::to_string(&root.join("sidecar/src")).unwrap())).unwrap()
}
#[derive(Clone)]
struct Response {
    status: u16,
    body: Vec<u8>,
    location: Option<String>,
    delay: Duration,
    mime: Option<&'static str>,
    omit_type: bool,
}
impl Response {
    fn html(body: &str) -> Self {
        Self {
            status: 200,
            body: body.as_bytes().to_vec(),
            location: None,
            delay: Duration::ZERO,
            mime: None,
            omit_type: false,
        }
    }
}
struct Site {
    peer: SocketAddr,
    routes: Arc<Mutex<HashMap<String, Response>>>,
    requests: Arc<Mutex<Vec<(String, Instant)>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Site {
    fn new() -> Self {
        logging();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let peer = listener.local_addr().unwrap();
        let routes = Arc::new(Mutex::new(HashMap::<String, Response>::new()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, q, s) = (routes.clone(), requests.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        let mut bytes = Vec::new();
                        let mut buffer = [0u8; 1024];
                        while bytes.len() < 16384 && !bytes.windows(4).any(|b| b == b"\r\n\r\n") {
                            match stream.read(&mut buffer) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => bytes.extend_from_slice(&buffer[..n]),
                            }
                        }
                        if s.load(Ordering::SeqCst) {
                            break;
                        }
                        if bytes.is_empty() || !bytes.windows(4).any(|b| b == b"\r\n\r\n") {
                            continue;
                        }
                        let target = String::from_utf8_lossy(&bytes)
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("")
                            .to_owned();
                        q.lock().push((target.clone(), Instant::now()));
                        let response = r.lock().get(&target).cloned().unwrap_or(Response {
                            status: 404,
                            body: Vec::new(),
                            location: None,
                            delay: Duration::ZERO,
                            mime: None,
                            omit_type: false,
                        });
                        std::thread::sleep(response.delay);
                        let mime = response.mime.unwrap_or(if target == "/robots.txt" {
                            "text/plain"
                        } else {
                            "text/html"
                        });
                        let location = response
                            .location
                            .as_ref()
                            .map(|l| format!("Location: {l}\r\n"))
                            .unwrap_or_default();
                        let content_type = if response.omit_type {
                            String::new()
                        } else {
                            format!("Content-Type: {mime}\r\n")
                        };
                        let head=format!("HTTP/1.1 {} Test\r\n{content_type}Content-Length: {}\r\n{location}Connection: close\r\n\r\n",response.status,response.body.len());
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(&response.body);
                        let _ = stream.shutdown(std::net::Shutdown::Write);
                        while let Ok(n) = stream.read(&mut buffer) {
                            if n == 0 {
                                break;
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2))
                    }
                    Err(_) => break,
                }
            }
        });
        let site = Self {
            peer,
            routes,
            requests,
            stop,
            thread: Some(thread),
        };
        site.set(
            "/robots.txt",
            "User-agent: *\nDisallow: /docs/private\nCrawl-delay: 1\n",
        );
        site.set("/docs/","<head><base href='/'></head><h1>Root</h1><a href='docs/one'>One</a><a href='/docs/two'>Two</a><a href='/docs/private'>Denied</a><a href='/outside'>Outside</a><a href='/docs/one?token=private'>Query</a><a href='https://outside-fixture.com/docs/x'>External</a><img src='/docs/image'>");
        site.set(
            "/docs/one",
            "<h1>One</h1><a href='/docs/never'>Never recursively fetched</a>",
        );
        site.set("/docs/two", "<h1>Two</h1>");
        site
    }
    fn set(&self, path: &str, body: &str) {
        self.routes.lock().insert(path.into(), Response::html(body));
    }
    fn fetcher(&self) -> SourceFetcher {
        SourceFetcher {
            test: Some(TestNetwork {
                answers: vec![vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))]; 6],
                peer: self.peer,
                max_bytes: 8 * 1024 * 1024,
                budget: BUDGET,
                dns_delay: Duration::ZERO,
            }),
        }
    }
    fn crawl(&self, r: Arc<CourseRuntime>) -> SourceCrawl {
        SourceCrawl::with_fetcher_for_test(r, worker(), self.fetcher())
    }
    fn url(&self, path: &str) -> String {
        format!("http://public-fixture.com:{}{path}", self.peer.port())
    }
    fn count(&self, path: &str) -> usize {
        self.requests
            .lock()
            .iter()
            .filter(|(p, _)| p == path)
            .count()
    }
    async fn seen(&self, path: &str) {
        tokio::time::timeout(BUDGET, async {
            while self.count(path) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
}
impl Drop for Site {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.peer);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

#[test]
fn crawl_robots_matching_and_scope_normalization() {
    let policy=RobotsPolicy::parse(b"User-agent: *\nDisallow: /\nUser-agent: PublicSourceFetcher\nDisallow: /docs/private*\nAllow: /docs/private-ok$\nDisallow: /docs/tie\nAllow: /docs/tie\nCrawl-delay: 2.2\nUser-agent: PublicSourceFetcher\nDisallow: /docs/second\n").unwrap();
    assert_eq!(policy.delay_secs, 3);
    assert!(policy
        .allows("https://public-fixture.com/docs/open")
        .unwrap());
    assert!(!policy
        .allows("https://public-fixture.com/docs/private-x")
        .unwrap());
    assert!(policy
        .allows("https://public-fixture.com/docs/private-ok")
        .unwrap());
    assert!(!policy
        .allows("https://public-fixture.com/docs/private-ok/more")
        .unwrap());
    assert!(policy
        .allows("https://public-fixture.com/docs/tie")
        .unwrap());
    assert!(!policy
        .allows("https://public-fixture.com/docs/second")
        .unwrap());
    let policy =
        RobotsPolicy::parse("User-agent: *\nDisallow: /café\nDisallow: /docs/~name\n".as_bytes())
            .unwrap();
    assert!(!policy
        .allows("https://public-fixture.com/caf%C3%A9")
        .unwrap());
    assert!(!policy
        .allows("https://public-fixture.com/docs/%7Ename")
        .unwrap());
    assert!(RobotsPolicy::parse(br#"{"error":"blocked"}"#).is_err());
    assert!(RobotsPolicy::parse(b"Disallow: /private").is_err());
    assert!(RobotsPolicy::parse(b"# comments only\n").is_ok());
    assert!(RobotsPolicy::parse(b"Sitemap: https://public-fixture.com/sitemap.xml\n").is_ok());
    assert!(RobotsPolicy::parse(b"User-agent: *\nCrawl-delay: 31").is_err());
    assert!(RobotsPolicy::parse(&vec![b'x'; 512 * 1024 + 1]).is_err());
    let scope = FetchScope::pages("https://public-fixture.com/docs/", "/docs/").unwrap();
    assert!(scope.check("https://public-fixture.com/docs/%61").is_ok());
    for url in [
        "https://public-fixture.com/docs2/x",
        "https://other-fixture.com/docs/x",
        "https://public-fixture.com/docs/x?secret=x",
        "https://public-fixture.com/docs/x#fragment",
        "https://public-fixture.com/docs/%2e%2e/outside",
        "https://public-fixture.com/docs/a%2Fb",
        "https://public-fixture.com/docs/%252e%252e/x",
    ] {
        assert!(scope.check(url).is_err(), "{url}");
    }
}
#[tokio::test]
async fn crawl_preview_approval_checkpoint_restart_and_atomic_completion() -> Result<()> {
    let site = Site::new();
    site.routes.lock().get_mut("/docs/two").unwrap().status = 500;
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("courses.db");
    let r = open(&db);
    let id = course(&r);
    let crawler = site.crawl(r.clone());
    let preview = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    assert_eq!(
        preview.candidates,
        vec![
            site.url("/docs/"),
            site.url("/docs/one"),
            site.url("/docs/two")
        ]
    );
    assert_eq!(site.requests.lock().len(), 2);
    assert_eq!(r.store.get(&id)?.revision, 1);
    assert!(r.store.list_sources(&id)?.is_empty());
    assert!(crawler
        .run(&preview.id, BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(site.requests.lock().len(), 2);
    assert!(crawler.approve(&preview.id, &[99]).is_err());
    crawler.approve(&preview.id, &[0, 1, 2])?;
    assert!(crawler.approve(&preview.id, &[0]).is_err());
    assert!(crawler
        .run(&preview.id, BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    let pages = r.store.crawl_pages(&preview.id)?;
    assert_eq!(pages[0].status, "completed");
    assert_eq!(pages[1].status, "completed");
    assert_eq!(pages[2].status, "failed");
    let first_source = pages[1].source_id.clone();
    assert_eq!(site.count("/docs/one"), 1);
    assert_eq!(site.count("/docs/never"), 0);
    assert_eq!(r.store.list_sources(&id)?.len(), 2);
    // Simulate process death after a durable page claim: no live worker/Drop guard remains.
    let running = r.store.claim_crawl(&preview.id)?;
    r.store
        .start_crawl_page(&preview.id, running.claim.as_deref().unwrap(), 2)?;
    drop(crawler);
    drop(r);
    let r = open(&db);
    assert_eq!(
        r.store.get_crawl(&preview.id)?.status,
        CrawlStatus::Interrupted
    );
    assert_eq!(r.store.crawl_pages(&preview.id)?[1].source_id, first_source);
    site.routes.lock().get_mut("/docs/two").unwrap().status = 200;
    let result = site
        .crawl(r.clone())
        .run(&preview.id, BUDGET, ProbeCancellation::new())
        .await?;
    assert_eq!(result.status, CrawlStatus::Completed);
    assert!(result.bytes_reserved < 32 * 1024 * 1024);
    assert_eq!(site.count("/docs/one"), 1);
    assert_eq!(site.count("/docs/"), 1);
    assert_eq!(r.store.list_sources(&id)?.len(), 3);
    assert_eq!(result.expected_revision, r.store.get(&id)?.revision);
    assert_eq!(r.store.crawl_pages(&preview.id)?[1].source_id, first_source);
    let requests = site.requests.lock();
    for pair in requests.windows(2) {
        assert!(pair[1].1.duration_since(pair[0].1) >= Duration::from_millis(950));
    }
    Ok(())
}
#[tokio::test]
async fn crawl_atomic_rollback_then_resume() -> Result<()> {
    let site = Site::new();
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("courses.db");
    let r = open(&db);
    let id = course(&r);
    let crawler = site.crawl(r.clone());
    let plan = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    crawler.approve(&plan.id, &[0])?;
    let conn = rusqlite::Connection::open(&db)?;
    conn.execute_batch("CREATE TRIGGER fail_page BEFORE UPDATE OF status ON course_crawl_pages WHEN NEW.status='completed' BEGIN SELECT RAISE(ABORT,'injected page commit failure'); END;")?;
    assert!(crawler
        .run(&plan.id, BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert!(r.store.list_sources(&id)?.is_empty());
    assert_eq!(r.store.get(&id)?.revision, 1);
    assert_eq!(
        r.store.get_crawl(&plan.id)?.bytes_reserved,
        plan.bytes_reserved + plan.robots_asset.as_ref().map(|a| a.bytes).unwrap_or(0)
    );
    assert!(r.store.crawl_pages(&plan.id)?[0].source_id.is_none());
    conn.execute_batch("DROP TRIGGER fail_page")?;
    let done = crawler
        .run(&plan.id, BUDGET, ProbeCancellation::new())
        .await?;
    assert_eq!(done.status, CrawlStatus::Completed);
    assert_eq!(r.store.list_sources(&id)?.len(), 1);
    Ok(())
}
#[tokio::test]
async fn crawl_image_only_index_can_preview_and_approve_children() -> Result<()> {
    let site = Site::new();
    site.set("/docs/", "<a href='/docs/one'><img src='/docs/image'></a>");
    let dir = tempfile::tempdir()?;
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let crawler = site.crawl(r.clone());
    let plan = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    assert_eq!(plan.candidates.len(), 2);
    crawler.approve(&plan.id, &[1])?;
    assert_eq!(
        crawler
            .run(&plan.id, BUDGET, ProbeCancellation::new())
            .await?
            .status,
        CrawlStatus::Completed
    );
    assert_eq!(r.store.list_sources(&id)?.len(), 1);
    assert_eq!(site.count("/docs/image"), 0);
    assert_eq!(site.count("/docs/"), 1);
    Ok(())
}

#[tokio::test]
async fn crawl_stale_revision_and_live_cancellation_never_attach() -> Result<()> {
    let site = Site::new();
    let dir = tempfile::tempdir()?;
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let crawler = site.crawl(r.clone());
    let plan = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    crawler.approve(&plan.id, &[1])?;
    site.routes.lock().get_mut("/docs/one").unwrap().delay = Duration::from_millis(500);
    let mut run = Box::pin(crawler.run(&plan.id, BUDGET, ProbeCancellation::new()));
    tokio::select! {result=&mut run=>panic!("run exited before request: {result:?}"),_=site.seen("/docs/one")=>{}}
    let c = r.store.get(&id)?;
    r.store
        .save_plan(&id, c.intake, serde_json::json!({"edited":true}))?;
    assert!(run.await.is_err());
    assert!(r.store.list_sources(&id)?.is_empty());
    let count = site.requests.lock().len();
    assert!(crawler
        .run(&plan.id, BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(site.requests.lock().len(), count);
    let id = course(&r);
    let plan = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    crawler.approve(&plan.id, &[2])?;
    site.routes.lock().get_mut("/docs/two").unwrap().delay = Duration::from_millis(500);
    let cancel = ProbeCancellation::new();
    let mut run = Box::pin(crawler.run(&plan.id, BUDGET, cancel.clone()));
    tokio::select! {result=&mut run=>panic!("run exited before request: {result:?}"),_=site.seen("/docs/two")=>{}}
    cancel.cancel();
    assert!(run.await.is_err());
    assert!(r.store.list_sources(&id)?.is_empty());
    assert_eq!(
        r.store.get_crawl(&plan.id)?.status,
        CrawlStatus::Interrupted
    );
    assert!(r.store.get_crawl(&plan.id)?.bytes_reserved >= 8 * 1024 * 1024);
    Ok(())
}
#[tokio::test]
async fn crawl_policy_changes_deadlines_and_policy_redirects_fail_closed() -> Result<()> {
    let site = Site::new();
    let dir = tempfile::tempdir()?;
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let crawler = site.crawl(r.clone());
    let plan = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    crawler.approve(&plan.id, &[1])?;
    site.set("/robots.txt", "User-agent: *\nDisallow: /docs/one\n");
    assert!(crawler
        .run(&plan.id, BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(
        r.store.get_crawl(&plan.id)?.status,
        CrawlStatus::NeedsReview
    );
    assert_eq!(site.count("/docs/one"), 0);
    assert!(r.store.list_sources(&id)?.is_empty());
    site.set("/robots.txt", "User-agent: *\n");
    let plan = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    crawler.approve(&plan.id, &[1])?;
    let before = site.requests.lock().len();
    assert!(crawler
        .run(
            &plan.id,
            Duration::from_millis(20),
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(site.requests.lock().len(), before);
    assert_eq!(
        r.store.get_crawl(&plan.id)?.status,
        CrawlStatus::Interrupted
    );
    site.routes.lock().get_mut("/robots.txt").unwrap().location = Some("/unapproved".into());
    site.routes.lock().get_mut("/robots.txt").unwrap().status = 302;
    assert!(crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(site.count("/unapproved"), 0);
    site.set("/robots.txt", "<html>challenge</html>");
    site.routes.lock().get_mut("/robots.txt").unwrap().mime = Some("text/html");
    let before = site.count("/docs/");
    assert!(crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(site.count("/docs/"), before);
    site.set("/robots.txt", r#"{"error":"blocked"}"#);
    site.routes.lock().get_mut("/robots.txt").unwrap().omit_type = true;
    let before = site.count("/docs/");
    assert!(crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(site.count("/docs/"), before);
    site.routes.lock().get_mut("/robots.txt").unwrap().omit_type = false;
    let before = site.count("/docs/");
    assert!(crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(site.count("/docs/"), before);
    site.routes.lock().remove("/robots.txt");
    let missing = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    assert!(missing.robots_asset.is_none());
    crawler.approve(&missing.id, &[0])?;
    let finished = crawler
        .run(&missing.id, BUDGET, ProbeCancellation::new())
        .await?;
    assert_eq!(finished.status, CrawlStatus::Completed);
    assert_eq!(finished.bytes_reserved, missing.root_asset.bytes);
    Ok(())
}
#[tokio::test]
async fn crawl_scoped_transport_checks_every_hop_private_dns_and_lowered_caps() -> Result<()> {
    let site = Site::new();
    let scope = FetchScope::pages(&site.url("/docs/"), "/docs/")?;
    for target in [
        "/outside",
        "http://outside-fixture.com/docs/x",
        "http://127.0.0.1/docs/x",
        "/docs/%2e%2e/outside",
    ] {
        let mut response = Response::html("");
        response.status = 302;
        response.location = Some(target.into());
        site.routes.lock().insert("/docs/redirect".into(), response);
        let before = site.requests.lock().len();
        let error = site
            .fetcher()
            .fetch_scoped(&site.url("/docs/redirect"), &scope, 100)
            .await
            .err()
            .expect("redirect must be denied");
        assert_eq!(site.requests.lock().len(), before + 1, "{error}");
    }
    site.set("/docs/overflow", "12345");
    assert!(site
        .fetcher()
        .fetch_scoped(&site.url("/docs/overflow"), &scope, 4)
        .await
        .is_err());
    let before = site.requests.lock().len();
    assert!(site
        .fetcher()
        .fetch_scoped(&site.url("/docs/one?secret=x"), &scope, 100)
        .await
        .is_err());
    assert_eq!(site.requests.lock().len(), before);
    let mut private = site.fetcher();
    private.test.as_mut().unwrap().answers = vec![vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]; 6];
    assert!(private
        .fetch_scoped(&site.url("/docs/one"), &scope, 100)
        .await
        .is_err());
    assert_eq!(site.requests.lock().len(), before);
    let origin = FetchScope::origin(&site.url("/"))?;
    assert_eq!(
        site.fetcher()
            .fetch_scoped(&site.url("/missing-robots"), &origin, 512 * 1024)
            .await
            .err()
            .unwrap()
            .kind(),
        std::io::ErrorKind::NotFound
    );
    Ok(())
}
#[tokio::test]
async fn crawl_redirect_to_another_approved_page_is_not_authorized_for_this_claim() -> Result<()> {
    let site = Site::new();
    let dir = tempfile::tempdir()?;
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let crawler = site.crawl(r.clone());
    let plan = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    crawler.approve(&plan.id, &[1, 2])?;
    let mut redirect = Response::html("");
    redirect.status = 302;
    redirect.location = Some("/docs/two".into());
    site.routes.lock().insert("/docs/one".into(), redirect);
    assert!(crawler
        .run(&plan.id, BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(site.count("/docs/two"), 0);
    assert!(r.store.list_sources(&id)?.is_empty());
    Ok(())
}
#[tokio::test]
async fn crawl_discovery_is_finite_and_external_bases_are_not_reinterpreted() -> Result<()> {
    let site = Site::new();
    let dir = tempfile::tempdir()?;
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let crawler = site.crawl(r.clone());
    site.set("/docs/",&format!("<head><base href='https://outside-fixture.com/'></head><a href='docs/one'>External relative</a><a href='{}'>Explicit same origin</a>",site.url("/docs/two")));
    // HTML base authority is DATA: a relative external link must never be joined against root instead.
    let external = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    assert_eq!(
        external.candidates,
        vec![site.url("/docs/"), site.url("/docs/two")]
    );
    let mut html = String::from("<head><base href='/'></head>");
    for i in 0..600 {
        html.push_str(&format!("<a href='/docs/page{i}'>Page</a>"));
    }
    site.set("/docs/", &html);
    let bounded = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    assert_eq!(bounded.candidates.len(), 50);
    assert!(bounded.discovery_truncated);
    assert_eq!(bounded.max_pages, 50);
    assert_eq!(bounded.page_bytes, 8 * 1024 * 1024);
    assert_eq!(bounded.body_budget, 32 * 1024 * 1024);
    assert!(bounded.approved.is_none());
    assert!(r.store.list_sources(&id)?.is_empty());
    assert_eq!(site.requests.lock().len(), 4);
    Ok(())
}
#[test]
fn crawl_repository_budget_settlement_charges_root_once_and_binds_claimed_url() -> Result<()> {
    // Repository-only metadata fixture; the separate live pipeline tests verify real files and extraction.
    use sha2::{Digest, Sha256};
    use store::{
        CrawlPlan, Locator, SectionStatus, SourceDraft, SourceKind, SourceOrigin, SourceSection,
        TaskAsset,
    };
    let dir = tempfile::tempdir()?;
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let root = "http://public-fixture.com/docs/";
    let one = format!("{root}one");
    let two = format!("{root}two");
    let stamp = "2026-11-17T00:00:00Z";
    let size = 8 * 1024 * 1024;
    let p = r.store.create_crawl(CrawlPlan {
        id: uuid::Uuid::new_v4().to_string(),
        course_id: id.clone(),
        expected_revision: 1,
        root: root.into(),
        scope_path: "/docs/".into(),
        root_asset: TaskAsset {
            name: "crawl_root".into(),
            sha256: "a".repeat(64),
            bytes: size,
        },
        root_fetched_at: stamp.into(),
        robots_asset: Some(TaskAsset {
            name: "crawl_robots".into(),
            sha256: "c".repeat(64),
            bytes: 123,
        }),
        robots_hash: "c".repeat(64),
        delay_secs: 1,
        max_pages: 50,
        page_bytes: size,
        body_budget: 32 * 1024 * 1024,
        candidates: vec![root.into(), one.clone(), two.clone()],
        discovery_truncated: false,
        approved: None,
        status: CrawlStatus::Preview,
        bytes_reserved: size + 123,
        robots_reserved: 0,
        claim: None,
    })?;
    r.store.approve_crawl(&p.id, &[0, 1, 2])?;
    let running = r.store.claim_crawl(&p.id)?;
    let claim = running.claim.unwrap();
    r.store.reserve_crawl_robots(&p.id, &claim)?;
    r.store.settle_crawl_robots(&p.id, &claim, 123)?;
    assert!(r.store.settle_crawl_robots(&p.id, &claim, 0).is_err());
    let draft = |url: &str, hash: &str| SourceDraft {
        title: "Budget fixture".into(),
        kind: SourceKind::Html,
        origin: SourceOrigin::Web {
            display_url: url.into(),
            origin_hash: format!("{:x}", Sha256::digest(url.as_bytes())),
            query_omitted: false,
            fetched_at: stamp.into(),
        },
        sha256: hash.repeat(64),
        bytes: size,
        extractor_version: "basic-v1".into(),
        warnings: Vec::new(),
    };
    let rows = || {
        vec![SourceSection {
            ordinal: 0,
            locator: Locator::Html {
                block: 1,
                heading: None,
            },
            status: SectionStatus::Ready,
            text: "bounded evidence".into(),
        }]
    };
    assert_eq!(r.store.start_crawl_page(&p.id, &claim, 0)?, 0);
    assert!(r
        .store
        .complete_crawl_page(&p.id, &claim, 0, draft(root, "b"), rows())
        .is_err());
    r.store
        .complete_crawl_page(&p.id, &claim, 0, draft(root, "a"), rows())?;
    assert_eq!(r.store.start_crawl_page(&p.id, &claim, 1)?, size);
    assert!(r
        .store
        .complete_crawl_page(&p.id, &claim, 1, draft(&two, "b"), rows())
        .is_err());
    r.store
        .complete_crawl_page(&p.id, &claim, 1, draft(&one, "b"), rows())?;
    assert_eq!(r.store.start_crawl_page(&p.id, &claim, 2)?, size);
    r.store
        .complete_crawl_page(&p.id, &claim, 2, draft(&two, "d"), rows())?;
    r.store
        .stop_crawl(&p.id, &claim, CrawlStatus::Completed, "")?;
    assert_eq!(r.store.get_crawl(&p.id)?.bytes_reserved, 3 * size + 246);
    let pages = r.store.crawl_pages(&p.id)?;
    assert_eq!(
        pages.iter().map(|p| p.bytes).collect::<Vec<_>>(),
        vec![0, size, size]
    );
    assert!(r
        .store
        .list_sources(&id)?
        .iter()
        .all(|s| s.metadata.bytes == size));
    Ok(())
}
#[tokio::test]
async fn crawl_resume_finalizes_committed_pages_without_more_network_or_budget() -> Result<()> {
    let site = Site::new();
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("courses.db");
    let r = open(&db);
    let id = course(&r);
    let crawler = site.crawl(r.clone());
    let plan = crawler
        .preview(&id, &site.url("/docs/"), BUDGET, ProbeCancellation::new())
        .await?;
    crawler.approve(&plan.id, &[0])?;
    let conn = rusqlite::Connection::open(&db)?;
    conn.execute_batch("CREATE TRIGGER fail_final BEFORE UPDATE OF body ON course_crawls WHEN json_extract(NEW.body,'$.status')='completed' BEGIN SELECT RAISE(ABORT,'injected final flag failure'); END;")?;
    assert!(crawler
        .run(&plan.id, BUDGET, ProbeCancellation::new())
        .await
        .is_err());
    let source = r.store.crawl_pages(&plan.id)?[0].source_id.clone();
    assert!(source.is_some());
    assert_eq!(r.store.list_sources(&id)?.len(), 1);
    conn.execute_batch("DROP TRIGGER fail_final")?;
    // Simulate the valid boundary where earlier retained failed attempts exhausted the remaining allowance.
    conn.execute(
        "UPDATE course_crawls SET body=json_set(body,'$.bytes_reserved',33554432) WHERE id=?1",
        [&plan.id],
    )?;
    let before = r.store.get_crawl(&plan.id)?.bytes_reserved;
    let requests = site.requests.lock().len();
    let mut path = db.canonicalize()?.into_os_string();
    path.push(".courses-assets");
    std::fs::remove_file(PathBuf::from(path).join(&plan.root_asset.sha256))?;
    assert_eq!(
        crawler
            .run(&plan.id, BUDGET, ProbeCancellation::new())
            .await?
            .status,
        CrawlStatus::Completed
    );
    assert_eq!(site.requests.lock().len(), requests);
    assert_eq!(r.store.get_crawl(&plan.id)?.bytes_reserved, before);
    assert_eq!(r.store.crawl_pages(&plan.id)?[0].source_id, source);
    assert_eq!(r.store.list_sources(&id)?.len(), 1);
    Ok(())
}
