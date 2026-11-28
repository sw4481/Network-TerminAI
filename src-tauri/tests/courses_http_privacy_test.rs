#[path = "../src/courses/fetch.rs"]
pub mod fetch;
#[path = "../src/logging.rs"]
pub mod logging;

fn child(mode: &str) -> bool {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    let tag = format!("{name}/{mode}");
    if std::env::var("COURSES_HTTP_PRIVACY_CHILD").as_deref() == Ok(&tag) {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("COURSES_HTTP_PRIVACY_CHILD", tag)
        .env("RUST_LOG", "trace,reqwest=trace,hyper=trace,h2=trace")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("running 1 test"));
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

#[tokio::test]
async fn fetch_fails_closed_without_successful_logging_installation() {
    use tracing_subscriber::util::SubscriberInitExt;
    if child("failure") {
        return;
    }
    assert!(!logging::http_privacy_installed());
    let fetcher = fetch::SourceFetcher::default();
    let error = fetcher
        .fetch("http://127.0.0.1/?token=SECRET")
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("privacy guard"));
    let file = tempfile::NamedTempFile::new().unwrap();
    assert!(
        logging::init_logging(logging::LogConfig::new().with_log_dir(file.path().into())).is_err()
    );
    assert!(!logging::http_privacy_installed());
    // App startup tolerates failed init; an unrelated subscriber must not make
    // the HTTP readiness flag true after the mandatory installation conflicts.
    tracing_subscriber::registry().try_init().unwrap();
    let dir = tempfile::tempdir().unwrap();
    assert!(
        logging::init_logging(logging::LogConfig::new().with_log_dir(dir.path().into())).is_err()
    );
    assert!(!logging::http_privacy_installed());
    let error = fetcher
        .fetch("http://127.0.0.1/?token=SECRET")
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("privacy guard"));
    assert!(!format!("{error:?}").contains("SECRET"));
}

#[tokio::test]
async fn http_namespaces_cannot_log_wire_values_in_pretty_or_json() {
    if std::env::var("COURSES_HTTP_PRIVACY_CHILD").is_err() {
        for mode in ["pretty", "json"] {
            assert!(child(mode));
        }
        return;
    }
    let json = std::env::var("COURSES_HTTP_PRIVACY_CHILD")
        .unwrap()
        .ends_with("/json");
    let dir = tempfile::tempdir().unwrap();
    logging::init_logging(
        logging::LogConfig::new()
            .with_log_dir(dir.path().into())
            .with_production_mode(json),
    )
    .unwrap();
    for target in [
        "reqwest",
        "reqwest::async_impl::client",
        "hyper",
        "hyper::proto::h1",
        "h2",
        "h2::frame::headers",
    ] {
        for level in [
            log::Level::Trace,
            log::Level::Debug,
            log::Level::Info,
            log::Level::Warn,
            log::Level::Error,
        ] {
            log::log!(target: target, level, "HTTP_WIRE_CANARY");
        }
    }
    tracing::trace!(target: "reqwest", "HTTP_WIRE_CANARY");
    tracing::debug!(target: "reqwest::future", "HTTP_WIRE_CANARY");
    tracing::info!(target: "hyper::future", "HTTP_WIRE_CANARY");
    tracing::warn!(target: "h2", "HTTP_WIRE_CANARY");
    tracing::error!(target: "h2::future", "HTTP_WIRE_CANARY");
    tracing::event!(target: "log", tracing::Level::ERROR, { "log.target" = "reqwest::future", message = "HTTP_WIRE_CANARY" });
    tracing::event!(target: "log", tracing::Level::ERROR, { "log.target" = "hyper::future", message = "HTTP_WIRE_CANARY" });
    tracing::event!(target: "log", tracing::Level::ERROR, { "log.target" = "h2::future", message = "HTTP_WIRE_CANARY" });
    assert!(logging::http_privacy_installed());
    // Exercise the actual reqwest Policy::none path which used to DEBUG-log
    // the raw redirect Location before our caller could redact anything.
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut socket = loop {
            if let Ok((socket, _)) = listener.accept() {
                break socket;
            }
            assert!(
                std::time::Instant::now() < until,
                "redirect fixture never contacted"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
            let mut byte = [0];
            if socket.read(&mut byte).unwrap_or(0) == 0 {
                break;
            }
            request.push(byte[0]);
        }
        socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://public.org/doc?token=RAW_REDIRECT_CANARY\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        let _ = socket.shutdown(std::net::Shutdown::Write);
        let mut rest = [0; 1024];
        while let Ok(n) = socket.read(&mut rest) {
            if n == 0 {
                break;
            }
        }
    });
    let response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap()
        .get(format!("http://{address}/?token=RAW_REQUEST_CANARY"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 302);
    drop(response);
    thread.join().unwrap();
    tracing::trace!(target: "ccie_terminal_lib::courses", "SAFE_APP_SENTINEL");
    log::trace!(target: "reqwestish::fixture", "SAFE_ANCHORED_SENTINEL");
    let text: String = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert!(text.contains("SAFE_APP_SENTINEL"));
    assert!(text.contains("SAFE_ANCHORED_SENTINEL"));
    for marker in [
        "HTTP_WIRE_CANARY",
        "RAW_REDIRECT_CANARY",
        "RAW_REQUEST_CANARY",
    ] {
        assert!(
            !text.contains(marker),
            "HTTP wire data reached logging sink"
        );
    }
    if json {
        for line in text.lines().filter(|s| !s.is_empty()) {
            serde_json::from_str::<serde_json::Value>(line).unwrap();
        }
    }
}
