//! Per-live-PTY decoder bookkeeping only. Authority and notices stay in the broker/core.
use super::detector::{Detector, RequestKind, Transition};
use super::{device, terminal, AttentionReason, AttentionSnapshot, AttentionSource};
use crate::commands::AppState;
use std::collections::HashMap;
use tauri::AppHandle;
use uuid::Uuid;

struct Stream {
    epoch: String,
    prefix: String,
    detector: Detector,
}

impl Stream {
    fn incident(&self, id: u64) -> String {
        format!("device:{}:{id}", self.prefix)
    }
}

/// Transient decode result, not a queue or a publication authority.
#[derive(Debug, PartialEq, Eq)]
pub struct Decoded {
    pub epoch: String,
    pub incident_id: String,
    /// None means the matching request resumed, never command success.
    pub kind: Option<RequestKind>,
}

#[derive(Default)]
pub struct DeviceStreams {
    streams: HashMap<AttentionSource, Stream>,
}

impl DeviceStreams {
    pub fn len(&self) -> usize {
        self.streams.len()
    }
    pub fn is_empty(&self) -> bool {
        self.streams.is_empty()
    }
    pub fn clear(&mut self) {
        self.streams.clear();
    }
    pub fn reset_source(&mut self, source: &AttentionSource) {
        self.streams.remove(source);
    }

    /// Caller guarantees a currently live PTY. No OS, database or core access.
    pub fn push_output(
        &mut self,
        source: &AttentionSource,
        epoch: &str,
        bytes: &[u8],
        capture_active: bool,
    ) -> Vec<Decoded> {
        let AttentionSource::Terminal { backend_pty_id, .. } = source else {
            return Vec::new();
        };
        // One decoder per live backend ID, never one per historical generation.
        self.streams.retain(|key, stream| match key {
            AttentionSource::Terminal {
                backend_pty_id: id, ..
            } if id == backend_pty_id => key == source && stream.epoch == epoch,
            _ => true,
        });
        let stream = self
            .streams
            .entry(source.clone())
            .or_insert_with(|| Stream {
                epoch: epoch.to_owned(),
                prefix: Uuid::new_v4().to_string(),
                detector: Detector::new(),
            });
        let mut decoded = Vec::new();
        if capture_active {
            if let Some((RequestKind::Pager, id)) = stream.detector.pending_request() {
                decoded.push(Decoded {
                    epoch: stream.epoch.clone(),
                    incident_id: stream.incident(id),
                    kind: None,
                });
                stream.detector.reset();
            }
        }
        for transition in stream.detector.push_output(bytes) {
            match transition {
                Transition::Request {
                    kind: RequestKind::Pager,
                    ..
                } if capture_active => stream.detector.reset(),
                Transition::Request { kind, incident_id } => decoded.push(Decoded {
                    epoch: stream.epoch.clone(),
                    incident_id: stream.incident(incident_id),
                    kind: Some(kind),
                }),
                Transition::Resumed { incident_id } => decoded.push(Decoded {
                    epoch: stream.epoch.clone(),
                    incident_id: stream.incident(incident_id),
                    kind: None,
                }),
            }
        }
        decoded
    }

    /// Never creates state for input alone or arms a detector from another epoch.
    pub fn note_successful_input(&mut self, source: &AttentionSource, epoch: &str, bytes: &[u8]) {
        if let Some(stream) = self.streams.get_mut(source).filter(|s| s.epoch == epoch) {
            stream.detector.note_successful_input(bytes);
        }
    }
}

pub fn clear_streams(state: &AppState) {
    state.attention_streams.lock().clear();
}

/// Default-off skips all per-byte decoding; no lock spans decode and publication.
pub fn on_output(app: &AppHandle, state: &AppState, source: &AttentionSource, bytes: &[u8]) {
    let Some(epoch) = state.attention.enabled_epoch() else {
        clear_streams(state);
        return;
    };
    let AttentionSource::Terminal {
        backend_pty_id,
        pty_generation,
    } = source
    else {
        return;
    };
    let live = {
        let ptys = state.ptys.lock();
        ptys.get(backend_pty_id)
            .is_some_and(|p| p.is_alive() && p.generation() == pty_generation)
    };
    if !live || !state.terminal_agent.has_saved_ssh_metadata(backend_pty_id) {
        reset_at_epoch(app, state, source, &epoch);
        return;
    }
    let capture = state.terminal_agent.capture_active(backend_pty_id);
    let decoded = state
        .attention_streams
        .lock()
        .push_output(source, &epoch, bytes, capture);
    for event in decoded {
        if !device::is_eligible(state, backend_pty_id, pty_generation) {
            reset_at_epoch(app, state, source, &epoch);
            return;
        }
        let revision = state.attention.snapshot().revision;
        let result = match event.kind {
            Some(kind) => terminal::device_request(
                state,
                source,
                &event.epoch,
                &event.incident_id,
                match kind {
                    RequestKind::Password => AttentionReason::DevicePassword,
                    RequestKind::Confirmation => AttentionReason::DeviceConfirmation,
                    RequestKind::Pager => AttentionReason::DevicePager,
                },
            ),
            None => terminal::device_resume(state, source, &event.epoch, &event.incident_id),
        };
        if let Ok(Some(snapshot)) = result {
            broadcast_changed(app, revision, &snapshot);
        }
    }
}

/// ONLY after successful user-origin writes, never gateway auto-pager input.
pub fn note_successful_input(state: &AppState, source: &AttentionSource, bytes: &[u8]) {
    let Some(epoch) = state.attention.enabled_epoch() else {
        clear_streams(state);
        return;
    };
    state
        .attention_streams
        .lock()
        .note_successful_input(source, &epoch, bytes);
}

/// Command-end/cwd/binding invalidation clears device input only, not agent outcomes.
pub fn reset_source(app: &AppHandle, state: &AppState, source: &AttentionSource) {
    let Some(epoch) = state.attention.enabled_epoch() else {
        state.attention_streams.lock().reset_source(source);
        return;
    };
    reset_at_epoch(app, state, source, &epoch);
}

fn reset_at_epoch(app: &AppHandle, state: &AppState, source: &AttentionSource, epoch: &str) {
    state.attention_streams.lock().reset_source(source);
    // Invalidation cannot require the identity that just disappeared. The broker
    // still checks captured epoch, live generation, device run and exact incident.
    let Some(incident) = state
        .attention
        .source_context(source)
        .and_then(|c| c.pending_incident_id)
        .filter(|id| id.starts_with("device:"))
    else {
        return;
    };
    let revision = state.attention.snapshot().revision;
    if let Ok(Some(snapshot)) = terminal::device_resume(state, source, epoch, &incident) {
        broadcast_changed(app, revision, &snapshot);
    }
}

/// Actual PTY close only, after its handle is removed and outside any PTY guard.
pub fn close_source(app: &AppHandle, state: &AppState, source: &AttentionSource) {
    if !matches!(source, AttentionSource::Terminal { .. }) {
        return;
    }
    state.attention_streams.lock().reset_source(source);
    let revision = state.attention.snapshot().revision;
    let snapshot = terminal::remove_terminal(state, source);
    broadcast_changed(app, revision, &snapshot);
}

fn broadcast_changed(app: &AppHandle, revision: u64, snapshot: &AttentionSnapshot) {
    if snapshot.revision != revision {
        crate::commands::attention::broadcast_snapshot(app, snapshot);
    }
}

#[cfg(test)]
#[path = "monitor_tests.rs"]
mod monitor_tests;
