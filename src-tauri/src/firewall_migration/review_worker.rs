//! Native-only FWR1 one-shot private review operations. No publication authority.
use super::controller::{Error, GroupSignal, Timeouts};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};
use zeroize::Zeroizing;

#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 control cap for Unix-only transport")
)]
const CONTROL: usize = 65536;
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 blob cap for Unix-only transport")
)]
const BLOB: usize = 16 * 1024 * 1024;
pub(crate) const ASSESSMENT: usize = 128 * 1024 * 1024;
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 preview cap for Unix-only transport")
)]
const PREVIEW: usize = 2 * 1024 * 1024;
#[derive(Clone, Copy)]
pub enum Operation {
    PrepareInitialInputs,
    Discovery,
    Assessment,
    EncodeCandidate,
    SourceRows,
}
impl Operation {
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "FWR1 name for Unix-only transport")
    )]
    fn name(self) -> &'static str {
        match self {
            Self::PrepareInitialInputs => "prepare_initial_inputs",
            Self::Discovery | Self::Assessment => "project_review",
            Self::EncodeCandidate => "encode_candidate",
            Self::SourceRows => "source_rows",
        }
    }
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "FWR1 roles for Unix-only transport")
    )]
    fn roles(self) -> &'static [(&'static str, usize)] {
        match self {
            Self::PrepareInitialInputs => &[("source", BLOB)],
            Self::Discovery => &[("source", BLOB), ("discovery", BLOB)],
            Self::Assessment => &[("assessment", ASSESSMENT), ("analysis_inputs", BLOB)],
            Self::EncodeCandidate => &[
                ("source", BLOB),
                ("assessment", ASSESSMENT),
                ("analysis_inputs", BLOB),
                ("proposals", 1024 * 1024),
            ],
            Self::SourceRows => &[("source", BLOB), ("analysis_inputs", BLOB)],
        }
    }
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "FWR1 bound for Unix-only transport")
    )]
    fn cap(self) -> usize {
        match self {
            Self::Discovery | Self::Assessment | Self::SourceRows => PREVIEW,
            _ => BLOB,
        }
    }
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "FWR1 arguments for Unix-only transport")
    )]
    fn args(self, args: &Value) -> bool {
        match self {
            Self::PrepareInitialInputs => keys(args, &["context", "selected", "bindUnwrapped"]),
            Self::Discovery => args == &json!({"kind":"discovery"}),
            Self::Assessment => args == &json!({"kind":"assessment"}),
            Self::EncodeCandidate => keys(args, &[]),
            Self::SourceRows => {
                keys(args, &["binding", "category", "offset", "limit", "query"])
                    && keys(
                        &args["binding"],
                        &["sourceSha256", "contextKey", "assessmentDigest"],
                    )
                    && ["sourceSha256", "contextKey", "assessmentDigest"]
                        .iter()
                        .all(|k| digest(&args["binding"][k]).is_some())
                    && matches!(
                        args["category"].as_str(),
                        Some("policies" | "nat" | "objects" | "interfaces" | "routes")
                    )
                    && args["offset"].as_u64().is_some_and(|n| n <= 1_000_000)
                    && args["limit"]
                        .as_u64()
                        .is_some_and(|n| (1..=25).contains(&n))
                    && args["query"]
                        .as_str()
                        .is_some_and(|s| s.chars().count() <= 160)
            }
        }
    }
}
/// Private, fully validated transport bytes. Not schema admission or authority.
pub struct Received {
    pub bytes: Zeroizing<Vec<u8>>,
    pub group_signal: GroupSignal,
}
impl std::fmt::Debug for Received {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FW_REVIEW_PRIVATE_RESULT")
    }
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 keys for Unix-only transport")
)]
fn keys(value: &Value, expected: &[&str]) -> bool {
    value.as_object().is_some_and(|o| {
        o.len() == expected.len() && expected.iter().all(|key| o.contains_key(*key))
    })
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 hashes for Unix-only transport")
)]
fn digest(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 framing for Unix-only transport")
)]
fn write_frame(writer: &mut dyn Write, kind: u8, bytes: &[u8]) -> Result<(), Error> {
    writer
        .write_all(b"FWR1")
        .and_then(|_| writer.write_all(&[kind]))
        .and_then(|_| writer.write_all(&(bytes.len() as u64).to_be_bytes()))
        .and_then(|_| writer.write_all(bytes))
        .and_then(|_| writer.flush())
        .map_err(|_| Error::Io)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 framing for Unix-only transport")
)]
fn read_frame(
    reader: &mut dyn Read,
    kind: u8,
    cap: usize,
    expected: Option<usize>,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut header = [0; 13];
    reader
        .read_exact(&mut header)
        .map_err(|_| Error::Protocol)?;
    let size = u64::from_be_bytes(header[5..].try_into().map_err(|_| Error::Protocol)?);
    if &header[..4] != b"FWR1"
        || header[4] != kind
        || size > cap as u64
        || expected.is_some_and(|n| n as u64 != size)
    {
        return Err(Error::Protocol);
    }
    let mut bytes = Zeroizing::new(vec![0; size as usize]);
    reader.read_exact(&mut bytes).map_err(|_| Error::Protocol)?;
    Ok(bytes)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 control for Unix-only transport")
)]
fn control(reader: &mut dyn Read) -> Result<Value, Error> {
    let bytes = read_frame(reader, b'J', CONTROL, None)?;
    super::analysis_protocol::strict_body_json(&bytes).map_err(|_| Error::Protocol)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWR1 correlation for Unix-only transport")
)]
fn correlated(value: &Value, operation: Operation, id: &str) -> bool {
    value["version"].as_u64() == Some(1)
        && value["operation"] == operation.name()
        && value["requestId"] == id
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerError {
    #[cfg_attr(windows, allow(dead_code, reason = "FWR1 error from Unix-only worker"))]
    InvalidRequest,
    #[cfg_attr(windows, allow(dead_code, reason = "FWR1 error from Unix-only worker"))]
    OperationUnavailable,
    #[cfg_attr(windows, allow(dead_code, reason = "FWR1 error from Unix-only worker"))]
    PreviewUnavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Transport(Error),
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Failure from Unix-only review worker")
    )]
    Worker(WorkerError),
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(error) => std::fmt::Display::fmt(error, f),
            Self::Worker(WorkerError::InvalidRequest) => f.write_str("FW_REVIEW_INVALID_REQUEST"),
            Self::Worker(WorkerError::OperationUnavailable) => {
                f.write_str("FW_REVIEW_OPERATION_UNAVAILABLE")
            }
            Self::Worker(WorkerError::PreviewUnavailable) => {
                f.write_str("FW_REVIEW_PREVIEW_UNAVAILABLE")
            }
        }
    }
}
impl std::error::Error for Failure {}
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Transport(error)
    }
}

