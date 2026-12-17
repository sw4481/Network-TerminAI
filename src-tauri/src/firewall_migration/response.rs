//! Opaque reply codec only; this module does not authorize invocations.
use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rand_core::{OsRng, RngCore};
use serde::Serialize;
use zeroize::Zeroizing;

const COMMAND: &[u8] = b"firewall_migration_call";
const MAX_PLAINTEXT: usize = 4 * 1024 * 1024;

pub(crate) struct ResponseKey(Zeroizing<[u8; 32]>);
impl ResponseKey {
    pub(crate) fn parse(input: &[u8]) -> Result<Self, ResponseError> {
        let mut key = Zeroizing::new([0; 32]);
        if input.len() != key.len() {
            return Err(ResponseError::InvalidKey);
        }
        key.copy_from_slice(input);
        Ok(Self(key))
    }
}

pub(crate) struct ResponseBinding {
    request_id: String,
    aad: Vec<u8>,
}
impl ResponseBinding {
    pub(crate) fn new(operation: &str, request_id: &str) -> Result<Self, ResponseError> {
        if operation.is_empty()
            || operation.len() > 48
            || !operation
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_')
            || request_id.len() != 32
            || !request_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ResponseError::InvalidBinding);
        }
        let mut aad = b"TFWMIPC\0".to_vec();
        aad.push(1);
        for part in [COMMAND, operation.as_bytes()] {
            aad.extend_from_slice(&(part.len() as u16).to_be_bytes());
            aad.extend_from_slice(part);
        }
        for pair in request_id.as_bytes().chunks_exact(2) {
            let digit = |b: u8| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
            aad.push(digit(pair[0]) * 16 + digit(pair[1]));
        }
        Ok(Self {
            request_id: request_id.into(),
            aad,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SealedReply {
    version: u8,
    request_id: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResponseError {
    InvalidKey,
    InvalidBinding,
    PayloadTooLarge,
    SealFailed,
}
impl ResponseError {
    fn code(self) -> &'static str {
        match self {
            Self::InvalidKey => "invalid_response_key",
            Self::InvalidBinding => "invalid_response_binding",
            Self::PayloadTooLarge => "response_too_large",
            Self::SealFailed => "response_seal_failed",
        }
    }
}
impl std::fmt::Display for ResponseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}
impl std::fmt::Debug for ResponseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for ResponseError {}

fn preflight(len: usize) -> Result<(), ResponseError> {
    if len > MAX_PLAINTEXT {
        Err(ResponseError::PayloadTooLarge)
    } else {
        Ok(())
    }
}

/// Facade handoff: serialize authenticated business JSON first, then seal its bytes.
/// Consumes the key; zeroization does not guarantee erasure of IPC/crypto-library copies.
/// Neither operation syntax nor authenticated encryption proves caller authority.
pub(crate) fn seal_reply(
    key: ResponseKey,
    binding: ResponseBinding,
    plaintext: &[u8],
) -> Result<SealedReply, ResponseError> {
    preflight(plaintext.len())?;
    let mut nonce = [0; 12];
    OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| ResponseError::SealFailed)?;
    encrypt(key, binding, plaintext, nonce)
}

fn encrypt(
    key: ResponseKey,
    binding: ResponseBinding,
    plaintext: &[u8],
    nonce: [u8; 12],
) -> Result<SealedReply, ResponseError> {
    preflight(plaintext.len())?;
    let cipher =
        Aes256Gcm::new_from_slice(key.0.as_ref()).map_err(|_| ResponseError::SealFailed)?;
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &binding.aad,
            },
        )
        .map_err(|_| ResponseError::SealFailed)?;
    Ok(SealedReply {
        version: 1,
        request_id: binding.request_id,
        nonce: STANDARD.encode(nonce),
        ciphertext: STANDARD.encode(ciphertext),
    })
}

#[cfg(test)]
#[allow(
    dead_code,
    reason = "Nonce injection is used by the standalone response harness"
)]
pub(crate) fn seal_with_nonce(
    key: ResponseKey,
    binding: ResponseBinding,
    plaintext: &[u8],
    nonce: [u8; 12],
) -> Result<SealedReply, ResponseError> {
    encrypt(key, binding, plaintext, nonce)
}

#[cfg(test)]
#[allow(
    dead_code,
    reason = "Preflight probe is used by the standalone response harness"
)]
pub(crate) fn test_preflight(len: usize) -> Result<(), ResponseError> {
    preflight(len)
}
#[cfg(test)]
#[allow(
    dead_code,
    reason = "AAD probe is used by the standalone response harness"
)]
pub(crate) fn test_aad(binding: &ResponseBinding) -> &[u8] {
    &binding.aad
}
