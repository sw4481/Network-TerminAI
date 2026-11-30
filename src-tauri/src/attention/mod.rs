//! In-memory companion state. Callers validate live ownership before publication.
pub mod access;
pub mod detector;
pub mod device;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod monitor;
pub(crate) mod presentation;
mod preview;
pub mod terminal;
// Type-check portable presenter APIs and run placement tests on the host; never launch it here.
#[cfg(any(target_os = "windows", test))]
pub mod windows;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AttentionSource {
    Terminal {
        backend_pty_id: String,
        pty_generation: String,
    },
    AgentPanel {
        tab_id: String,
        agent_id: String,
    },
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttentionSignal {
    Started,
    NeedsInput,
    Resumed,
    Finished,
    Failed,
    Cancelled,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttentionReason {
    ApprovalRequired,
    InputRequired,
    DevicePassword,
    DeviceConfirmation,
    DevicePager,
    ResponseFinished,
    RunFinished,
    RunFailed,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttentionConfidence {
    Explicit,
    Heuristic,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AttentionKind {
    NeedsInput,
    Failed,
    Finished,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AttentionPublication {
    pub epoch: String,
    pub source: AttentionSource,
    pub run_id: String,
    /// Strictly increasing per live source, across runs; starts at one.
    pub sequence: u64,
    pub signal: AttentionSignal,
    pub incident_id: Option<String>,
    pub reason: Option<AttentionReason>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AttentionNotice {
    pub notice_id: String,
    pub source: AttentionSource,
    pub run_id: String,
    pub incident_id: Option<String>,
    pub kind: AttentionKind,
    pub reason: AttentionReason,
    pub label: String,
    pub confidence: AttentionConfidence,
    pub timestamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AttentionSnapshot {
    pub enabled: bool,
    #[serde(default)]
    pub response_previews_enabled: bool,
    pub epoch: String,
    pub revision: u64,
    pub notices: Vec<AttentionNotice>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttentionError {
    Disabled,
    StaleEpoch,
    StaleSequence,
    StaleRun,
    StaleIncident,
    SettledRun,
    InvalidPublication,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttentionContext {
    pub run_id: String,
    pub sequence: u64,
    pub pending_incident_id: Option<String>,
    pub settled: bool,
}

struct SourceState {
    run_id: String,
    sequence: u64,
    settled: bool,
    input: Option<AttentionNotice>,
    input_dismissed: bool,
    outcome: Option<AttentionNotice>,
}
struct State {
    enabled: bool,
    response_previews_enabled: bool,
    epoch: String,
    revision: u64,
    sources: HashMap<AttentionSource, SourceState>,
}
pub struct AttentionManager {
    state: Mutex<State>,
}
impl Default for AttentionManager {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                enabled: false,
                response_previews_enabled: false,
                epoch: Uuid::new_v4().to_string(),
                revision: 0,
                sources: HashMap::new(),
            }),
        }
    }
}
impl AttentionManager {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn snapshot(&self) -> AttentionSnapshot {
        self.state.lock().snapshot()
    }
    pub fn is_enabled(&self) -> bool {
        self.state.lock().enabled
    }
    pub fn enabled_epoch(&self) -> Option<String> {
        let state = self.state.lock();
        state.enabled.then(|| state.epoch.clone())
    }
    /// Used by rehydrated producers before allocating the next per-source sequence.
    pub fn source_sequence(&self, source: &AttentionSource) -> Option<u64> {
        self.state.lock().sources.get(source).map(|s| s.sequence)
    }
    /// Producer inspection only; callers serialize context/read/publish themselves.
    pub fn source_context(&self, source: &AttentionSource) -> Option<AttentionContext> {
        self.state
            .lock()
            .sources
            .get(source)
            .map(|s| AttentionContext {
                run_id: s.run_id.clone(),
                sequence: s.sequence,
                pending_incident_id: s.input.as_ref().and_then(|n| n.incident_id.clone()),
                settled: s.settled,
            })
    }
    pub fn set_enabled(&self, enabled: bool) -> AttentionSnapshot {
        let mut state = self.state.lock();
        if state.enabled != enabled {
            state.enabled = enabled;
            state.epoch = Uuid::new_v4().to_string();
            state.sources.clear();
            state.revision += 1;
        }
        state.snapshot()
    }
    pub fn set_response_previews_enabled(&self, enabled: bool) -> AttentionSnapshot {
        let mut state = self.state.lock();
        if state.response_previews_enabled != enabled {
            state.response_previews_enabled = enabled;
            for source in state.sources.values_mut() {
                for notice in [&mut source.input, &mut source.outcome]
                    .into_iter()
                    .flatten()
                {
                    notice.preview = None;
                }
            }
            state.revision += 1;
        }
        state.snapshot()
    }
    pub fn publish(&self, p: AttentionPublication) -> Result<AttentionSnapshot, AttentionError> {
        self.publish_with_preview(p, None)
    }
    pub fn publish_with_preview(
        &self,
        p: AttentionPublication,
        response: Option<&str>,
    ) -> Result<AttentionSnapshot, AttentionError> {
        let mut state = self.state.lock();
        let response_preview =
            if state.response_previews_enabled && p.signal == AttentionSignal::Finished {
                response.and_then(preview::excerpt)
            } else {
                None
            };
        if !state.enabled {
            return Err(AttentionError::Disabled);
        }
        if p.epoch != state.epoch {
            return Err(AttentionError::StaleEpoch);
        }
        if p.run_id.is_empty()
            || p.run_id.len() > 256
            || p.sequence == 0
            || p.incident_id
                .as_ref()
                .is_some_and(|id| id.is_empty() || id.len() > 256)
            || !valid_reason(p.signal, p.reason)
        {
            return Err(AttentionError::InvalidPublication);
        }
        if matches!(
            p.signal,
            AttentionSignal::NeedsInput | AttentionSignal::Resumed
        ) && p.incident_id.is_none()
        {
            return Err(AttentionError::InvalidPublication);
        }
        if let Some(s) = state.sources.get(&p.source) {
            if p.sequence <= s.sequence {
                return Err(AttentionError::StaleSequence);
            }
            if p.signal != AttentionSignal::Started && p.run_id != s.run_id {
                return Err(AttentionError::StaleRun);
            }
            if p.signal == AttentionSignal::Started && p.run_id == s.run_id {
                return Err(AttentionError::StaleRun);
            }
        } else if p.signal != AttentionSignal::Started {
            return Err(AttentionError::StaleRun);
        }
        if p.signal == AttentionSignal::Started {
            // Retain the latest unvisited outcome independently of the new run.
            let outcome = state.sources.remove(&p.source).and_then(|s| s.outcome);
            state.sources.insert(
                p.source.clone(),
                SourceState {
                    run_id: p.run_id,
                    sequence: p.sequence,
                    settled: false,
                    input: None,
                    input_dismissed: false,
                    outcome,
                },
            );
        } else {
            let s = state
                .sources
                .get_mut(&p.source)
                .expect("source checked above");
            // A final cannot prove continuation of an outstanding approval.
            if s.input.is_some()
                && matches!(
                    p.signal,
                    AttentionSignal::Finished | AttentionSignal::Failed
                )
            {
                return Err(AttentionError::StaleIncident);
            }
            if p.signal == AttentionSignal::Resumed || p.signal == AttentionSignal::Cancelled {
                if let Some(input) = &s.input {
                    if p.incident_id != input.incident_id {
                        return Err(AttentionError::StaleIncident);
                    }
                } else if p.signal == AttentionSignal::Resumed {
                    return Err(AttentionError::StaleIncident);
                }
            }
            if s.settled
                && matches!(
                    p.signal,
                    AttentionSignal::Finished
                        | AttentionSignal::Failed
                        | AttentionSignal::NeedsInput
                        | AttentionSignal::Cancelled
                )
            {
                return Err(AttentionError::SettledRun);
            }
            match p.signal {
                AttentionSignal::NeedsInput => {
                    if s.input.as_ref().map(|n| &n.incident_id) != Some(&p.incident_id) {
                        s.input = Some(notice(&p, AttentionKind::NeedsInput));
                        s.input_dismissed = false;
                    }
                }
                AttentionSignal::Resumed => {
                    s.input = None;
                    s.input_dismissed = false;
                }
                AttentionSignal::Finished | AttentionSignal::Failed => {
                    s.outcome = Some(notice(
                        &p,
                        if p.signal == AttentionSignal::Failed {
                            AttentionKind::Failed
                        } else {
                            AttentionKind::Finished
                        },
                    ));
                    if let Some(notice) = s.outcome.as_mut() {
                        notice.preview = response_preview;
                    }
                    s.settled = true;
                }
                AttentionSignal::Cancelled => {
                    s.input = None;
                    s.input_dismissed = false;
                    s.settled = true;
                }
                AttentionSignal::Started => unreachable!(),
            }
            s.sequence = p.sequence;
        }
        state.revision += 1;
        Ok(state.snapshot())
    }
    /// Call only after successful exact-source visibility acknowledgement.
    pub fn visit(&self, source: &AttentionSource) -> AttentionSnapshot {
        let mut state = self.state.lock();
        if state
            .sources
            .get_mut(source)
            .is_some_and(|s| s.outcome.take().is_some())
        {
            state.revision += 1;
        }
        state.snapshot()
    }
    /// Acknowledge only the incident that navigation actually made visible.
    pub fn visit_notice(&self, source: &AttentionSource, notice_id: &str) -> AttentionSnapshot {
        let mut state = self.state.lock();
        if state.sources.get_mut(source).is_some_and(|s| {
            let matches = s.outcome.as_ref().is_some_and(|n| n.notice_id == notice_id)
                || s.input.as_ref().is_some_and(|n| n.notice_id == notice_id);
            matches && s.outcome.take().is_some()
        }) {
            state.revision += 1;
        }
        state.snapshot()
    }
    pub fn dismiss(&self, notice_id: &str) -> AttentionSnapshot {
        let mut state = self.state.lock();
        let mut changed = false;
        for s in state.sources.values_mut() {
            if s.input.as_ref().is_some_and(|n| n.notice_id == notice_id) && !s.input_dismissed {
                s.input_dismissed = true;
                changed = true;
            }
            if s.outcome.as_ref().is_some_and(|n| n.notice_id == notice_id) {
                s.outcome = None;
                changed = true;
            }
        }
        if changed {
            state.revision += 1;
        }
        state.snapshot()
    }
    pub fn remove_source(&self, source: &AttentionSource) -> AttentionSnapshot {
        let mut state = self.state.lock();
        if state.sources.remove(source).is_some() {
            state.revision += 1;
        }
        state.snapshot()
    }
    pub fn remove_tab(&self, tab_id: &str) -> AttentionSnapshot {
        let mut state = self.state.lock();
        let before = state.sources.len();
        state.sources.retain(|source, _| {
            !matches!(source, AttentionSource::AgentPanel { tab_id: source_tab, .. } if source_tab == tab_id)
        });
        if state.sources.len() != before {
            state.revision += 1;
        }
        state.snapshot()
    }
    pub fn lookup_notice(&self, notice_id: &str) -> Option<AttentionNotice> {
        self.snapshot()
            .notices
            .into_iter()
            .find(|n| n.notice_id == notice_id)
    }
}
impl State {
    fn snapshot(&self) -> AttentionSnapshot {
        let mut notices: Vec<_> = self
            .sources
            .values()
            .filter_map(|s| {
                s.input
                    .as_ref()
                    .filter(|_| !s.input_dismissed)
                    .or(s.outcome.as_ref())
                    .cloned()
            })
            .collect();
        notices.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then(a.timestamp.cmp(&b.timestamp))
                .then(a.notice_id.cmp(&b.notice_id))
        });
        AttentionSnapshot {
            enabled: self.enabled,
            response_previews_enabled: self.response_previews_enabled,
            epoch: self.epoch.clone(),
            revision: self.revision,
            notices,
        }
    }
}
fn valid_reason(signal: AttentionSignal, reason: Option<AttentionReason>) -> bool {
    use AttentionReason::*;
    matches!(
        (signal, reason),
        (_, None)
            | (
                AttentionSignal::NeedsInput,
                Some(
                    ApprovalRequired
                        | InputRequired
                        | DevicePassword
                        | DeviceConfirmation
                        | DevicePager
                )
            )
            | (
                AttentionSignal::Finished,
                Some(ResponseFinished | RunFinished)
            )
            | (AttentionSignal::Failed, Some(RunFailed))
    )
}
fn notice(p: &AttentionPublication, kind: AttentionKind) -> AttentionNotice {
    use AttentionReason::*;
    let reason = p.reason.unwrap_or(match kind {
        AttentionKind::NeedsInput => InputRequired,
        AttentionKind::Failed => RunFailed,
        AttentionKind::Finished => RunFinished,
    });
    let heuristic = matches!(reason, DevicePassword | DeviceConfirmation | DevicePager);
    let label = if heuristic {
        "Possible input needed"
    } else {
        match reason {
            ApprovalRequired => "Approval required",
            InputRequired => "Input needed",
            ResponseFinished => "Response finished",
            RunFinished => "Finished",
            RunFailed => "Failed",
            _ => unreachable!(),
        }
    };
    AttentionNotice {
        notice_id: Uuid::new_v4().to_string(),
        source: p.source.clone(),
        run_id: p.run_id.clone(),
        incident_id: p.incident_id.clone(),
        kind,
        reason,
        label: label.into(),
        confidence: if heuristic {
            AttentionConfidence::Heuristic
        } else {
            AttentionConfidence::Explicit
        },
        preview: None,
        timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
    }
}
#[cfg(test)]
mod tests;
