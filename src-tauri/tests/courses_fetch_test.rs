#[path = "../src/courses/fetch.rs"]
mod fetch;
#[path = "../src/logging.rs"]
pub mod logging;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

fn peer(reply: &'static [u8]) -> (SocketAddr, std::thread::JoinHandle<Vec<String>>) {
    scripted_peer(vec![reply.to_vec()], Duration::ZERO)
}

fn scripted_peer(
    replies: Vec<Vec<u8>>,
    hold: Duration,
) -> (SocketAddr, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut requests = Vec::new();
        for reply in replies {
            let until = std::time::Instant::now() + Duration::from_secs(1);
            let mut socket = loop {
                if let Ok((socket, _)) = listener.accept() {
                    break socket;
                }
                if std::time::Instant::now() > until {
                    return requests;
                }
                std::thread::sleep(Duration::from_millis(2));
            };
            // Accepted sockets can inherit nonblocking mode on macOS. A partial
            // request must not be mistaken for EOF before its headers arrive.
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") && request.len() < 16384 {
                let mut byte = [0];
                if socket.read(&mut byte).unwrap_or(0) == 0 {
                    break;
                }
                request.push(byte[0]);
            }
            requests.push(String::from_utf8(request).unwrap());
            let _ = socket.write_all(&reply);
            std::thread::sleep(hold);
            let _ = socket.shutdown(std::net::Shutdown::Write);
            // Drain the peer close so a dropped fixture socket cannot reset an
            // otherwise complete response while the client is reading it.
            let mut remaining = [0; 1024];
            while let Ok(n) = socket.read(&mut remaining) {
                if n == 0 {
                    break;
                }
            }
        }
        requests
    });
    (address, thread)
}

fn fetcher(peer: SocketAddr) -> fetch::SourceFetcher {
    static LOGGING: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    LOGGING.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        logging::init_logging(logging::LogConfig::new().with_log_dir(dir.path().into())).unwrap();
        dir
    });
    fetch::SourceFetcher {
        test: Some(fetch::TestNetwork {
            answers: vec![vec!["8.8.8.8".parse().unwrap()]; 7],
            peer,
            max_bytes: 1024,
            budget: Duration::from_secs(1),
            dns_delay: Duration::ZERO,
        }),
    }
}

#[test]
fn crawl_scope_resolves_fragments_without_expanding_authorization() {
    let root = "https://pinned.fixture.org/docs/index.html";
    let origin = fetch::FetchScope::origin(root).unwrap();
    assert!(origin.check("https://pinned.fixture.org/elsewhere").is_ok());
    assert!(origin.check("https://other.fixture.org/docs/a").is_err());
    let pages = fetch::FetchScope::pages(root, "/docs/").unwrap();
    let base = url::Url::parse(root).unwrap();
    let target = "https://pinned.fixture.org/docs/chapter.html".to_owned();
    assert_eq!(
        pages.resolve(&base, "chapter.html#section").unwrap(),
        target
    );
    assert!(pages.resolve(&base, "../outside.html").is_err());
    assert!(pages.resolve(&base, "chapter.html?token=PRIVATE").is_err());
    let approved = pages.restrict(std::slice::from_ref(&target)).unwrap();
    assert!(approved.check(&target).is_ok());
    assert!(approved.check(root).is_err());
    assert_eq!(
        approved.resolve(&base, "chapter.html#other").unwrap(),
        target
    );
}

#[tokio::test]
async fn crawl_scoped_fetch_applies_lowered_limits_and_blocks_redirect_targets() {
    let (address, thread) = peer(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nhello");
    let root = format!("http://pinned.fixture.org:{}/docs/a", address.port());
    let scope = fetch::FetchScope::pages(&root, "/docs/").unwrap();
    assert!(fetcher(address)
        .fetch_scoped(&root, &scope, 4)
        .await
        .is_err());
    assert_eq!(thread.join().unwrap().len(), 1);

    let (address, thread) = peer(b"HTTP/1.1 302 Found\r\nLocation: /outside\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let root = format!("http://pinned.fixture.org:{}/docs/a", address.port());
    let scope = fetch::FetchScope::pages(&root, "/docs/").unwrap();
    assert!(fetcher(address)
        .fetch_scoped(&root, &scope, 16)
        .await
        .is_err());
    let requests = thread.join().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].starts_with("GET /docs/a "));
}

