//! Bounded local PCM transcription. Call ONLY in an isolated, supervisor-owned native
//! child: Whisper is native code; this module provides no sandbox or hard deadline.
//! No paths, downloads, subprocesses, microphone capture or application state.
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub const MODEL_SHA256: &str = "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002";
pub const MODEL_BYTES: u64 = 147_964_211;
pub const EXTRACTOR_VERSION: &str =
    "whisper-base-en-pcm16-16k-v1:a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002";
pub const MAX_DURATION_MS: u64 = 600_000;
const MAX_SAMPLES: usize = 16_000 * 600;
const MAX_FILE_BYTES: u64 = (MAX_SAMPLES * 2 + 1024 * 1024) as u64;
const MAX_CHUNKS: usize = 1024;
const MAX_SEGMENTS: usize = 10_000;
const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioError {
    File,
    Limit,
    Hash,
    Format,
    Silence,
    Model,
    Inference,
    Transcript,
}
impl AudioError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Limit => "limit",
            Self::Hash => "hash",
            Self::Format => "format",
            Self::Silence => "empty",
            Self::Model => "assets",
            Self::Inference => "transcription",
            Self::Transcript => "structure",
        }
    }
    pub fn message(&self) -> &'static str {
        match self {
            Self::File => "Audio input must be a readable finite regular file",
            Self::Limit => "Audio exceeds the bounded ten-minute PCM input limits",
            Self::Hash => "Audio snapshot hash mismatch",
            Self::Format => "Expected unambiguous RIFF/WAVE PCM16 mono 16000 Hz",
            Self::Silence => "Audio contains only digital silence",
            Self::Model => "Verified local Whisper base.en model is required",
            Self::Inference => "Local transcription failed",
            Self::Transcript => "No valid bounded timestamped speech transcript",
        }
    }
}
impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}
impl std::error::Error for AudioError {}

pub struct PcmAudio {
    samples: Vec<f32>,
    duration_ms: u64,
}
impl PcmAudio {
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedTranscript {
    pub duration_ms: u64,
    pub segments: Vec<TimedSegment>,
    pub model_sha256: &'static str,
    pub extractor_version: &'static str,
}

fn finite_bytes(mut file: File, limit: u64) -> Result<Vec<u8>, AudioError> {
    let metadata = file.metadata().map_err(|_| AudioError::File)?;
    if !metadata.is_file() {
        return Err(AudioError::File);
    }
    if metadata.len() == 0 || metadata.len() > limit {
        return Err(AudioError::Limit);
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| AudioError::File)?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AudioError::File)?;
    if bytes.len() as u64 != metadata.len() || bytes.len() as u64 > limit {
        return Err(AudioError::Limit);
    }
    Ok(bytes)
}
fn u32le(bytes: &[u8]) -> usize {
    u32::from_le_bytes(bytes.try_into().expect("fixed validated slice")) as usize
}

/// Validates a supervisor-owned immutable snapshot before model loading. Unknown
/// RIFF chunks are inert bounded bytes, never references to other files.
/// ponytail: only PCM16 mono16k and ten minutes; add a separately isolated decoder
/// when another concrete input format has a verified trust boundary.
pub fn read_wav(input: File, expected_sha256: &str) -> Result<PcmAudio, AudioError> {
    let bytes = finite_bytes(input, MAX_FILE_BYTES)?;
    if expected_sha256.len() != 64
        || !expected_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || format!("{:x}", Sha256::digest(&bytes)) != expected_sha256
    {
        return Err(AudioError::Hash);
    }
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AudioError::Format);
    }
    if u32le(&bytes[4..8]).checked_add(8) != Some(bytes.len()) {
        return Err(AudioError::Format);
    }
    let mut position = 12usize;
    let mut fmt_seen = false;
    let mut data = None;
    let mut chunks = 0;
    while position < bytes.len() {
        chunks += 1;
        if chunks > MAX_CHUNKS {
            return Err(AudioError::Limit);
        }
        let header_end = position.checked_add(8).ok_or(AudioError::Format)?;
        if header_end > bytes.len() {
            return Err(AudioError::Format);
        }
        let size = u32le(&bytes[position + 4..header_end]);
        let end = header_end.checked_add(size).ok_or(AudioError::Format)?;
        let padded_end = end.checked_add(size % 2).ok_or(AudioError::Format)?;
        if padded_end > bytes.len() {
            return Err(AudioError::Format);
        }
        match &bytes[position..position + 4] {
            b"fmt " => {
                // A PCM WAVEFORMATEX may have exactly a zero-length extension.
                if fmt_seen || data.is_some() || !matches!(size, 16 | 18) {
                    return Err(AudioError::Format);
                }
                let fmt = &bytes[header_end..end];
                if fmt[..2] != [1, 0]
                    || fmt[2..4] != [1, 0]
                    || u32le(&fmt[4..8]) != 16_000
                    || u32le(&fmt[8..12]) != 32_000
                    || fmt[12..14] != [2, 0]
                    || fmt[14..16] != [16, 0]
                    || (size == 18 && fmt[16..18] != [0, 0])
                {
                    return Err(AudioError::Format);
                }
                fmt_seen = true;
            }
            b"data" => {
                if !fmt_seen || data.is_some() || size == 0 || !size.is_multiple_of(2) {
                    return Err(AudioError::Format);
                }
                if size / 2 > MAX_SAMPLES {
                    return Err(AudioError::Limit);
                }
                data = Some(&bytes[header_end..end]);
            }
            _ => {}
        }
        position = padded_end;
    }
    let data = data.ok_or(AudioError::Format)?;
    let samples: Vec<f32> = data
        .chunks_exact(2)
        .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32768.0)
        .collect();
    if samples.iter().all(|&s| s == 0.0) {
        return Err(AudioError::Silence);
    }
    let duration_ms = (samples.len() as u64 * 1000).div_ceil(16_000);
    Ok(PcmAudio {
        samples,
        duration_ms,
    })
}

