//! Private FWA1 framing/types only, not process, body or execution authority.
use crate::firewall_migration::artifact;
use serde::{
    de::{self, MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::{Map, Number, Value};
use std::{
    fmt,
    io::{self, Read, Write},
};
use zeroize::Zeroizing;
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 limit for Unix-only transport")
)]
const CONTROL: usize = 65536;
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 counter for Unix-only transport")
)]
const MAX_COUNTER: u32 = i32::MAX as u32;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    #[cfg_attr(windows, allow(dead_code, reason = "FWA1 Unix-only transport error"))]
    Io,
    #[cfg_attr(windows, allow(dead_code, reason = "FWA1 Unix-only transport error"))]
    Truncated,
    #[cfg_attr(windows, allow(dead_code, reason = "FWA1 Unix-only transport error"))]
    Magic,
    #[cfg_attr(windows, allow(dead_code, reason = "FWA1 Unix-only transport error"))]
    Kind,
    Limit,
    #[cfg_attr(windows, allow(dead_code, reason = "FWA1 Unix-only transport error"))]
    Length,
    Control,
    #[cfg_attr(windows, allow(dead_code, reason = "FWA1 Unix-only transport error"))]
    Identity,
    #[cfg_attr(windows, allow(dead_code, reason = "FWA1 Unix-only transport error"))]
    Sequence,
    #[cfg_attr(windows, allow(dead_code, reason = "FWA1 Unix-only transport error"))]
    Trailing,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Io => "FW_ANALYSIS_IO",
            Self::Truncated => "FW_ANALYSIS_TRUNCATED",
            Self::Magic => "FW_ANALYSIS_MAGIC",
            Self::Kind => "FW_ANALYSIS_KIND",
            Self::Limit => "FW_ANALYSIS_LIMIT",
            Self::Length => "FW_ANALYSIS_LENGTH",
            Self::Control => "FW_ANALYSIS_CONTROL",
            Self::Identity => "FW_ANALYSIS_IDENTITY",
            Self::Sequence => "FW_ANALYSIS_SEQUENCE",
            Self::Trailing => "FW_ANALYSIS_TRAILING",
        })
    }
}
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;
#[derive(Clone, Copy)]
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 roles for Unix-only transport")
)]
pub enum BodyRole {
    Source,
    AnalysisInputs,
    Output,
}
#[derive(Clone, Copy)]
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 body bound for Unix-only transport")
)]
pub struct BodyLimit {
    length: usize,
}
impl BodyLimit {
    /// Phase chosen by native code, never by an untrusted record marker/role.
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "FWA1 bound for Unix-only transport")
    )]
    pub fn new(role: BodyRole, n: u64) -> Result<Self> {
        let cap = match role {
            BodyRole::Source => 268435412,
            BodyRole::AnalysisInputs | BodyRole::Output => 134217728,
        };
        if n > cap {
            return Err(Error::Limit);
        }
        if matches!(role, BodyRole::Output) && n == 0 {
            return Err(Error::Length);
        }
        Ok(Self {
            length: usize::try_from(n).map_err(|_| Error::Limit)?,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub project_id: String,
    pub snapshot_id: String,
    pub job_id: String,
    pub process_token: String,
    pub attempt: u32,
    pub generation: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Discover,
    Analyze,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    SourceInventory,
    SourceAssessment,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRef {
    pub artifact_id: String,
    pub sha256: String,
    pub byte_length: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSlot {
    pub artifact_id: String,
    pub format: OutputFormat,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    pub purpose: Purpose,
    pub source: ArtifactRef,
    pub analysis_inputs: Option<ArtifactRef>,
    pub output_slot: OutputSlot,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    pub artifact_id: String,
    pub format: OutputFormat,
    pub byte_length: u64,
    pub sha256: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidProtocol,
    SourceHashMismatch,
    InputsHashMismatch,
    InvalidSource,
    InvalidAnalysisInputs,
    AnalysisFailed,
    OutputLimit,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 messages for Unix-only transport")
)]
pub enum Message {
    Hello(Hello),
    Ready,
    Output(Output),
    Completed { result_sha256: String },
    Error(ErrorCode),
}
#[derive(Clone, Copy)]
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 phases for Unix-only transport")
)]
pub enum Expected<'a> {
    #[allow(
        dead_code,
        reason = "Retained for protocol hello validation in the standalone worker harness"
    )]
    Hello,
    Ready,
    OutputOrError(&'a OutputSlot),
    Completed(&'a str),
}
#[cfg_attr(windows, allow(dead_code, reason = "FWA1 I/O for Unix-only transport"))]
fn io_error(e: io::Error) -> Error {
    if e.kind() == io::ErrorKind::UnexpectedEof {
        Error::Truncated
    } else {
        Error::Io
    }
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 framing for Unix-only transport")
)]
fn read_record<R: Read>(r: &mut R, tag: u8, body: Option<BodyLimit>) -> Result<Zeroizing<Vec<u8>>> {
    let mut header = [0; 13];
    r.read_exact(&mut header).map_err(io_error)?;
    if &header[..4] != b"FWA1" {
        return Err(Error::Magic);
    }
    if header[4] != tag {
        return Err(Error::Kind);
    }
    let mut raw = [0; 8];
    raw.copy_from_slice(&header[5..]);
    let n = u64::from_be_bytes(raw);
    let length = if let Some(body) = body {
        if n != body.length as u64 {
            return Err(Error::Length);
        }
        body.length
    } else {
        if n > CONTROL as u64 {
            return Err(Error::Limit);
        }
        usize::try_from(n).map_err(|_| Error::Limit)?
    };
    // All marker/phase/length checks precede allocation and any body read.
    let mut bytes = Zeroizing::new(Vec::new());
    bytes.try_reserve_exact(length).map_err(|_| Error::Limit)?;
    bytes.resize(length, 0);
    for chunk in bytes.chunks_mut(CONTROL) {
        r.read_exact(chunk).map_err(io_error)?;
    }
    Ok(bytes)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 framing for Unix-only transport")
)]
fn write_record<W: Write>(w: &mut W, tag: u8, bytes: &[u8]) -> Result<()> {
    let mut header = [0; 13];
    header[..4].copy_from_slice(b"FWA1");
    header[4] = tag;
    header[5..].copy_from_slice(
        &u64::try_from(bytes.len())
            .map_err(|_| Error::Limit)?
            .to_be_bytes(),
    );
    w.write_all(&header).map_err(io_error)?;
    for chunk in bytes.chunks(CONTROL) {
        w.write_all(chunk).map_err(io_error)?;
    }
    w.flush().map_err(io_error)
}
/// Transport-only JSON frame. `{}` golden is not a valid control envelope.
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 JSON for Unix-only transport")
)]
pub fn read_json_frame<R: Read>(r: &mut R) -> Result<Zeroizing<Vec<u8>>> {
    read_record(r, b'J', None)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 JSON for Unix-only transport")
)]
pub fn write_json_frame<W: Write>(w: &mut W, b: &[u8]) -> Result<()> {
    if b.len() > CONTROL {
        return Err(Error::Limit);
    }
    write_record(w, b'J', b)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 bodies for Unix-only transport")
)]
pub fn read_body<R: Read>(r: &mut R, spec: BodyLimit) -> Result<Zeroizing<Vec<u8>>> {
    read_record(r, b'B', Some(spec))
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 bodies for Unix-only transport")
)]
pub fn write_body<W: Write>(w: &mut W, spec: BodyLimit, b: &[u8]) -> Result<()> {
    if b.len() != spec.length {
        return Err(Error::Length);
    }
    write_record(w, b'B', b)
}
#[cfg_attr(windows, allow(dead_code, reason = "FWA1 EOF for Unix-only transport"))]
pub fn ensure_eof<R: Read>(r: &mut R) -> Result<()> {
    let mut byte = [0];
    loop {
        match r.read(&mut byte) {
            Ok(0) => return Ok(()),
            Ok(_) => return Err(Error::Trailing),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_error(e)),
        }
    }
}
#[cfg_attr(windows, allow(dead_code, reason = "FWA1 IDs for Unix-only transport"))]
fn id(s: &str) -> Result<()> {
    artifact::validate_id(s).map_err(|_| Error::Control)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 hashes for Unix-only transport")
)]
fn hash(s: &str) -> Result<()> {
    if s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(Error::Control)
    }
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 identity for Unix-only transport")
)]
fn identity(i: &Identity) -> Result<()> {
    for v in [&i.project_id, &i.snapshot_id, &i.job_id, &i.process_token] {
        id(v)?;
    }
    if !(1..=MAX_COUNTER).contains(&i.attempt) || !(1..=MAX_COUNTER).contains(&i.generation) {
        return Err(Error::Control);
    }
    Ok(())
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 references for Unix-only transport")
)]
fn reference(r: &ArtifactRef, role: BodyRole) -> Result<()> {
    id(&r.artifact_id)?;
    hash(&r.sha256)?;
    BodyLimit::new(role, r.byte_length)?;
    Ok(())
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 validation for Unix-only transport")
)]
fn validate_message(m: &Message) -> Result<()> {
    match m {
        Message::Hello(h) => {
            reference(&h.source, BodyRole::Source)?;
            id(&h.output_slot.artifact_id)?;
            if h.output_slot.artifact_id == h.source.artifact_id {
                return Err(Error::Control);
            }
            match (h.purpose, &h.analysis_inputs, h.output_slot.format) {
                (Purpose::Discover, None, OutputFormat::SourceInventory) => (),
                (Purpose::Analyze, Some(input), OutputFormat::SourceAssessment) => {
                    reference(input, BodyRole::AnalysisInputs)?;
                    if h.output_slot.artifact_id == input.artifact_id {
                        return Err(Error::Control);
                    }
                }
                _ => return Err(Error::Control),
            }
        }
        Message::Output(o) => {
            id(&o.artifact_id)?;
            hash(&o.sha256)?;
            BodyLimit::new(BodyRole::Output, o.byte_length)?;
        }
        Message::Completed { result_sha256 } => hash(result_sha256)?,
        Message::Ready | Message::Error(_) => (),
    }
    Ok(())
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 sequence for Unix-only transport")
)]
fn kind_sequence(m: &Message) -> (&'static str, u32) {
    match m {
        Message::Hello(_) => ("hello", 0),
        Message::Ready => ("ready", 0),
        Message::Output(_) => ("output", 1),
        Message::Completed { .. } => ("completed", 2),
        Message::Error(_) => ("error", 1),
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 envelope for Unix-only transport")
)]
struct Envelope {
    version: u32,
    kind: String,
    project_id: String,
    snapshot_id: String,
    job_id: String,
    process_token: String,
    attempt: u32,
    generation: u32,
    sequence: u32,
    payload: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 ready payload for Unix-only transport")
)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 completion for Unix-only transport")
)]
struct Completed {
    result_sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 failure for Unix-only transport")
)]
struct Failure {
    code: ErrorCode,
}