#[test]
fn fixture_waits_for_complete_fragmented_request_headers() {
    let (address, server) =
        peer(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let mut client = std::net::TcpStream::connect(address).unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    client.write_all(b"GET /fragmented").unwrap();
    let mut byte = [0];
    let premature = client.read(&mut byte);
    assert!(
        matches!(premature, Err(ref error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)),
        "fixture must wait for full request headers before responding"
    );
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    client
        .write_all(b" HTTP/1.1\r\nHost: fixture\r\n\r\n")
        .unwrap();
    let mut response = Vec::new();
    client.read_to_end(&mut response).unwrap();
    drop(client);
    assert!(response.starts_with(b"HTTP/1.1 200"));
    assert_eq!(
        server.join().unwrap().concat(),
        "GET /fragmented HTTP/1.1\r\nHost: fixture\r\n\r\n"
    );
}

#[tokio::test]
async fn pinned_fetch_streams_snapshot_and_only_returns_redacted_provenance() {
    let (address, thread) = peer(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\nhello");
    let result = fetcher(address)
        .fetch(&format!(
            "http://pinned.fixture.org:{}/a?access=SECRET#fragment",
            address.port()
        ))
        .await;
    let request = thread.join().unwrap().concat();
    let mut source = result.unwrap();
    let mut text = String::new();
    source.file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "hello");
    assert_eq!(source.bytes, 5);
    assert_eq!(
        source.sha256,
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    assert_eq!(
        source.display_url,
        format!("http://pinned.fixture.org:{}/a", address.port())
    );
    assert_eq!(
        source.content_type.as_deref(),
        Some("text/plain; charset=utf-8")
    );
    assert!(source.query_omitted);
    assert_eq!(source.origin_hash.len(), 64);
    assert!(!source.origin_hash.contains("SECRET"));
    assert!(request.starts_with("GET /a?access=SECRET HTTP/1.1\r\n"));
    assert!(request
        .to_ascii_lowercase()
        .contains(&format!("host: pinned.fixture.org:{}\r\n", address.port())));
    assert!(request
        .to_ascii_lowercase()
        .contains("accept-encoding: identity\r\n"));
    assert!(!request.to_ascii_lowercase().contains("cookie:"));
}

#[tokio::test]
async fn redirects_reject_empty_userinfo_even_when_url_join_would_erase_it() {
    let (address, thread) = peer(
        b"HTTP/1.1 302 Found\r\nLocation: //@pinned.fixture.org/next\r\nContent-Length: 0\r\n\r\n",
    );
    let error = fetcher(address)
        .fetch(&format!("http://pinned.fixture.org:{}/", address.port()))
        .await
        .err()
        .unwrap();
    thread.join().unwrap();
    assert!(error.to_string().contains("userinfo"), "{error:?}");
}

#[tokio::test]
async fn mixed_dns_and_redirect_rebinding_fail_before_connecting_to_bad_answers() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut fetcher = fetcher(listener.local_addr().unwrap());
    fetcher.test.as_mut().unwrap().answers[0].push("127.0.0.1".parse().unwrap());
    let error = fetcher
        .fetch("http://pinned.fixture.org/?token=SECRET")
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("DNS"));
    assert!(!format!("{error:?}").contains("SECRET"));
    assert!(
        listener.accept().is_err(),
        "mixed DNS connected before validation"
    );

    let (address, thread) =
        peer(b"HTTP/1.1 302 Found\r\nLocation: /next?token=SECRET\r\nContent-Length: 0\r\n\r\n");
    let mut fetcher = self::fetcher(address);
    fetcher.test.as_mut().unwrap().answers[1] = vec!["169.254.169.254".parse().unwrap()];
    let error = fetcher
        .fetch(&format!("http://pinned.fixture.org:{}/", address.port()))
        .await
        .err()
        .unwrap();
    thread.join().unwrap();
    assert!(
        error.to_string().contains("DNS"),
        "redirect did not re-resolve: {error:?}"
    );
    assert!(!format!("{error:?}").contains("SECRET"));

    let (address, thread) = peer(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/private?token=SECRET\r\nContent-Length: 0\r\n\r\n");
    let error = self::fetcher(address)
        .fetch(&format!("http://pinned.fixture.org:{}/", address.port()))
        .await
        .err()
        .unwrap();
    thread.join().unwrap();
    assert!(error.to_string().contains("not public"));
    assert!(!format!("{error:?}").contains("SECRET"));
}

#[tokio::test]
async fn body_caps_encoding_headers_and_status_are_fail_closed() {
    for response in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: 1025\r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n1\r\nx\r\n0\r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Encoding: gzip\r\n\r\nhello"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Encoding: br\r\n\r\nhello"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: invalid\r\n\r\nhello"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: text/plain\r\nContent-Type: text/html\r\n\r\nhello"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhello"[..],
        &b"HTTP/1.1 403 Forbidden SECRET\r\nContent-Length: 6\r\n\r\nSECRET"[..],
    ] {
        let (address, thread) = peer(response);
        let mut fetcher = fetcher(address);
        fetcher.test.as_mut().unwrap().max_bytes = 5;
        let error = fetcher.fetch(&format!("http://pinned.fixture.org:{}/?token=SECRET", address.port()))
            .await.err().expect("unsafe response accepted");
        thread.join().unwrap();
        assert!(!format!("{error:?}").contains("SECRET"));
    }
    // Exact cap, chunked framing and no MIME header are valid.
    let (address, thread) = peer(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Encoding: identity\r\n\r\n5\r\nhello\r\n0\r\n\r\n");
    let mut fetcher = fetcher(address);
    fetcher.test.as_mut().unwrap().max_bytes = 5;
    let source = fetcher
        .fetch(&format!("http://pinned.fixture.org:{}/", address.port()))
        .await
        .unwrap();
    thread.join().unwrap();
    assert_eq!(source.bytes, 5);
    assert!(source.content_type.is_none());
    assert!(!source.query_omitted);
}

#[tokio::test]
async fn deadline_includes_dns_and_never_connects_after_it_expires() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut fetcher = fetcher(listener.local_addr().unwrap());
    fetcher.test.as_mut().unwrap().budget = Duration::from_millis(15);
    fetcher.test.as_mut().unwrap().dns_delay = Duration::from_secs(1);
    let error = fetcher
        .fetch("http://pinned.fixture.org/")
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(listener.accept().is_err());
}

