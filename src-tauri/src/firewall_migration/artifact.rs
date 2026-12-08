//! Bounded, context-authenticated artifact envelopes. No filesystem or key lookup.
use crate::vault::aead;
use std::fmt;
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"TFWMIG01";
const DOMAIN: &[u8] = b"terminai/firewall-migration/artifact/v1";
const OVERHEAD: u64 = 44;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Context,
    Size,
    Length,
    Magic,
    Authentication,
    Encryption,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Context => "FW_ARTIFACT_CONTEXT",
            Self::Size => "FW_ARTIFACT_SIZE",
            Self::Length => "FW_ARTIFACT_LENGTH",
            Self::Magic => "FW_ARTIFACT_MAGIC",
            Self::Authentication => "FW_ARTIFACT_AUTHENTICATION",
            Self::Encryption => "FW_ARTIFACT_ENCRYPTION",
        })
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}

/// Shared native ID policy matching the frozen wire contract, not authority.
pub(crate) fn validate_id(id: &str) -> Result<(), Error> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(Error::Context);
    }
    Ok(())
}

// Fields stay private: only validated, immutable expected context is accepted.
// This validates syntax, not native metadata ownership or authorization.
pub struct Context<'a> {
    fields: [&'a str; 5],
    format_version: u32,
    cap: u64,
}

impl fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FW_ARTIFACT_CONTEXT")
    }
}

impl<'a> Context<'a> {
    pub fn new(
        project: &'a str,
        owner_kind: &'a str,
        owner_id: &'a str,
        artifact_id: &'a str,
        format: &'a str,
        format_version: u32,
    ) -> Result<Self, Error> {
        for id in [project, owner_id, artifact_id] {
            validate_id(id)?;
        }
        if !matches!(owner_kind, "snapshot" | "revision" | "run") || format_version != 1 {
            return Err(Error::Context);
        }
        let cap = match format {
            "source_text" => 256 * 1024 * 1024,
            "conversion_revision"
            | "execution_manifest"
            | "source_inventory"
            | "source_assessment"
            | "analysis_inputs"
            | "source_semantics"
            | "semantic_answers"
            | "resource_model"
            | "resource_body"
            | "capability_evidence"
            | "precondition_evidence"
            | "binding_evidence"
            | "readback_spec" => 128 * 1024 * 1024,
            "question_options"
            | "scope"
            | "conversion_review"
            | "execution_approval"
            | "worker_message"
            | "analysis_frame"
            | "supervisor_command"
            | "source_snapshot"
            | "source_item"
            | "review_question"
            | "finding"
            | "dependency_decision"
            | "reuse_decision" => 65536,
            _ => return Err(Error::Context),
        };
        Ok(Self {
            fields: [project, owner_kind, owner_id, artifact_id, format],
            format_version,
            cap,
        })
    }
}

pub fn checked_envelope_len(ctx: &Context<'_>, plaintext_len: u64) -> Result<usize, Error> {
    if plaintext_len > ctx.cap {
        return Err(Error::Size);
    }
    plaintext_len
        .checked_add(OVERHEAD)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(Error::Size)
}

fn header(plaintext_len: u64) -> [u8; 16] {
    let mut header = [0; 16];
    header[..8].copy_from_slice(MAGIC);
    header[8..].copy_from_slice(&plaintext_len.to_le_bytes());
    header
}

pub fn authenticated_data(ctx: &Context<'_>, plaintext_len: u64) -> Result<Vec<u8>, Error> {
    checked_envelope_len(ctx, plaintext_len)?;
    let mut aad = DOMAIN.to_vec();
    aad.extend_from_slice(&1u16.to_le_bytes());
    for field in ctx.fields {
        // All fields have a closed bound of at most 128 ASCII bytes.
        aad.extend_from_slice(&(field.len() as u16).to_le_bytes());
        aad.extend_from_slice(field.as_bytes());
    }
    aad.extend_from_slice(&ctx.format_version.to_le_bytes());
    aad.extend_from_slice(&header(plaintext_len));
    Ok(aad)
}

pub fn seal(
    key: &Zeroizing<[u8; 32]>,
    ctx: &Context<'_>,
    plaintext: &[u8],
) -> Result<Vec<u8>, Error> {
    let len = u64::try_from(plaintext.len()).map_err(|_| Error::Size)?;
    let envelope_len = checked_envelope_len(ctx, len)?;
    let aad = authenticated_data(ctx, len)?;
    let encrypted = aead::seal(key, plaintext, &aad).map_err(|_| Error::Encryption)?;
    let mut envelope = Vec::with_capacity(envelope_len);
    envelope.extend_from_slice(&header(len));
    envelope.extend_from_slice(&encrypted);
    Ok(envelope)
}

pub fn open(
    key: &Zeroizing<[u8; 32]>,
    ctx: &Context<'_>,
    envelope: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    if envelope.len() < OVERHEAD as usize {
        return Err(Error::Length);
    }
    if &envelope[..8] != MAGIC {
        return Err(Error::Magic);
    }
    let mut length = [0; 8];
    length.copy_from_slice(&envelope[8..16]);
    let len = u64::from_le_bytes(length);
    if checked_envelope_len(ctx, len)? != envelope.len() {
        return Err(Error::Length);
    }
    let aad = authenticated_data(ctx, len)?;
    aead::open(key, &envelope[16..], &aad).map_err(|_| Error::Authentication)
}
