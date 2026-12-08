//! Real installed production helper; synthetic source only.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
pub mod vault {
    pub use crate::existing_aead as aead;
}
#[path = "../src/firewall_migration/analysis_protocol.rs"]
pub mod analysis_protocol;
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact;
#[path = "../src/firewall_migration/controller.rs"]
pub mod controller;
#[path = "../src/firewall_migration/review_worker.rs"]
pub mod review_worker;
pub mod firewall_migration {
    pub use crate::{analysis_protocol, artifact, controller, review_worker};
}

#[cfg(all(test, unix))]
mod tests {
    use super::{
        controller::Timeouts,
        review_worker::{self, Operation},
    };
    use std::{
        path::PathBuf,
        sync::{atomic::AtomicBool, Arc},
        time::Duration,
    };
    fn python() -> PathBuf {
        option_env!("CCIE_REPO_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .unwrap()
                    .to_path_buf()
            })
            .join("sidecar/.venv/bin/python")
    }
    #[test]
    fn actual_helper_prepares_bound_private_inputs() {
        let output = review_worker::run(python(), Operation::PrepareInitialInputs,
            serde_json::json!({"context":{"kind":"vdom","vdom":"LAB"},"selected":[],"bindUnwrapped":false}),
            &[b"config vdom\nedit LAB\nnext\nend\n"],
            Timeouts {startup:Duration::from_secs(5), overall:Duration::from_secs(15)}, Arc::new(AtomicBool::new(false))).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&output.bytes).unwrap();
        assert_eq!(value["version"], 3);
        assert_eq!(value["selected_context"]["vdom"], "LAB");
    }

    fn limits() -> Timeouts {
        Timeouts {
            startup: Duration::from_secs(5),
            overall: Duration::from_secs(15),
        }
    }
    fn args() -> serde_json::Value {
        serde_json::json!({"context":{"kind":"vdom","vdom":"LAB"},"selected":[],"bindUnwrapped":false})
    }
    fn frame(kind: u8, raw: &[u8]) -> Vec<u8> {
        let mut wire = b"FWR1".to_vec();
        wire.push(kind);
        wire.extend((raw.len() as u64).to_be_bytes());
        wire.extend(raw);
        wire
    }
    fn message(reader: &mut dyn std::io::Read) -> serde_json::Value {
        let mut header = [0; 13];
        reader.read_exact(&mut header).unwrap();
        assert_eq!(&header[..5], b"FWR1J");
        let length = u64::from_be_bytes(header[5..].try_into().unwrap()) as usize;
        assert!(length <= 65536);
        let mut raw = vec![0; length];
        reader.read_exact(&mut raw).unwrap();
        serde_json::from_slice(&raw).unwrap()
    }
    #[test]
    fn actual_owned_transport_rejects_hash_length_body_cap_and_eof() {
        use super::controller::ReviewTransport;
        use sha2::{Digest, Sha256};
        let source = b"config vdom\nedit LAB\nnext\nend\n";
        for mode in ["hash", "length", "cap", "eof"] {
            let mut transport =
                ReviewTransport::new(python(), limits(), Arc::new(AtomicBool::new(false))).unwrap();
            let reference_hash = if mode == "hash" {
                "0".repeat(64)
            } else {
                hex::encode(Sha256::digest(source))
            };
            let req = serde_json::json!({"version":1,"operation":"prepare_initial_inputs","requestId":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","args":args(),
                "blobRefs":[{"role":"source","byteLength":source.len(),"sha256":reference_hash}]});
            transport
                .input()
                .unwrap()
                .write_all(&frame(b'J', &serde_json::to_vec(&req).unwrap()))
                .unwrap();
            assert_eq!(message(transport.output())["ready"], true);
            transport.ready().unwrap();
            let mut wire = frame(b'B', source);
            if mode == "length" {
                wire[12] -= 1;
            }
            if mode == "cap" {
                wire = b"FWR1B".to_vec();
                wire.extend((16u64 * 1024 * 1024 + 1).to_be_bytes());
            }
            if mode == "eof" {
                wire.push(1);
            }
            transport.input().unwrap().write_all(&wire).unwrap();
            transport.close_input();
            let result = message(transport.output());
            assert_eq!(result["error"], "invalid_request");
            assert!(result.get("output").is_none());
            // finish enforces EOF, nonzero numeric exit, leader ownership/reap.
            let _signal_attempt = transport.finish(false).unwrap();
        }
    }
    #[test]
    fn actual_owned_transport_rejects_control_header_before_body() {
        use super::controller::ReviewTransport;
        for magic in [b"FWR1J", b"FWA1J"] {
            let mut transport =
                ReviewTransport::new(python(), limits(), Arc::new(AtomicBool::new(false))).unwrap();
            let mut wire = magic.to_vec();
            wire.extend(65537u64.to_be_bytes());
            transport.input().unwrap().write_all(&wire).unwrap();
            transport.close_input();
            let mut byte = [0];
            assert_eq!(transport.output().read(&mut byte).unwrap(), 0);
            transport.finish(false).unwrap();
        }
    }
    #[test]
    fn actual_helper_errors_are_owned_and_no_partial_payload_is_returned() {
        use super::review_worker::{Failure, WorkerError};
        let error = review_worker::run(
            python(),
            Operation::PrepareInitialInputs,
            args(),
            &[b"# unknown source\n"],
            limits(),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap_err();
        assert_eq!(error, Failure::Worker(WorkerError::InvalidRequest));
        let error = review_worker::run(
            python(),
            Operation::Assessment,
            serde_json::json!({"kind":"assessment"}),
            &[b"{}", b"{}"],
            limits(),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap_err();
        assert_eq!(error, Failure::Worker(WorkerError::PreviewUnavailable));
    }
    #[test]
    fn cancellation_and_timeout_spend_bounded_owned_transport_budget() {
        use super::{controller::Error, review_worker::Failure};
        let error = review_worker::run(
            python(),
            Operation::PrepareInitialInputs,
            args(),
            &[b""],
            limits(),
            Arc::new(AtomicBool::new(true)),
        )
        .unwrap_err();
        assert_eq!(error, Failure::Transport(Error::Cancelled));
        let error = review_worker::run(
            python(),
            Operation::PrepareInitialInputs,
            args(),
            &[b""],
            Timeouts {
                startup: Duration::from_nanos(1),
                overall: Duration::from_nanos(1),
            },
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap_err();
        assert_eq!(error, Failure::Transport(Error::Timeout));
    }
    #[test]
    fn active_cancel_and_stalled_pipe_timeout_cleanup_owned_leader() {
        use super::controller::{Error, ReviewTransport};
        use std::sync::atomic::Ordering;
        let cancel = Arc::new(AtomicBool::new(false));
        let mut transport = ReviewTransport::new(python(), limits(), cancel.clone()).unwrap();
        let setter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            cancel.store(true, Ordering::Release);
        });
        // Real worker waits for a request; no fixture mode or test helper involved.
        assert!(transport.output().read(&mut [0]).is_err());
        assert_eq!(transport.cleanup_error(Error::Io), Error::Cancelled);
        setter.join().unwrap();
        let mut transport = ReviewTransport::new(
            python(),
            Timeouts {
                startup: Duration::from_millis(100),
                overall: Duration::from_secs(2),
            },
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        assert!(transport.output().read(&mut [0]).is_err());
        assert_eq!(transport.cleanup_error(Error::Io), Error::Timeout);
    }
    #[test]
    fn fixed_role_count_argument_shape_and_body_caps_fail_closed() {
        use super::{controller::Error, review_worker::Failure};
        for (operation, args, blobs) in [
            (
                Operation::Discovery,
                serde_json::json!({"kind":"assessment"}),
                vec![b"".as_slice(), b"".as_slice()],
            ),
            (Operation::PrepareInitialInputs, args(), vec![]),
        ] {
            assert_eq!(
                review_worker::run(
                    python(),
                    operation,
                    args,
                    &blobs,
                    limits(),
                    Arc::new(AtomicBool::new(false))
                )
                .unwrap_err(),
                Failure::Transport(Error::Input)
            );
        }
        let oversized = vec![0; 16 * 1024 * 1024 + 1];
        assert_eq!(
            review_worker::run(
                python(),
                Operation::PrepareInitialInputs,
                args(),
                &[&oversized],
                limits(),
                Arc::new(AtomicBool::new(false))
            )
            .unwrap_err(),
            Failure::Transport(Error::Input)
        );
    }
}