#[tokio::test]
async fn redirect_loops_stop_at_five_and_valid_redirect_preserves_final_identity() {
    let redirect = b"HTTP/1.1 302 Found\r\nLocation: /again?token=SECRET\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    let (address, thread) = scripted_peer(vec![redirect; 6], Duration::ZERO);
    let error = fetcher(address)
        .fetch(&format!("http://pinned.fixture.org:{}/", address.port()))
        .await
        .err()
        .unwrap();
    assert_eq!(thread.join().unwrap().len(), 6);
    assert!(error.to_string().contains("redirect limit"));
    assert!(!format!("{error:?}").contains("SECRET"));

    let redirect = b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /final?doc=one#first\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    let ok = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    let (address, thread) =
        scripted_peer(vec![redirect, ok.clone(), ok.clone(), ok], Duration::ZERO);
    let fetcher = fetcher(address);
    let first = fetcher
        .fetch(&format!(
            "http://pinned.fixture.org:{}/start",
            address.port()
        ))
        .await
        .unwrap();
    let same = fetcher
        .fetch(&format!(
            "http://PINNED.fixture.org:{}/final?doc=one#different",
            address.port()
        ))
        .await
        .unwrap();
    let different = fetcher
        .fetch(&format!(
            "http://pinned.fixture.org:{}/final?doc=two",
            address.port()
        ))
        .await
        .unwrap();
    let requests = thread.join().unwrap();
    assert_eq!(requests.len(), 4);
    assert_eq!(
        first.display_url,
        format!("http://pinned.fixture.org:{}/final", address.port())
    );
    assert_eq!(
        first.origin_hash, same.origin_hash,
        "fragment/case leaked into origin identity"
    );
    assert_ne!(
        same.origin_hash, different.origin_hash,
        "query-backed documents collided"
    );
    assert_eq!(same.display_url, different.display_url);
    assert!(requests
        .iter()
        .all(|request| !request.contains("referer:") && !request.contains('#')));
}