// serde_json::Value normally overwrites duplicate keys. This bounded control-only
// visitor rejects duplicates at EVERY depth, including escaped-equivalent names.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Value;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("strict JSON")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Value, E> {
                Ok(Value::Bool(v))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Value, E> {
                Ok(Value::Number(v.into()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Value, E> {
                Ok(Value::Number(v.into()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Value, E> {
                Number::from_f64(v)
                    .map(Value::Number)
                    .ok_or_else(|| E::custom("invalid number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Value, E> {
                Ok(Value::String(v.into()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Value, E> {
                Ok(Value::String(v))
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<Value, E> {
                Ok(Value::Null)
            }
            fn visit_none<E: de::Error>(self) -> std::result::Result<Value, E> {
                Ok(Value::Null)
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Value, A::Error> {
                let mut values = Vec::new();
                while let Some(Unique(v)) = a.next_element()? {
                    values.push(v);
                }
                Ok(Value::Array(values))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Value, A::Error> {
                let mut values = Map::new();
                while let Some(k) = a.next_key::<String>()? {
                    if values.contains_key(&k) {
                        return Err(de::Error::custom("duplicate key"));
                    }
                    let Unique(v) = a.next_value()?;
                    values.insert(k, v);
                }
                Ok(Value::Object(values))
            }
        }
        d.deserialize_any(V).map(Unique)
    }
}
/// Body-only strict JSON reuse; control entry points and their bounds are unchanged.
pub(super) fn strict_body_json(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > 134217728 {
        return Err(Error::Limit);
    }
    // Preflight without allocation, ignoring brackets inside escaped JSON strings.
    // 33 containers permit an empty container at value depth 32 (root depth 0).
    let (mut containers, mut quoted, mut escaped) = (0usize, false, false);
    for &b in bytes {
        if quoted {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                quoted = false;
            }
        } else {
            match b {
                b'"' => quoted = true,
                b'[' | b'{' => {
                    containers += 1;
                    if containers > 33 {
                        return Err(Error::Control);
                    }
                }
                b']' | b'}' => containers = containers.checked_sub(1).ok_or(Error::Control)?,
                _ => (),
            }
        }
    }
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let Unique(v) = Unique::deserialize(&mut d).map_err(|_| Error::Control)?;
    d.end().map_err(|_| Error::Control)?;
    fn depth(v: &Value, n: usize) -> bool {
        n <= 32
            && match v {
                Value::Array(a) => a.iter().all(|v| depth(v, n + 1)),
                Value::Object(o) => o.values().all(|v| depth(v, n + 1)),
                _ => true,
            }
    }
    if !v.is_object() || !depth(&v, 0) {
        return Err(Error::Control);
    }
    Ok(v)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 payload for Unix-only transport")
)]
fn payload<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| Error::Control)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 encoding for Unix-only transport")
)]
pub fn encode_control(i: &Identity, m: &Message) -> Result<Vec<u8>> {
    // All strings/scalars are bounded before serialization; no body is serialized here.
    identity(i)?;
    validate_message(m)?;
    let (kind, sequence) = kind_sequence(m);
    let p = match m {
        Message::Hello(h) => serde_json::to_value(h),
        Message::Ready => Ok(serde_json::json!({})),
        Message::Output(o) => serde_json::to_value(o),
        Message::Completed { result_sha256 } => {
            Ok(serde_json::json!({"result_sha256":result_sha256}))
        }
        Message::Error(code) => Ok(serde_json::json!({"code":code})),
    }
    .map_err(|_| Error::Control)?;
    let e = Envelope {
        version: 1,
        kind: kind.into(),
        project_id: i.project_id.clone(),
        snapshot_id: i.snapshot_id.clone(),
        job_id: i.job_id.clone(),
        process_token: i.process_token.clone(),
        attempt: i.attempt,
        generation: i.generation,
        sequence,
        payload: p,
    };
    let bytes = serde_json::to_vec(&e).map_err(|_| Error::Control)?;
    if bytes.len() > CONTROL {
        return Err(Error::Limit);
    }
    Ok(bytes)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 decoding for Unix-only transport")
)]
pub fn decode_control(
    bytes: &[u8],
    expected_identity: &Identity,
    expected: Expected<'_>,
) -> Result<Message> {
    if bytes.len() > CONTROL {
        return Err(Error::Limit);
    }
    identity(expected_identity)?;
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let Unique(v) = Unique::deserialize(&mut d).map_err(|_| Error::Control)?;
    d.end().map_err(|_| Error::Control)?;
    let e: Envelope = payload(v)?;
    if e.version != 1 {
        return Err(Error::Control);
    }
    let i = Identity {
        project_id: e.project_id,
        snapshot_id: e.snapshot_id,
        job_id: e.job_id,
        process_token: e.process_token,
        attempt: e.attempt,
        generation: e.generation,
    };
    identity(&i)?;
    if &i != expected_identity {
        return Err(Error::Identity);
    }
    let message = match e.kind.as_str() {
        "hello" => {
            // Option<T> alone would accept a missing field; null is REQUIRED explicitly.
            if !e
                .payload
                .as_object()
                .is_some_and(|p| p.contains_key("analysis_inputs"))
            {
                return Err(Error::Control);
            }
            Message::Hello(payload(e.payload)?)
        }
        "ready" => {
            let _: Empty = payload(e.payload)?;
            Message::Ready
        }
        "output" => Message::Output(payload(e.payload)?),
        "completed" => Message::Completed {
            result_sha256: payload::<Completed>(e.payload)?.result_sha256,
        },
        "error" => Message::Error(payload::<Failure>(e.payload)?.code),
        _ => return Err(Error::Control),
    };
    validate_message(&message)?;
    if e.sequence != kind_sequence(&message).1 {
        return Err(Error::Sequence);
    }
    match (expected, &message) {
        (Expected::Hello, Message::Hello(_)) | (Expected::Ready, Message::Ready) => (),
        (Expected::OutputOrError(slot), Message::Output(o)) => {
            id(&slot.artifact_id)?;
            if o.artifact_id != slot.artifact_id || o.format != slot.format {
                return Err(Error::Identity);
            }
        }
        (Expected::OutputOrError(_), Message::Error(_)) => (),
        (Expected::Completed(expected), Message::Completed { result_sha256 }) => {
            hash(expected)?;
            if result_sha256 != expected {
                return Err(Error::Identity);
            }
        }
        _ => return Err(Error::Kind),
    }
    Ok(message)
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "FWA1 control for Unix-only transport")
)]
pub fn read_control<R: Read>(r: &mut R, i: &Identity, e: Expected<'_>) -> Result<Message> {
    decode_control(&read_json_frame(r)?, i, e)
}
#[cfg(test)]
#[allow(
    dead_code,
    reason = "Control writer is exercised by the standalone protocol harness"
)]
pub fn write_control<W: Write>(w: &mut W, i: &Identity, m: &Message) -> Result<()> {
    write_json_frame(w, &encode_control(i, m)?)
}
