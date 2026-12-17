//! Also used as the lib target of the isolated offline codec harness.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
pub mod vault {
    pub use crate::existing_aead as aead;
}
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact_codec;
pub mod firewall_migration {
    pub use crate::artifact_codec as artifact;
}

#[cfg(test)]
mod tests {
    use super::firewall_migration::artifact::*;
    use zeroize::Zeroizing;

    fn context() -> Context<'static> {
        Context::new(
            "project-1",
            "snapshot",
            "snapshot-1",
            "artifact-1",
            "source_text",
            1,
        )
        .unwrap()
    }

    #[test]
    fn roundtrip_overhead_and_nonce_freshness() {
        let key = Zeroizing::new([7; 32]);
        for bytes in [b"".as_slice(), b"synthetic configuration"] {
            let a = seal(&key, &context(), bytes).unwrap();
            let b = seal(&key, &context(), bytes).unwrap();
            assert_eq!(a.len(), bytes.len() + 44);
            assert_eq!(&a[..8], b"TFWMIG01");
            assert_eq!(&a[8..16], &(bytes.len() as u64).to_le_bytes());
            assert_ne!(&a[16..28], &b[16..28]);
            let plaintext: Zeroizing<Vec<u8>> = open(&key, &context(), &a).unwrap();
            assert_eq!(plaintext.as_slice(), bytes);
        }
    }

    #[test]
    fn authenticated_context_key_header_and_payload() {
        let key = Zeroizing::new([7; 32]);
        let original = seal(&key, &context(), b"synthetic").unwrap();
        for ctx in [
            Context::new(
                "project-2",
                "snapshot",
                "snapshot-1",
                "artifact-1",
                "source_text",
                1,
            )
            .unwrap(),
            Context::new(
                "project-1",
                "revision",
                "snapshot-1",
                "artifact-1",
                "source_text",
                1,
            )
            .unwrap(),
            Context::new(
                "project-1",
                "snapshot",
                "snapshot-2",
                "artifact-1",
                "source_text",
                1,
            )
            .unwrap(),
            Context::new(
                "project-1",
                "snapshot",
                "snapshot-1",
                "artifact-2",
                "source_text",
                1,
            )
            .unwrap(),
            Context::new(
                "project-1",
                "snapshot",
                "snapshot-1",
                "artifact-1",
                "source_inventory",
                1,
            )
            .unwrap(),
        ] {
            assert_eq!(
                open(&key, &ctx, &original).unwrap_err(),
                Error::Authentication
            );
        }
        assert_eq!(
            open(&Zeroizing::new([8; 32]), &context(), &original).unwrap_err(),
            Error::Authentication
        );
        for index in [0, 7, 8, 15, 16, original.len() - 1] {
            let mut changed = original.clone();
            changed[index] ^= 1;
            assert!(open(&key, &context(), &changed).is_err());
        }
        for n in 0..original.len() {
            assert!(open(&key, &context(), &original[..n]).is_err());
        }
        let mut extra = original.clone();
        extra.push(0);
        assert_eq!(open(&key, &context(), &extra).unwrap_err(), Error::Length);
        // Valid length/header with transplanted AEAD body must still fail auth.
        let mut changed = original.clone();
        changed[8..16].copy_from_slice(&10u64.to_le_bytes());
        changed.push(0);
        assert_eq!(
            open(&key, &context(), &changed).unwrap_err(),
            Error::Authentication
        );
    }

    #[test]
    fn closed_context_and_length_policy_without_large_allocations() {
        for id in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a b",
            "é",
            "a\0b",
            &"x".repeat(129),
        ] {
            assert_eq!(
                Context::new(id, "snapshot", "s", "a", "source_text", 1).unwrap_err(),
                Error::Context
            );
            assert!(Context::new("p", "snapshot", id, "a", "source_text", 1).is_err());
            assert!(Context::new("p", "snapshot", "s", id, "source_text", 1).is_err());
        }
        assert!(Context::new(&"x".repeat(128), "snapshot", "s", "a", "source_text", 1).is_ok());
        for owner in ["", "project", "SNAPSHOT"] {
            assert!(Context::new("p", owner, "s", "a", "source_text", 1).is_err());
        }
        for version in [0, 2, u32::MAX] {
            assert!(Context::new("p", "run", "r", "a", "source_text", version).is_err());
        }
        assert!(Context::new("p", "run", "r", "a", "arbitrary", 1).is_err());
        for (format, cap) in [
            ("source_text", 256 * 1024 * 1024),
            ("conversion_revision", 128 * 1024 * 1024),
            ("execution_manifest", 128 * 1024 * 1024),
            ("source_inventory", 128 * 1024 * 1024),
            ("source_semantics", 128 * 1024 * 1024),
            ("question_options", 65536),
            ("semantic_answers", 128 * 1024 * 1024),
            ("resource_model", 128 * 1024 * 1024),
            ("resource_body", 128 * 1024 * 1024),
            ("capability_evidence", 128 * 1024 * 1024),
            ("precondition_evidence", 128 * 1024 * 1024),
            ("binding_evidence", 128 * 1024 * 1024),
            ("readback_spec", 128 * 1024 * 1024),
            ("scope", 65536),
            ("conversion_review", 65536),
            ("execution_approval", 65536),
            ("worker_message", 65536),
            ("supervisor_command", 65536),
            ("source_snapshot", 65536),
            ("source_item", 65536),
            ("review_question", 65536),
            ("finding", 65536),
            ("dependency_decision", 65536),
            ("reuse_decision", 65536),
        ] {
            let ctx = Context::new("p", "run", "r", "a", format, 1).unwrap();
            assert_eq!(checked_envelope_len(&ctx, cap).unwrap(), cap as usize + 44);
            assert_eq!(
                checked_envelope_len(&ctx, cap + 1).unwrap_err(),
                Error::Size
            );
            assert_eq!(
                checked_envelope_len(&ctx, u64::MAX).unwrap_err(),
                Error::Size
            );
            let mut malicious = b"TFWMIG01".to_vec();
            malicious.extend_from_slice(&(cap + 1).to_le_bytes());
            malicious.extend_from_slice(&[0; 28]);
            assert_eq!(
                open(&Zeroizing::new([0; 32]), &ctx, &malicious).unwrap_err(),
                Error::Size
            );
        }
    }

    #[test]
    fn aad_vector_and_owned_errors() {
        let ctx = Context::new("p", "snapshot", "s", "a", "source_text", 1).unwrap();
        let mut expected = b"terminai/firewall-migration/artifact/v1".to_vec();
        expected.extend_from_slice(&[1, 0, 1, 0, b'p', 8, 0]);
        expected.extend_from_slice(b"snapshot");
        expected.extend_from_slice(&[1, 0, b's', 1, 0, b'a', 11, 0]);
        expected.extend_from_slice(b"source_text");
        expected.extend_from_slice(&[1, 0, 0, 0]);
        expected.extend_from_slice(b"TFWMIG01");
        expected.extend_from_slice(&3u64.to_le_bytes());
        assert_eq!(authenticated_data(&ctx, 3).unwrap(), expected);
        for error in [
            Error::Context,
            Error::Size,
            Error::Length,
            Error::Magic,
            Error::Authentication,
            Error::Encryption,
        ] {
            let display = error.to_string();
            assert!(display.starts_with("FW_ARTIFACT_"));
            assert_eq!(format!("{error:?}"), display);
        }
    }
}