#[tokio::test]
async fn deadline_bounds_body_reads_and_accumulates_across_redirects() {
    let (address, thread) = scripted_peer(
        vec![b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n".to_vec()],
        Duration::from_millis(100),
    );
    let mut fetcher = fetcher(address);
    fetcher.test.as_mut().unwrap().budget = Duration::from_millis(25);
    let error = fetcher
        .fetch(&format!("http://pinned.fixture.org:{}/", address.port()))
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert_eq!(thread.join().unwrap().len(), 1);

    let redirect =
        b"HTTP/1.1 302 Found\r\nLocation: /again\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_vec();
    let (address, thread) = scripted_peer(vec![redirect; 3], Duration::from_millis(70));
    let mut fetcher = self::fetcher(address);
    fetcher.test.as_mut().unwrap().budget = Duration::from_millis(110);
    let error = fetcher
        .fetch(&format!("http://pinned.fixture.org:{}/", address.port()))
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    thread.join().unwrap();
}

#[tokio::test]
async fn content_type_and_location_headers_are_bounded() {
    for (response_index, response) in [
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nContent-Type: text/plain;{}\r\n\r\n",
            "x".repeat(257)
        ),
        format!(
            "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nLocation: /{}\r\n\r\n",
            "x".repeat(8193)
        ),
        "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nLocation: /a\r\nLocation: /b\r\n\r\n"
            .to_owned(),
    ]
    .into_iter()
    .enumerate()
    {
        let (address, thread) = scripted_peer(vec![response.into_bytes()], Duration::ZERO);
        let error = fetcher(address)
            .fetch(&format!("http://pinned.fixture.org:{}/", address.port()))
            .await
            .err()
            .unwrap();
        assert_eq!(thread.join().unwrap().len(), 1);
        // The HTTP parser may reject the response before our header checks.
        // Both layers must fail closed without exposing peer-controlled values.
        assert!(
            matches!(
                error.to_string().as_str(),
                "Duplicate or oversized source header" | "Source HTTP request failed"
            ),
            "response case {response_index}: {error:?}"
        );
    }
}

#[test]
fn address_policy_rejects_empty_and_mixed_answers_including_ipv6() {
    assert!(fetch::validate_addresses(&[]).is_err());
    for address in [
        "[::]:80",
        "[::ffff:127.0.0.1]:80",
        "[fc00::1]:80",
        "[ff02::1]:80",
        "[64:ff9b:1::1]:80",
        "192.168.0.1:80",
    ] {
        assert!(fetch::validate_addresses(&[
            "8.8.8.8:80".parse().unwrap(),
            address.parse().unwrap()
        ])
        .is_err());
    }
    assert!(fetch::validate_addresses(&[
        "8.8.8.8:80".parse().unwrap(),
        "[2606:4700:4700::1111]:80".parse().unwrap()
    ])
    .is_ok());
}

#[test]
fn public_url_policy_rejects_non_public_destinations_and_userinfo() {
    for input in [
        "file:///etc/hosts",
        "ftp://public.org/a",
        "http://localhost/a",
        "http://printer/a",
        "http://router.internal/a",
        "http://a.local./a",
        "http://a.home.arpa/a",
        "http://a.invalid/a",
        "http://user:secret@public.org/a",
        "http://@public.org/a",
        "http://127.1/a",
        "http://2130706433/a",
        "http://0x7f000001/a",
        "http://0177.0.0.1/a",
        "http://10.1.2.3/a",
        "http://192.0.2.1/a",
        "http://100.64.0.1/a",
        "http://198.19.0.1/a",
        "http://224.0.0.1/a",
        "http://255.255.255.255/a",
        "http://192.31.196.1/a",
        "http://192.52.193.1/a",
        "http://192.175.48.1/a",
        "http://[2620:4f:8000::1]/a",
        "http://public.org../a",
        "http://[::1]/a",
        "http://[::ffff:8.8.8.8]/a",
        "http://[64:ff9b::808:808]/a",
        "http://[2002:0808:0808::1]/a",
        "http://[2001:db8::1]/a",
        "http://[2001::1]/a",
        "http://[3fff::1]/a",
        "http://[fe80::1]/a",
    ] {
        assert!(fetch::validate_url(input).is_err(), "accepted {input}");
    }
    for input in [
        "https://public.org/a?q=secret#f",
        "http://8.8.8.8/",
        "https://[2606:4700:4700::1111]/",
    ] {
        assert!(fetch::validate_url(input).is_ok(), "rejected {input}");
    }
}
