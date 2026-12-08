//! Admission-only checks; no app, runtime installation, or external source.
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
        controller::{Error, Timeouts},
        review_worker::{self, Failure, Operation},
    };
    use serde_json::json;
    use std::{
        sync::{atomic::AtomicBool, Arc},
        time::Duration,
    };

    fn admission(operation: Operation, args: serde_json::Value, blobs: &[&[u8]]) -> Failure {
        review_worker::run(
            std::env::current_exe().unwrap(),
            operation,
            args,
            blobs,
            Timeouts {
                startup: Duration::from_secs(1),
                overall: Duration::from_secs(1),
            },
            Arc::new(AtomicBool::new(true)), // Admission reaches cancellation, never process spawn.
        )
        .unwrap_err()
    }

    #[test]
    fn only_assessment_roles_admit_128_mib_before_runtime_startup() {
        let assessment = vec![0u8; 128 * 1024 * 1024 + 1];
        let exact = &assessment[..assessment.len() - 1];
        for (operation, args, blobs) in [
            (
                Operation::Assessment,
                json!({"kind":"assessment"}),
                vec![exact, &b""[..]],
            ),
            (
                Operation::EncodeCandidate,
                json!({}),
                vec![&b""[..], exact, &b""[..], &b""[..]],
            ),
        ] {
            assert_eq!(
                admission(operation, args, &blobs),
                Failure::Transport(Error::Cancelled)
            );
        }
        for (operation, args, blobs) in [
            (
                Operation::Assessment,
                json!({"kind":"assessment"}),
                vec![&assessment[..], &b""[..]],
            ),
            (
                Operation::EncodeCandidate,
                json!({}),
                vec![&b""[..], &assessment[..], &b""[..], &b""[..]],
            ),
        ] {
            assert_eq!(
                admission(operation, args, &blobs),
                Failure::Transport(Error::Input)
            );
        }
        let over_blob = &assessment[..16 * 1024 * 1024 + 1];
        for (operation, args, blobs) in [
            (
                Operation::Assessment,
                json!({"kind":"assessment"}),
                vec![&b""[..], over_blob],
            ),
            (
                Operation::EncodeCandidate,
                json!({}),
                vec![over_blob, &b""[..], &b""[..], &b""[..]],
            ),
            (
                Operation::Discovery,
                json!({"kind":"discovery"}),
                vec![&b""[..], over_blob],
            ),
        ] {
            assert_eq!(
                admission(operation, args, &blobs),
                Failure::Transport(Error::Input)
            );
        }
    }
}
