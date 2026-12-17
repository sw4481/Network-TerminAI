//! Frozen private FWA1 wire contract, actual codec ID policy; no process/native authority.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
pub mod vault {
    pub use crate::existing_aead as aead;
}
#[expect(
    dead_code,
    reason = "This wire harness borrows the codec without body JSON helpers"
)]
#[path = "../src/firewall_migration/analysis_protocol.rs"]
pub mod analysis_protocol;
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact;
pub mod firewall_migration {
    pub use crate::{analysis_protocol, artifact};
}

#[cfg(test)]
mod tests {
    use super::analysis_protocol::*;
    use serde_json::{json, Value};
    use std::io::{self, Cursor, Read, Write};
    const SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const HELLO: &str = r#"{"attempt":1,"generation":1,"job_id":"job","kind":"hello","payload":{"analysis_inputs":null,"output_slot":{"artifact_id":"output_slot","format":"source_inventory"},"purpose":"discover","source":{"artifact_id":"source_in","byte_length":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}},"process_token":"opaque_process","project_id":"project","sequence":0,"snapshot_id":"snapshot","version":1}"#;
    fn identity() -> Identity {
        Identity {
            project_id: "project".into(),
            snapshot_id: "snapshot".into(),
            job_id: "job".into(),
            process_token: "opaque_process".into(),
            attempt: 1,
            generation: 1,
        }
    }
    fn slot() -> OutputSlot {
        OutputSlot {
            artifact_id: "output_slot".into(),
            format: OutputFormat::SourceInventory,
        }
    }
    fn hello() -> Message {
        Message::Hello(Hello {
            purpose: Purpose::Discover,
            source: ArtifactRef {
                artifact_id: "source_in".into(),
                sha256: SHA.into(),
                byte_length: 3,
            },
            analysis_inputs: None,
            output_slot: slot(),
        })
    }
    fn envelope(kind: &str, sequence: u32, payload: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({"version":1,"kind":kind,"project_id":"project","snapshot_id":"snapshot","job_id":"job","process_token":"opaque_process","attempt":1,"generation":1,"sequence":sequence,"payload":payload})).unwrap()
    }
    fn raw(tag: u8, len: u64, body: &[u8]) -> Vec<u8> {
        let mut b = b"FWA1".to_vec();
        b.push(tag);
        b.extend_from_slice(&len.to_be_bytes());
        b.extend_from_slice(body);
        b
    }
    struct HeaderOnly {
        cursor: Cursor<Vec<u8>>,
        body_reads: usize,
    }
    impl Read for HeaderOnly {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.cursor.position() >= 13 {
                self.body_reads += 1;
                panic!("body requested before header validation");
            }
            self.cursor.read(out)
        }
    }
    struct Partial {
        cursor: Cursor<Vec<u8>>,
        max: usize,
        requested: usize,
    }
    impl Read for Partial {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.requested = self.requested.max(b.len());
            let n = b.len().min(self.max);
            self.cursor.read(&mut b[..n])
        }
    }
    struct PartialWriter {
        bytes: Vec<u8>,
        max: usize,
        requested: usize,
    }
    impl Write for PartialWriter {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.requested = self.requested.max(b.len());
            let n = b.len().min(self.max);
            self.bytes.extend_from_slice(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn frozen_transport_goldens_use_exact_13_byte_big_endian_header() {
        let mut json = Vec::new();
        write_json_frame(&mut json, b"{}").unwrap();
        assert_eq!(hex::encode(&json), "465741314a00000000000000027b7d");
        assert_eq!(
            read_json_frame(&mut Cursor::new(json)).unwrap().as_slice(),
            b"{}"
        );
        let limit = BodyLimit::new(BodyRole::Source, 3).unwrap();
        let mut body = Vec::new();
        write_body(&mut body, limit, b"abc").unwrap();
        assert_eq!(hex::encode(&body), "46574131420000000000000003616263");
        assert_eq!(
            read_body(&mut Cursor::new(body), limit).unwrap().as_slice(),
            b"abc"
        );
    }
    #[test]
    fn phase_limits_and_exact_body_length_are_checked_before_allocation_or_read() {
        for (role, max) in [
            (BodyRole::Source, 268435412),
            (BodyRole::AnalysisInputs, 134217728),
            (BodyRole::Output, 134217728),
        ] {
            assert!(BodyLimit::new(role, max).is_ok());
            assert!(BodyLimit::new(role, max + 1).is_err());
            assert!(BodyLimit::new(role, u64::MAX).is_err());
        }
        assert!(BodyLimit::new(BodyRole::Output, 0).is_err());
        assert!(BodyLimit::new(BodyRole::Source, 0).is_ok());
        for len in [65537, u64::MAX] {
            let mut r = HeaderOnly {
                cursor: Cursor::new(raw(b'J', len, &[])),
                body_reads: 0,
            };
            assert_eq!(read_json_frame(&mut r).unwrap_err(), Error::Limit);
            assert_eq!(r.body_reads, 0);
        }
        let limit = BodyLimit::new(BodyRole::Output, 3).unwrap();
        for len in [0, 2, 4, u64::MAX] {
            let mut r = HeaderOnly {
                cursor: Cursor::new(raw(b'B', len, &[])),
                body_reads: 0,
            };
            assert_eq!(read_body(&mut r, limit).unwrap_err(), Error::Length);
            assert_eq!(r.body_reads, 0);
        }
        let mut out = Vec::new();
        assert!(write_body(&mut out, limit, b"four").is_err());
        assert!(out.is_empty());
        assert!(write_json_frame(&mut out, &vec![b' '; 65537]).is_err());
        assert!(out.is_empty());
    }
    #[test]
    fn invalid_magic_kind_and_wrong_phase_fail_without_body_access() {
        let mut bad = raw(b'J', 5, &[]);
        bad[0] = b'X';
        let mut r = HeaderOnly {
            cursor: Cursor::new(bad),
            body_reads: 0,
        };
        assert_eq!(read_json_frame(&mut r).unwrap_err(), Error::Magic);
        for tag in [b'X', b'B', b'j', 0] {
            let mut r = HeaderOnly {
                cursor: Cursor::new(raw(tag, 3, &[])),
                body_reads: 0,
            };
            assert_eq!(read_json_frame(&mut r).unwrap_err(), Error::Kind);
            assert_eq!(r.body_reads, 0);
        }
        let mut r = HeaderOnly {
            cursor: Cursor::new(raw(b'J', 3, &[])),
            body_reads: 0,
        };
        assert_eq!(
            read_body(&mut r, BodyLimit::new(BodyRole::Source, 3).unwrap()).unwrap_err(),
            Error::Kind
        );
    }
    #[test]
    fn every_truncation_and_extra_eof_byte_rejects_without_resync() {
        let frame = raw(b'J', 2, b"{}");
        for n in 0..frame.len() {
            assert!(read_json_frame(&mut Cursor::new(&frame[..n])).is_err());
        }
        assert!(ensure_eof(&mut Cursor::new([])).is_ok());
        for extra in [b"\n".as_slice(), b"FWA1", b" ", b"\0"] {
            assert_eq!(
                ensure_eof(&mut Cursor::new(extra)).unwrap_err(),
                Error::Trailing
            );
        }
        let frame = raw(b'B', 3, b"abc");
        for n in 0..frame.len() {
            assert!(read_body(
                &mut Cursor::new(&frame[..n]),
                BodyLimit::new(BodyRole::Source, 3).unwrap()
            )
            .is_err());
        }
    }
    #[test]
    fn partial_io_never_requests_more_than_65536_bytes() {
        let data = vec![7; 65536 + 31];
        let spec = BodyLimit::new(BodyRole::AnalysisInputs, data.len() as u64).unwrap();
        let mut w = PartialWriter {
            bytes: Vec::new(),
            max: 7,
            requested: 0,
        };
        write_body(&mut w, spec, &data).unwrap();
        assert!(w.requested <= 65536);
        let mut r = Partial {
            cursor: Cursor::new(w.bytes),
            max: 3,
            requested: 0,
        };
        assert_eq!(read_body(&mut r, spec).unwrap().as_slice(), data);
        assert!(r.requested <= 65536);
    }
    #[test]
    fn frozen_hello_and_all_closed_worker_messages_roundtrip() {
        assert_eq!(HELLO.len(), 421);
        assert_eq!(
            decode_control(HELLO.as_bytes(), &identity(), Expected::Hello).unwrap(),
            hello()
        );
        let mut wire = Vec::new();
        write_json_frame(&mut wire, HELLO.as_bytes()).unwrap();
        assert_eq!(hex::encode(&wire[..13]), "465741314a00000000000001a5");
        let messages = [
            hello(),
            Message::Ready,
            Message::Output(Output {
                artifact_id: "output_slot".into(),
                format: OutputFormat::SourceInventory,
                byte_length: 3,
                sha256: SHA.into(),
            }),
            Message::Completed {
                result_sha256: SHA.into(),
            },
            Message::Error(ErrorCode::InvalidSource),
        ];
        for message in messages {
            let native_slot = slot();
            let expected = match &message {
                Message::Hello(_) => Expected::Hello,
                Message::Ready => Expected::Ready,
                Message::Output(_) | Message::Error(_) => Expected::OutputOrError(&native_slot),
                Message::Completed { .. } => Expected::Completed(SHA),
            };
            let bytes = encode_control(&identity(), &message).unwrap();
            assert_eq!(
                decode_control(&bytes, &identity(), expected).unwrap(),
                message
            );
            let mut wire = Vec::new();
            write_control(&mut wire, &identity(), &message).unwrap();
            assert_eq!(
                read_control(&mut Cursor::new(wire), &identity(), expected).unwrap(),
                message
            );
        }
    }
    #[test]
    fn duplicate_keys_at_any_depth_and_trailing_json_reject() {
        for bytes in [
            HELLO.replace("\"version\":1", "\"version\":1,\"version\":1"),
            HELLO.replace("\"byte_length\":3", "\"byte_length\":3,\"byte_length\":3"),
            HELLO.replace(
                "\"byte_length\":3",
                "\"byte_length\":3,\"byte_leng\\u0074h\":3",
            ),
            format!("{HELLO} {{}}"),
            format!("{HELLO}\0"),
        ] {
            assert!(decode_control(bytes.as_bytes(), &identity(), Expected::Hello).is_err());
        }
        assert!(decode_control(&[0xff], &identity(), Expected::Ready).is_err());
    }
    #[test]
    fn exact_root_properties_reject_aliases_unknown_missing_and_non_objects() {
        let valid: Value = serde_json::from_slice(&envelope("ready", 0, json!({}))).unwrap();
        for key in ["revision_id", "run_id", "gen", "seq", "diagnostic"] {
            let mut v = valid.clone();
            v[key] = json!("not allowed");
            assert!(decode_control(
                &serde_json::to_vec(&v).unwrap(),
                &identity(),
                Expected::Ready
            )
            .is_err());
        }
        for key in valid.as_object().unwrap().keys() {
            let mut v = valid.clone();
            v.as_object_mut().unwrap().remove(key);
            assert!(decode_control(
                &serde_json::to_vec(&v).unwrap(),
                &identity(),
                Expected::Ready
            )
            .is_err());
        }
        for v in [json!([]), json!(null), json!("source"), json!({})] {
            assert!(decode_control(
                &serde_json::to_vec(&v).unwrap(),
                &identity(),
                Expected::Ready
            )
            .is_err());
        }
    }
    #[test]
    fn exact_integers_and_core_ids_reject_bool_float_overflow_and_mismatch() {
        let valid: Value = serde_json::from_slice(&envelope("ready", 0, json!({}))).unwrap();
        for key in ["version", "attempt", "generation", "sequence"] {
            for bad in [
                json!(true),
                json!(false),
                json!(1.0),
                json!(-1),
                json!(2147483648u64),
                Value::Null,
            ] {
                let mut v = valid.clone();
                v[key] = bad;
                assert!(decode_control(
                    &serde_json::to_vec(&v).unwrap(),
                    &identity(),
                    Expected::Ready
                )
                .is_err());
            }
        }
        for key in ["project_id", "snapshot_id", "job_id", "process_token"] {
            for bad in ["other", "a.b", "a/b", "é", "", &"x".repeat(129)] {
                let mut v = valid.clone();
                v[key] = json!(bad);
                assert!(decode_control(
                    &serde_json::to_vec(&v).unwrap(),
                    &identity(),
                    Expected::Ready
                )
                .is_err());
            }
        }
    }
    #[test]
    fn closed_payloads_and_native_slot_hash_phase_checks_reject_mutation_or_replay() {
        assert!(decode_control(
            &envelope("ready", 0, json!({"extra":1})),
            &identity(),
            Expected::Ready
        )
        .is_err());
        for kind in ["progress", "execute", "operation_intent", "cancel", "READY"] {
            assert!(decode_control(
                &envelope(kind, 1, json!({})),
                &identity(),
                Expected::OutputOrError(&slot())
            )
            .is_err());
        }
        let output = json!({"artifact_id":"output_slot","format":"source_inventory","byte_length":3,"sha256":SHA});
        for (field, value) in [
            ("artifact_id", json!("foreign")),
            ("format", json!("source_assessment")),
            ("format", json!("execution_manifest")),
            ("byte_length", json!(0)),
            ("byte_length", json!(134217729u64)),
            ("sha256", json!(SHA.to_uppercase())),
            ("path", json!("/not/allowed")),
        ] {
            let mut v = output.clone();
            v[field] = value;
            assert!(decode_control(
                &envelope("output", 1, v),
                &identity(),
                Expected::OutputOrError(&slot())
            )
            .is_err());
        }
        assert!(decode_control(
            &envelope("output", 2, output.clone()),
            &identity(),
            Expected::OutputOrError(&slot())
        )
        .is_err());
        assert!(
            decode_control(&envelope("output", 1, output), &identity(), Expected::Ready).is_err()
        );
        assert!(decode_control(
            &envelope("ready", 0, json!({})),
            &identity(),
            Expected::OutputOrError(&slot())
        )
        .is_err());
        assert!(decode_control(
            &envelope("completed", 2, json!({"result_sha256":"a".repeat(64)})),
            &identity(),
            Expected::Completed(SHA)
        )
        .is_err());
    }
    #[test]
    fn hello_purpose_references_null_presence_and_output_aliases_are_closed() {
        let valid: Value = serde_json::from_str(HELLO).unwrap();
        for payload in [
            json!({"purpose":"analyze","source":valid["payload"]["source"],"analysis_inputs":null,"output_slot":valid["payload"]["output_slot"]}),
            json!({"purpose":"discover","source":valid["payload"]["source"],"output_slot":valid["payload"]["output_slot"]}),
        ] {
            assert!(
                decode_control(&envelope("hello", 0, payload), &identity(), Expected::Hello)
                    .is_err()
            );
        }
        let mut v = valid.clone();
        v["payload"]["output_slot"]["artifact_id"] = json!("source_in");
        assert!(decode_control(
            &serde_json::to_vec(&v).unwrap(),
            &identity(),
            Expected::Hello
        )
        .is_err());
        let mut v = valid.clone();
        v["payload"]["source"]["byte_length"] = json!(268435413u64);
        assert!(decode_control(
            &serde_json::to_vec(&v).unwrap(),
            &identity(),
            Expected::Hello
        )
        .is_err());
        let mut v = valid;
        v["payload"]["source"]["path"] = json!("forbidden");
        assert!(decode_control(
            &serde_json::to_vec(&v).unwrap(),
            &identity(),
            Expected::Hello
        )
        .is_err());
    }
    #[test]
    fn exact_safe_error_codes_only_and_no_error_after_output_phase() {
        for code in [
            "invalid_protocol",
            "source_hash_mismatch",
            "inputs_hash_mismatch",
            "invalid_source",
            "invalid_analysis_inputs",
            "analysis_failed",
            "output_limit",
        ] {
            assert!(matches!(
                decode_control(
                    &envelope("error", 1, json!({"code":code})),
                    &identity(),
                    Expected::OutputOrError(&slot())
                )
                .unwrap(),
                Message::Error(_)
            ));
        }
        for payload in [
            json!({"code":"private traceback or source"}),
            json!({"code":"analysis_failed","message":"not allowed"}),
        ] {
            assert!(decode_control(
                &envelope("error", 1, payload),
                &identity(),
                Expected::OutputOrError(&slot())
            )
            .is_err());
        }
        assert!(decode_control(
            &envelope("error", 1, json!({"code":"analysis_failed"})),
            &identity(),
            Expected::Completed(SHA)
        )
        .is_err());
    }
    #[test]
    fn valid_analyze_requires_closed_inputs_and_assessment_output() {
        let message = Message::Hello(Hello {
            purpose: Purpose::Analyze,
            source: ArtifactRef {
                artifact_id: "source_in".into(),
                sha256: SHA.into(),
                byte_length: 3,
            },
            analysis_inputs: Some(ArtifactRef {
                artifact_id: "inputs".into(),
                sha256: SHA.into(),
                byte_length: 3,
            }),
            output_slot: OutputSlot {
                artifact_id: "output_slot".into(),
                format: OutputFormat::SourceAssessment,
            },
        });
        let encoded = encode_control(&identity(), &message).unwrap();
        assert_eq!(
            decode_control(&encoded, &identity(), Expected::Hello).unwrap(),
            message
        );
        let mut raw: Value = serde_json::from_slice(&encoded).unwrap();
        raw["payload"]["analysis_inputs"]["byte_length"] = json!(134217729u64);
        assert!(decode_control(
            &serde_json::to_vec(&raw).unwrap(),
            &identity(),
            Expected::Hello
        )
        .is_err());
        let mut raw: Value = serde_json::from_slice(&encoded).unwrap();
        raw["payload"]["output_slot"]["artifact_id"] = json!("inputs");
        assert!(decode_control(
            &serde_json::to_vec(&raw).unwrap(),
            &identity(),
            Expected::Hello
        )
        .is_err());
    }
    #[test]
    fn payload_integers_nesting_and_exact_control_ceiling_fail_closed() {
        for bad in [json!(true), json!(3.0), json!(-1), Value::Null] {
            let mut v: Value = serde_json::from_str(HELLO).unwrap();
            v["payload"]["source"]["byte_length"] = bad;
            assert!(decode_control(
                &serde_json::to_vec(&v).unwrap(),
                &identity(),
                Expected::Hello
            )
            .is_err());
        }
        let valid = envelope("ready", 0, json!({}));
        let mut padded = valid.clone();
        padded.resize(65536, b' ');
        assert_eq!(
            decode_control(&padded, &identity(), Expected::Ready).unwrap(),
            Message::Ready
        );
        padded.push(b' ');
        assert_eq!(
            decode_control(&padded, &identity(), Expected::Ready).unwrap_err(),
            Error::Limit
        );
        let deep = format!("{}0{}", "[".repeat(200), "]".repeat(200));
        assert!(decode_control(deep.as_bytes(), &identity(), Expected::Ready).is_err());
    }
    #[test]
    fn opaque_io_failures_and_zero_writes_never_expose_underlying_text() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("synthetic private diagnostic"))
            }
        }
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Ok(0)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(read_json_frame(&mut Broken).unwrap_err(), Error::Io);
        assert_eq!(write_json_frame(&mut Broken, b"{}").unwrap_err(), Error::Io);
    }
    #[test]
    fn all_errors_are_owned_codes_not_raw_io_source_or_json_diagnostics() {
        for e in [
            Error::Io,
            Error::Truncated,
            Error::Magic,
            Error::Kind,
            Error::Limit,
            Error::Length,
            Error::Control,
            Error::Identity,
            Error::Sequence,
            Error::Trailing,
        ] {
            assert!(e.to_string().starts_with("FW_ANALYSIS_"));
            assert_eq!(format!("{e:?}"), e.to_string());
        }
    }
}
