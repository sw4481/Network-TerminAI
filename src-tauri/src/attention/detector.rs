//! Passive, bounded current-line recognizer. Never writes to a terminal.
//! The tail holds at most 1024 Unicode scalars (at most 4096 UTF-8 bytes).
const MAX_CELLS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    Password,
    Confirmation,
    Pager,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Request { kind: RequestKind, incident_id: u64 },
    Resumed { incident_id: u64 },
}

#[derive(Default)]
enum Escape {
    #[default]
    None,
    Start,
    Csi(Vec<u8>),
    CsiDiscard,
    Osc,
    OscTerminator,
}

struct Incident {
    kind: RequestKind,
    id: u64,
    submitted: bool,
    newline: bool,
    progressed: bool,
    pager_echo: Option<char>,
    cancel_intent: bool,
}

#[derive(Default)]
pub struct Detector {
    line: Vec<char>,
    cursor: usize,
    escape: Escape,
    utf8: Vec<u8>,
    incident: Option<Incident>,
    next_id: u64,
}

impl Detector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decoder metadata only; the caller must validate source identity separately.
    pub fn pending_request(&self) -> Option<(RequestKind, u64)> {
        self.incident.as_ref().map(|i| (i.kind, i.id))
    }

    /// Diagnostic size only; never exposes potentially sensitive terminal text.
    pub fn tail_byte_len(&self) -> usize {
        self.line.iter().map(|c| c.len_utf8()).sum()
    }

    /// Reset stream state on session/foreground change; IDs are never recycled.
    pub fn reset(&mut self) {
        self.line.clear();
        self.cursor = 0;
        self.escape = Escape::None;
        self.utf8.clear();
        self.incident = None;
    }

    /// Call ONLY after a user-origin PTY write succeeds. This never clears an incident.
    /// Ctrl-C arms cancellation only: a later bounded IOS CLI prompt must prove
    /// the interactive wait ended. Resumed clears a request, not command success.
    /// Other interrupts/escape sequences conservatively disarm submission.
    pub fn note_successful_input(&mut self, bytes: &[u8]) {
        if let Some(i) = &mut self.incident {
            if bytes.iter().any(|b| matches!(b, 3 | 4 | 26 | 27)) {
                i.submitted = false;
                i.newline = false;
                i.progressed = false;
                i.pager_echo = None;
                i.cancel_intent = bytes.contains(&3);
            } else if match i.kind {
                RequestKind::Pager => bytes.iter().any(|b| matches!(b, b' ' | b'q' | b'Q')),
                _ => bytes.iter().any(|b| matches!(b, b'\r' | b'\n')),
            } {
                i.submitted = true;
                i.cancel_intent = false;
                i.newline = false;
                i.progressed = false;
                i.pager_echo = if i.kind == RequestKind::Pager {
                    bytes
                        .iter()
                        .find(|b| matches!(b, b'q' | b'Q'))
                        .map(|b| *b as char)
                } else {
                    None
                };
            }
        }
    }

    pub fn push_output(&mut self, bytes: &[u8]) -> Vec<Transition> {
        let mut progressed = false;
        let mut out = Vec::new();
        for &b in bytes {
            let state = std::mem::take(&mut self.escape);
            match state {
                Escape::Start => {
                    self.escape = match b {
                        b'[' => Escape::Csi(Vec::new()),
                        b']' | b'P' | b'^' | b'_' => Escape::Osc,
                        _ => Escape::None,
                    };
                    continue;
                }
                Escape::Csi(mut params) => {
                    if (0x40..=0x7e).contains(&b) {
                        self.csi(b, &params);
                    } else if params.len() < 32 {
                        params.push(b);
                        self.escape = Escape::Csi(params);
                    } else {
                        self.escape = Escape::CsiDiscard;
                    }
                    continue;
                }
                Escape::CsiDiscard => {
                    if !(0x40..=0x7e).contains(&b) {
                        self.escape = Escape::CsiDiscard;
                    }
                    continue;
                }
                Escape::Osc => {
                    self.escape = if b == 7 {
                        Escape::None
                    } else if b == 27 {
                        Escape::OscTerminator
                    } else {
                        Escape::Osc
                    };
                    continue;
                }
                Escape::OscTerminator => {
                    self.escape = if b == b'\\' {
                        Escape::None
                    } else {
                        Escape::Osc
                    };
                    continue;
                }
                Escape::None => {}
            }
            match b {
                27 => {
                    self.escape = Escape::Start;
                    self.utf8.clear();
                }
                b'\r' => {
                    self.cursor = 0;
                    self.utf8.clear();
                }
                b'\n' => {
                    if self.kind().is_none() && self.line.iter().any(|c| !c.is_whitespace()) {
                        if let Some(i) = &self.incident {
                            if i.submitted
                                && i.progressed
                                && (i.newline || i.kind == RequestKind::Pager)
                            {
                                out.push(Transition::Resumed { incident_id: i.id });
                                self.incident = None;
                            }
                        }
                    }
                    self.line.clear();
                    self.cursor = 0;
                    self.utf8.clear();
                    progressed = false;
                    if let Some(i) = &mut self.incident {
                        if i.submitted {
                            i.newline = true;
                            i.progressed = false;
                            i.pager_echo = None;
                        }
                    }
                }
                8 => {
                    self.cursor = self.cursor.saturating_sub(1);
                    self.utf8.clear();
                }
                0..=31 | 127 => {}
                _ => {
                    self.utf8.push(b);
                    match std::str::from_utf8(&self.utf8) {
                        Ok(s) => {
                            let c = s.chars().next().unwrap();
                            self.utf8.clear();
                            self.put(c);
                            if !c.is_whitespace() {
                                let echo = self.incident.as_mut().is_some_and(|i| {
                                    let echo = i.pager_echo == Some(c);
                                    if i.submitted && !echo {
                                        i.progressed = true;
                                    }
                                    echo
                                });
                                if !echo {
                                    progressed = true;
                                }
                            }
                        }
                        Err(e) if e.error_len().is_some() || self.utf8.len() >= 4 => {
                            self.utf8.clear();
                            self.put('\u{fffd}');
                        }
                        _ => {}
                    }
                }
            }
        }
        let kind = self.kind();
        if let Some(i) = &self.incident {
            let prompt = self.line.last().is_some_and(|c| matches!(c, '#' | '>'));
            if progressed
                && ((i.cancel_intent && kind.is_none() && self.cli_prompt())
                    || (i.submitted
                        && kind != Some(i.kind)
                        && (kind.is_some() || i.newline || i.kind == RequestKind::Pager || prompt)))
            {
                out.push(Transition::Resumed { incident_id: i.id });
                self.incident = None;
            }
        }
        if self.incident.is_none() {
            if let Some(kind) = kind {
                self.next_id = self.next_id.saturating_add(1);
                let id = self.next_id;
                self.incident = Some(Incident {
                    kind,
                    id,
                    submitted: false,
                    newline: false,
                    progressed: false,
                    pager_echo: None,
                    cancel_intent: false,
                });
                out.push(Transition::Request {
                    kind,
                    incident_id: id,
                });
            }
        }
        out
    }

    fn put(&mut self, c: char) {
        if self.cursor >= MAX_CELLS {
            // ponytail: at most 1024 cells shifted per overflow; use VecDeque
            // only if profiling shows this bounded tail dominates decoding.
            self.line.remove(0);
            self.cursor -= 1;
        }
        while self.line.len() <= self.cursor {
            self.line.push(' ');
        }
        self.line[self.cursor] = c;
        self.cursor += 1;
    }

    fn csi(&mut self, command: u8, params: &[u8]) {
        let n = std::str::from_utf8(params)
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        match command {
            b'K' => match n {
                0 => self.line.truncate(self.cursor),
                1 => {
                    let end = self.cursor.saturating_add(1).min(self.line.len());
                    self.line[..end].fill(' ');
                }
                2 => self.line.clear(),
                _ => {}
            },
            b'D' => self.cursor = self.cursor.saturating_sub(n.max(1)),
            b'C' => self.cursor = self.cursor.saturating_add(n.max(1)).min(MAX_CELLS - 1),
            b'G' => self.cursor = n.max(1).saturating_sub(1).min(MAX_CELLS - 1),
            _ => {}
        }
    }

    fn cli_prompt(&self) -> bool {
        if !(2..=128).contains(&self.line.len())
            || !self.line.last().is_some_and(|c| matches!(c, '#' | '>'))
        {
            return false;
        }
        let body: String = self.line[..self.line.len() - 1].iter().collect();
        let hostname = if let Some((hostname, mode)) = body.split_once('(') {
            let Some(mode) = mode.strip_suffix(')') else {
                return false;
            };
            if !(mode == "config" || mode.starts_with("config-"))
                || !mode
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/'))
            {
                return false;
            }
            hostname
        } else {
            &body
        };
        !hostname.is_empty()
            && hostname
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    }

    fn kind(&self) -> Option<RequestKind> {
        let s: String = self.line.iter().collect();
        let s = s.trim_end().to_ascii_lowercase();
        // A redraw can precede the echoed pager key. Keep the key until newline
        // or genuine progression; it need not be the first output character.
        let s = self
            .incident
            .as_ref()
            .and_then(|i| i.pager_echo)
            .and_then(|key| s.strip_suffix(key.to_ascii_lowercase()))
            .filter(|line| line.ends_with("--more--"))
            .unwrap_or(&s);
        if s.ends_with("--more--") {
            Some(RequestKind::Pager)
        } else if s.ends_with("[confirm]") || s.ends_with("[yes/no]") || s.ends_with("[yes/no]:") {
            Some(RequestKind::Confirmation)
        } else if s.ends_with("password:") || s.ends_with("passphrase:") {
            Some(RequestKind::Password)
        } else {
            None
        }
    }
}

#[cfg(test)]
#[path = "detector_tests.rs"]
mod detector_tests;