/// Also usable at the parent output boundary. Segment ranges may share endpoints,
/// but neither their starts nor ends may go backwards. Zero is a valid start.
pub fn validate_segments(duration_ms: u64, segments: &[TimedSegment]) -> Result<(), AudioError> {
    if duration_ms == 0
        || duration_ms > MAX_DURATION_MS
        || segments.is_empty()
        || segments.len() > MAX_SEGMENTS
    {
        return Err(AudioError::Transcript);
    }
    let mut previous = (0, 0);
    let mut total = 0usize;
    for segment in segments {
        total = total
            .checked_add(segment.text.len())
            .ok_or(AudioError::Transcript)?;
        if segment.start_ms >= segment.end_ms
            || segment.end_ms > duration_ms
            || segment.start_ms < previous.0
            || segment.end_ms < previous.1
            || segment.text.len() > 32 * 1024
            || total > MAX_TEXT_BYTES
            || !segment.text.chars().any(char::is_alphanumeric)
            || segment
                .text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(AudioError::Transcript);
        }
        previous = (segment.start_ms, segment.end_ms);
    }
    Ok(())
}

/// Child-only native inference. Hashes the exact model bytes used (no path reopen).
/// English base.en is deliberate; no download/fallback or duration truncation.
pub fn transcribe_wav(
    input: File,
    expected_sha256: &str,
    model: File,
) -> Result<TimedTranscript, AudioError> {
    let audio = read_wav(input, expected_sha256)?;
    let model = finite_bytes(model, MODEL_BYTES).map_err(|_| AudioError::Model)?;
    if model.len() as u64 != MODEL_BYTES || format!("{:x}", Sha256::digest(&model)) != MODEL_SHA256
    {
        return Err(AudioError::Model);
    }
    // Process-global logging hooks are safe only in the dedicated child. With no
    // logging facade features enabled these hooks discard native diagnostics.
    whisper_rs::install_logging_hooks();
    let mut context_params = WhisperContextParameters::default();
    context_params.use_gpu(false);
    let context = WhisperContext::new_from_buffer_with_params(&model, context_params)
        .map_err(|_| AudioError::Model)?;
    let mut state = context.create_state().map_err(|_| AudioError::Inference)?;
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_language(Some("en"));
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_print_special(false);
    params.set_n_threads(4);
    state
        .full(params, &audio.samples)
        .map_err(|_| AudioError::Inference)?;
    if state.full_n_segments() < 1 || state.full_n_segments() as usize > MAX_SEGMENTS {
        return Err(AudioError::Transcript);
    }
    let mut segments = Vec::new();
    let mut total = 0usize;
    for index in 0..state.full_n_segments() {
        let segment = state.get_segment(index).ok_or(AudioError::Transcript)?;
        let start_ms = u64::try_from(segment.start_timestamp())
            .ok()
            .and_then(|v| v.checked_mul(10))
            .ok_or(AudioError::Transcript)?;
        let end_ms = u64::try_from(segment.end_timestamp())
            .ok()
            .and_then(|v| v.checked_mul(10))
            .ok_or(AudioError::Transcript)?;
        let text = segment.to_str_lossy().map_err(|_| AudioError::Transcript)?;
        total = total
            .checked_add(text.len())
            .ok_or(AudioError::Transcript)?;
        if text.len() > 32 * 1024 || total > MAX_TEXT_BYTES {
            return Err(AudioError::Transcript);
        }
        segments.push(TimedSegment {
            start_ms,
            end_ms,
            text: text.trim().to_owned(),
        });
    }
    validate_segments(audio.duration_ms, &segments)?;
    Ok(TimedTranscript {
        duration_ms: audio.duration_ms,
        segments,
        model_sha256: MODEL_SHA256,
        extractor_version: EXTRACTOR_VERSION,
    })
}
