use ccie_terminal_lib::bridge::SidecarSupervisor;
use serde_json::json;

fn supervisor(script: &str) -> SidecarSupervisor {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let python = root.join(if cfg!(windows) {
        "sidecar/.venv/Scripts/python.exe"
    } else {
        "sidecar/.venv/bin/python"
    });
    SidecarSupervisor::new(
        python.to_string_lossy().into_owned(),
        vec!["-I".into(), "-u".into(), "-c".into(), script.into()],
    )
}

#[test]
fn reserved_recycle_exit_reports_timeout_and_next_call_can_respawn() {
    let sidecar = supervisor("import os,sys; sys.stdin.readline(); os._exit(75)");
    for _ in 0..2 {
        let message = sidecar
            .call("synthetic", json!({}))
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("sandbox") && message.contains("75"),
            "{message}"
        );
        assert!(
            message.contains("retry"),
            "must warn about uncertain prior actions: {message}"
        );
        assert!(!message.contains("stdout closed"), "{message}");
    }
    sidecar.shutdown();
}

#[test]
fn ordinary_exit_reports_confirmed_exit_code() {
    let sidecar = supervisor("import os,sys; sys.stdin.readline(); os._exit(19)");
    let message = sidecar
        .call("synthetic", json!({}))
        .unwrap_err()
        .to_string();
    assert!(message.contains("19"), "{message}");
    assert!(!message.contains("sandbox"), "{message}");
    sidecar.shutdown();
}

#[test]
fn invalid_stdout_is_a_read_error_not_eof_and_does_not_expose_bytes() {
    let sidecar = supervisor("import sys; sys.stdin.readline(); sys.stdout.buffer.write(b'PRIVATE_PAYLOAD\\xff\\n'); sys.stdout.flush(); sys.stdin.read()");
    let message = sidecar
        .call("synthetic", json!({}))
        .unwrap_err()
        .to_string();
    assert!(message.contains("stdout read failed"), "{message}");
    assert!(!message.contains("PRIVATE_PAYLOAD"), "{message}");
    assert!(!message.contains("stdout closed"), "{message}");
    sidecar.shutdown();
}
