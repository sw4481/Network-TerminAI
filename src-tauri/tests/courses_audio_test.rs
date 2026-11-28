#[path = "../src/courses/audio.rs"]
mod audio;

use audio::{read_wav, transcribe_wav, validate_segments, AudioError, TimedSegment};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(std::path::PathBuf);
impl Fixture {
    fn new(bytes: &[u8]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "courses-audio-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(bytes).unwrap();
        Self(path)
    }
    fn open(&self) -> File {
        File::open(&self.0).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], bytes: &[u8]) {
    out.extend(tag);
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
    if bytes.len() % 2 == 1 {
        out.push(0);
    }
}
fn fmt() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(16000u32.to_le_bytes());
    out.extend(32000u32.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out
}
fn riff(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
    for (tag, bytes) in chunks {
        chunk(&mut out, tag, bytes);
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}
fn wav() -> Vec<u8> {
    riff(&[
        (b"fmt ", fmt()),
        (b"data", [512i16.to_le_bytes(); 160].concat()),
    ])
}
fn rejected(bytes: &[u8], expected: AudioError) {
    let input = Fixture::new(bytes);
    assert!(matches!(read_wav(input.open(), &hash(bytes)), Err(e) if e == expected));
}
#[test]
fn valid_pcm_and_exact_riff_envelope() {
    let bytes = wav();
    let input = Fixture::new(&bytes);
    assert_eq!(
        read_wav(input.open(), &hash(&bytes)).unwrap().duration_ms(),
        10
    );
    let mut wrong_size = bytes.clone();
    wrong_size[4..8].copy_from_slice(&4u32.to_le_bytes());
    rejected(&wrong_size, AudioError::Format);
    let mut extended_fmt = fmt();
    extended_fmt.extend([0, 0]);
    let extended = riff(&[(b"fmt ", extended_fmt.clone()), (b"data", vec![1; 320])]);
    let file = Fixture::new(&extended);
    assert_eq!(
        read_wav(file.open(), &hash(&extended))
            .unwrap()
            .duration_ms(),
        10
    );
    extended_fmt[16] = 1;
    rejected(
        &riff(&[(b"fmt ", extended_fmt), (b"data", vec![1; 320])]),
        AudioError::Format,
    );
}
#[test]
fn silence_hash_and_ambiguous_formats_reject() {
    rejected(
        &riff(&[(b"fmt ", fmt()), (b"data", vec![0; 320])]),
        AudioError::Silence,
    );
    let bytes = wav();
    let input = Fixture::new(&bytes);
    assert!(matches!(
        read_wav(input.open(), &"0".repeat(64)),
        Err(AudioError::Hash)
    ));
    for offset in [0, 2, 4, 8, 12, 14] {
        let mut bad = fmt();
        bad[offset] ^= 1;
        rejected(
            &riff(&[(b"fmt ", bad), (b"data", vec![1; 320])]),
            AudioError::Format,
        );
    }
    for chunks in [
        vec![(b"fmt ", fmt()), (b"fmt ", fmt()), (b"data", vec![1; 320])],
        vec![
            (b"fmt ", fmt()),
            (b"data", vec![1; 320]),
            (b"data", vec![1; 320]),
        ],
        vec![(b"data", vec![1; 320]), (b"fmt ", fmt())],
        vec![(b"fmt ", fmt())],
        vec![(b"fmt ", fmt()), (b"data", vec![1; 3])],
    ] {
        rejected(&riff(&chunks), AudioError::Format);
    }
}
#[test]
fn unknown_chunks_padding_and_truncation() {
    let bytes = riff(&[
        (b"JUNK", vec![1; 3]),
        (b"fmt ", fmt()),
        (b"LIST", vec![2; 2]),
        (b"data", vec![1; 320]),
    ]);
    let input = Fixture::new(&bytes);
    assert_eq!(
        read_wav(input.open(), &hash(&bytes)).unwrap().duration_ms(),
        10
    );
    for len in 1..bytes.len() {
        rejected(&bytes[..len], AudioError::Format);
        if len >= 12 {
            let mut truncated = bytes[..len].to_vec();
            truncated[4..8].copy_from_slice(&((len - 8) as u32).to_le_bytes());
            rejected(&truncated, AudioError::Format);
        }
    }
    let mut invalid_chunk = wav();
    invalid_chunk[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    rejected(&invalid_chunk, AudioError::Format);
    let mut missing_padding = riff(&[
        (b"fmt ", fmt()),
        (b"data", vec![1; 320]),
        (b"JUNK", vec![1]),
    ]);
    missing_padding.pop();
    let size = (missing_padding.len() - 8) as u32;
    missing_padding[4..8].copy_from_slice(&size.to_le_bytes());
    rejected(&missing_padding, AudioError::Format);
}
#[test]
fn bounded_chunks_duration_and_regular_files() {
    let mut chunks = vec![(b"JUNK", vec![]); 1024];
    chunks.extend([(b"fmt ", fmt()), (b"data", vec![1; 320])]);
    rejected(&riff(&chunks), AudioError::Limit);
    rejected(
        &riff(&[(b"fmt ", fmt()), (b"data", vec![1; 19_200_002])]),
        AudioError::Limit,
    );
    let ceiling = riff(&[(b"fmt ", fmt()), (b"data", vec![1; 19_200_000])]);
    let file = Fixture::new(&ceiling);
    assert_eq!(
        read_wav(file.open(), &hash(&ceiling))
            .unwrap()
            .duration_ms(),
        600_000
    );
    let too_big = Fixture::new(b"x");
    OpenOptions::new()
        .write(true)
        .open(&too_big.0)
        .unwrap()
        .set_len(21 * 1024 * 1024)
        .unwrap();
    assert!(matches!(
        read_wav(too_big.open(), &"0".repeat(64)),
        Err(AudioError::Limit)
    ));
    let dir = File::open(std::env::temp_dir()).unwrap();
    assert!(matches!(
        read_wav(dir, &"0".repeat(64)),
        Err(AudioError::File)
    ));
}
#[test]
fn timestamp_boundary_and_text_validation() {
    let segment = TimedSegment {
        start_ms: 0,
        end_ms: 10,
        text: "OSPF".into(),
    };
    assert!(validate_segments(10, std::slice::from_ref(&segment)).is_ok());
    for bad in [
        TimedSegment {
            end_ms: 11,
            ..segment.clone()
        },
        TimedSegment {
            end_ms: 0,
            ..segment.clone()
        },
        TimedSegment {
            text: " ... ".into(),
            ..segment.clone()
        },
        TimedSegment {
            text: "bad\0text".into(),
            ..segment.clone()
        },
        TimedSegment {
            text: "x".repeat(32769),
            ..segment.clone()
        },
    ] {
        assert_eq!(validate_segments(10, &[bad]), Err(AudioError::Transcript));
    }
    assert_eq!(validate_segments(10, &[]), Err(AudioError::Transcript));
    assert_eq!(
        validate_segments(600001, std::slice::from_ref(&segment)),
        Err(AudioError::Transcript)
    );
    assert_eq!(
        validate_segments(
            30,
            &[
                TimedSegment {
                    start_ms: 10,
                    end_ms: 20,
                    ..segment.clone()
                },
                segment
            ]
        ),
        Err(AudioError::Transcript)
    );
}
#[test]
fn input_validation_precedes_model_loading_and_bad_model_rejects() {
    let bytes = wav();
    let input = Fixture::new(&bytes);
    let model = Fixture::new(b"not a model");
    assert_eq!(
        transcribe_wav(input.open(), &"0".repeat(64), model.open()),
        Err(AudioError::Hash)
    );
    assert_eq!(
        transcribe_wav(input.open(), &hash(&bytes), model.open()),
        Err(AudioError::Model)
    );
    // Exact expected size is not sufficient: verify corrupt bytes before native loading.
    OpenOptions::new()
        .write(true)
        .open(&model.0)
        .unwrap()
        .set_len(audio::MODEL_BYTES)
        .unwrap();
    assert_eq!(
        transcribe_wav(input.open(), &hash(&bytes), model.open()),
        Err(AudioError::Model)
    );
    for error in [
        AudioError::File,
        AudioError::Limit,
        AudioError::Hash,
        AudioError::Format,
        AudioError::Silence,
        AudioError::Model,
        AudioError::Inference,
        AudioError::Transcript,
    ] {
        assert!(!error.code().is_empty());
        assert_eq!(error.to_string(), error.message());
        assert!(!error
            .message()
            .contains(&model.0.to_string_lossy().to_string()));
    }
}
#[test]
#[ignore = "requires explicitly supplied verified model and authorized PCM16 mono16k speech fixture"]
fn real_offline_transcription() {
    let input = std::env::var_os("COURSES_AUDIO_TEST_WAV").expect("explicit fixture path");
    let model = std::env::var_os("COURSES_AUDIO_TEST_MODEL").expect("explicit model path");
    let bytes = std::fs::read(&input).unwrap();
    let transcript = transcribe_wav(
        File::open(input).unwrap(),
        &hash(&bytes),
        File::open(model).unwrap(),
    )
    .unwrap();
    assert_eq!(transcript.model_sha256, audio::MODEL_SHA256);
    assert_eq!(transcript.extractor_version, audio::EXTRACTOR_VERSION);
    validate_segments(transcript.duration_ms, &transcript.segments).unwrap();
    let text = transcript
        .segments
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    assert!(
        text.contains("vlan"),
        "expected authorized VLAN narration sentinel"
    );
    println!(
        "duration_ms={} segments={} text_bytes={}",
        transcript.duration_ms,
        transcript.segments.len(),
        text.len()
    );
}