/// Native callers supply an attested RuntimePython venv path; never IPC paths.
/// No source IDs, fake artifacts or v1 Hello-purpose reuse. A request ID correlates
/// pipes only and confers no authorization. Registration is deliberately separate.
#[cfg(unix)]
pub fn run(
    python: PathBuf,
    operation: Operation,
    args: Value,
    blobs: &[&[u8]],
    timeouts: Timeouts,
    cancel: Arc<AtomicBool>,
) -> Result<Received, Failure> {
    use super::controller::ReviewTransport;
    if !operation.args(&args)
        || blobs.len() != operation.roles().len()
        || blobs
            .iter()
            .zip(operation.roles())
            .any(|(b, (_, cap))| b.len() > *cap)
    {
        return Err(Error::Input.into());
    }
    let mut transport = ReviewTransport::new(python, timeouts, cancel)?;
    let mut worker_error = None;
    let result = (|| {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let refs: Vec<_> = operation
            .roles()
            .iter()
            .zip(blobs)
            .map(|((role, _), bytes)| {
                Ok(json!({"role":role,"byteLength":bytes.len(),"sha256":transport.hash(bytes)?}))
            })
            .collect::<Result<_, Error>>()?;
        let request = Zeroizing::new(serde_json::to_vec(&json!({"version":1,"operation":operation.name(),"requestId":id,"args":args,"blobRefs":refs})).map_err(|_| Error::Input)?);
        if request.len() > CONTROL {
            return Err(Error::Input);
        }
        write_frame(transport.input()?, b'J', &request)?;
        let ready = control(transport.output())?;
        if !keys(&ready, &["version", "operation", "requestId", "ready"])
            || !correlated(&ready, operation, &id)
            || ready["ready"] != true
        {
            return Err(Error::Protocol);
        }
        transport.ready()?;
        for bytes in blobs {
            write_frame(transport.input()?, b'B', bytes)?;
        }
        transport.close_input();
        let response = control(transport.output())?;
        if !correlated(&response, operation, &id) {
            return Err(Error::Protocol);
        }
        if keys(&response, &["version", "operation", "requestId", "error"]) {
            if !matches!(
                response["error"].as_str(),
                Some("invalid_request" | "operation_unavailable" | "preview_unavailable")
            ) {
                return Err(Error::Protocol);
            }
            transport.finish(false)?;
            worker_error = Some(match response["error"].as_str() {
                Some("preview_unavailable") => WorkerError::PreviewUnavailable,
                Some("invalid_request") => WorkerError::InvalidRequest,
                _ => WorkerError::OperationUnavailable,
            });
            return Err(Error::Input);
        }
        if !keys(&response, &["version", "operation", "requestId", "output"])
            || !keys(&response["output"], &["byteLength", "sha256"])
        {
            return Err(Error::Protocol);
        }
        let length = response["output"]["byteLength"]
            .as_u64()
            .filter(|n| *n <= operation.cap() as u64)
            .ok_or(Error::Protocol)? as usize;
        let hash = digest(&response["output"]["sha256"]).ok_or(Error::Protocol)?;
        let bytes = read_frame(transport.output(), b'B', operation.cap(), Some(length))?;
        if transport.hash(&bytes)? != hash {
            return Err(Error::Protocol);
        }
        let group_signal = transport.finish(true)?;
        Ok(Received {
            bytes,
            group_signal,
        })
    })();
    result.map_err(|error| {
        let cleaned = transport.cleanup_error(error);
        if cleaned == error {
            worker_error
                .map(Failure::Worker)
                .unwrap_or(Failure::Transport(cleaned))
        } else {
            Failure::Transport(cleaned)
        }
    })
}
#[cfg(not(unix))]
pub fn run(
    _: PathBuf,
    _: Operation,
    _: Value,
    _: &[&[u8]],
    _: Timeouts,
    _: Arc<AtomicBool>,
) -> Result<Received, Failure> {
    Err(Error::Unsupported.into())
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn headers_are_checked_before_any_body_read_or_allocation() {
        for (tag, kind, length, cap, expected) in [
            (b"FWR1J", b'J', 65537, CONTROL, None),
            (b"FWA1J", b'J', 0, CONTROL, None),
            (b"FWR1B", b'J', 0, CONTROL, None),
            (b"FWR1B", b'B', BLOB as u64 + 1, BLOB, None),
            (b"FWR1B", b'B', 2, BLOB, Some(1)),
            (b"FWR1B", b'B', u64::MAX, BLOB, None),
        ] {
            let mut bytes = tag.to_vec();
            bytes.extend(length.to_be_bytes());
            bytes.push(99);
            let mut reader = Cursor::new(bytes);
            assert!(matches!(
                read_frame(&mut reader, kind, cap, expected),
                Err(Error::Protocol)
            ));
            assert_eq!(reader.position(), 13);
        }
    }
    #[test]
    fn control_rejects_duplicate_keys_and_wrong_typed_correlations() {
        let mut bytes = Vec::new();
        write_frame(&mut bytes, b'J', br#"{"version":1,"version":1}"#).unwrap();
        assert!(matches!(
            control(&mut Cursor::new(bytes)),
            Err(Error::Protocol)
        ));
        for value in [
            json!({"version":true,"operation":"project_review","requestId":"abc"}),
            json!({"version":1.0,"operation":"project_review","requestId":"abc"}),
            json!({"version":1,"operation":"analyze","requestId":"abc"}),
            json!({"version":1,"operation":"project_review","requestId":"stale"}),
        ] {
            assert!(!correlated(&value, Operation::Assessment, "abc"));
        }
        assert!(digest(&json!("A".repeat(64))).is_none());
    }
}
