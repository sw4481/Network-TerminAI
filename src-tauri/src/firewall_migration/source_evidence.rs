//! Native, local-only source excerpts. The cache contains locations, never source text.
use super::{facade::PREVIEW, runtime::JobIdentity};
use serde_json::{json, Value};

pub(super) struct EvidenceContext {
    identity: JobIdentity,
    binding: Value,
    findings: Vec<(String, Vec<(u64, u64)>)>,
}
impl EvidenceContext {
    pub(super) fn from_view(identity: &JobIdentity, issues: &Value) -> Option<Self> {
        let rows = issues["findings"].as_array()?;
        if rows.len() > 1024 {
            return None;
        }
        let mut findings = Vec::with_capacity(rows.len());
        for row in rows {
            let key = row["key"].as_str()?;
            if key.is_empty()
                || key.len() > 128
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b':')
                || findings
                    .iter()
                    .any(|(k, _): &(String, Vec<(u64, u64)>)| k == key)
            {
                return None;
            }
            let examples = row["examples"].as_array()?;
            if examples.len() > 3 {
                return None;
            }
            let mut spans = Vec::with_capacity(examples.len());
            for example in examples {
                let (start, end) = (example["startLine"].as_u64()?, example["endLine"].as_u64()?);
                if start == 0 || end < start || end > 16 * 1024 * 1024 {
                    return None;
                }
                spans.push((start, end));
            }
            findings.push((key.into(), spans));
        }
        Some(Self {
            identity: identity.clone(),
            binding: issues["binding"].clone(),
            findings,
        })
    }
    pub(super) fn select(
        &self,
        id: &JobIdentity,
        binding: &Value,
        key: &str,
        index: usize,
    ) -> Option<(u64, u64)> {
        if self.identity != *id || self.binding != *binding {
            return None;
        }
        self.findings
            .iter()
            .find(|(k, _)| k == key)?
            .1
            .get(index)
            .copied()
    }
}

fn secret_field(field: &str) -> bool {
    // Decode names only. Credential values are never decoded, inspected or echoed.
    let mut name = String::new();
    let bytes = field.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let decoded = if bytes[i] == b'%' && i + 2 < bytes.len() {
            let pair = (bytes[i + 1] as char)
                .to_digit(16)
                .zip((bytes[i + 2] as char).to_digit(16));
            if let Some((hi, lo)) = pair {
                i += 3;
                (hi * 16 + lo) as u8
            } else {
                let b = bytes[i];
                i += 1;
                b
            }
        } else {
            let b = bytes[i];
            i += 1;
            b
        };
        if decoded.is_ascii_alphanumeric() {
            name.push((decoded as char).to_ascii_lowercase());
        }
    }
    [
        "password",
        "passphrase",
        "passwd",
        "secret",
        "psksecret",
        "privatekey",
        "pkcs12",
        "token",
        "apikey",
        "community",
        "authpwd",
        "privpwd",
        "key",
        "accesskey",
        "sharedkey",
        "clientkey",
        "credential",
    ]
    .contains(&name.as_str())
        || [
            "password",
            "passphrase",
            "passwd",
            "secret",
            "token",
            "apikey",
            "authpwd",
            "privpwd",
            "credential",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}
fn closing_quote(bytes: &[u8], quote: u8, mut escaped: bool) -> (Option<usize>, bool) {
    for (i, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if b == b'\\' {
            escaped = true;
        } else if b == quote {
            return (Some(i), false);
        }
    }
    (None, escaped)
}
fn line_ending(line: &str) -> (&str, &str) {
    if let Some(body) = line.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, "\n")
    } else {
        (line, "")
    }
}
// Scan prior lines for quote/PEM state, but retain only the requested page.
fn redact_line(
    line: &str,
    quoted: &mut Option<(u8, bool)>,
    pem: &mut bool,
    depth: &mut u32,
    snmp_depth: &mut Option<u32>,
) -> (String, bool) {
    let (body, ending) = line_ending(line);
    if *pem || (body.contains("-----BEGIN ") && body.contains("PRIVATE KEY-----")) {
        let end = body.contains("-----END ") && body.contains("PRIVATE KEY-----");
        *pem = !end;
        return (
            format!(
                "{}[REDACTED]{ending}",
                body.chars()
                    .take_while(|c| c.is_whitespace())
                    .collect::<String>()
            ),
            true,
        );
    }
    if let Some((quote, escaped)) = *quoted {
        let (end, escaped) = closing_quote(body.as_bytes(), quote, escaped);
        *quoted = end.is_none().then_some((quote, escaped));
        let suffix = end.map(|i| &body[i..]).unwrap_or("");
        return (
            format!(
                "{}[REDACTED]{suffix}{ending}",
                body.chars()
                    .take_while(|c| c.is_whitespace())
                    .collect::<String>()
            ),
            true,
        );
    }
    let command_line = body.trim();
    if command_line.eq_ignore_ascii_case("config system snmp community") {
        *depth = depth.saturating_add(1);
        *snmp_depth = Some(*depth);
    } else if command_line
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("config "))
    {
        *depth = depth.saturating_add(1);
    } else if command_line.eq_ignore_ascii_case("end") {
        if *snmp_depth == Some(*depth) {
            *snmp_depth = None;
        }
        *depth = depth.saturating_sub(1);
    }
    let mut words = body.split_whitespace();
    let command = words.next();
    let field = words.next();
    if let (Some(command), Some(field), Some(_)) = (command, field, words.next()) {
        if command.eq_ignore_ascii_case("set")
            && (secret_field(field) || (snmp_depth.is_some() && field.eq_ignore_ascii_case("name")))
        {
            let after_set = body.find(command).unwrap_or(0) + command.len();
            let field_at = after_set + body[after_set..].find(field).unwrap_or(0);
            let value_at = field_at + field.len();
            let prefix_end =
                value_at + body[value_at..].len() - body[value_at..].trim_start().len();
            let value = &body[prefix_end..];
            let quoted_value = if matches!(value.as_bytes().first(), Some(&b'\'') | Some(&b'"')) {
                Some((0, value.as_bytes()[0]))
            } else if value
                .get(..3)
                .is_some_and(|s| s.eq_ignore_ascii_case("ENC"))
            {
                let rest = value[3..].trim_start();
                let at = value.len() - rest.len();
                matches!(rest.as_bytes().first(), Some(&b'\'') | Some(&b'"'))
                    .then_some((at, rest.as_bytes().first().copied().unwrap_or_default()))
            } else {
                None
            };
            if let Some((at, quote)) = quoted_value {
                let (end, escaped) = closing_quote(&value.as_bytes()[at + 1..], quote, false);
                *quoted = end.is_none().then_some((quote, escaped));
                let suffix = end.map(|i| &value[at + i + 2..]).unwrap_or("");
                return (
                    format!("{}[REDACTED]{suffix}{ending}", &body[..prefix_end]),
                    true,
                );
            }
            return (format!("{}[REDACTED]{ending}", &body[..prefix_end]), true);
        }
    }
    let (safe, changed) = redact_url_credentials(body);
    (format!("{safe}{ending}"), changed)
}
fn redact_url_credentials(line: &str) -> (String, bool) {
    let mut ranges = Vec::new();
    for (start, _) in line
        .match_indices("https://")
        .chain(line.match_indices("http://"))
    {
        let host_start = start
            + if line[start..].starts_with("https://") {
                8
            } else {
                7
            };
        let end = line[host_start..]
            .find(|c: char| c.is_whitespace() || c == '\'' || c == '"')
            .map(|n| host_start + n)
            .unwrap_or(line.len());
        let url = &line[host_start..end];
        let authority_end = url.find(['/', '?', '#']).unwrap_or(url.len());
        if let Some(at) = url[..authority_end].rfind('@') {
            ranges.push((host_start, host_start + at));
        }
        if let Some(question) = url.find('?') {
            let query_start = host_start + question + 1;
            let query_end = url.find('#').map(|i| host_start + i).unwrap_or(end);
            let query = &line[query_start..query_end];
            let mut offset = query_start;
            for part in query.split('&') {
                if let Some(eq) = part.find('=') {
                    if secret_field(&part[..eq]) {
                        ranges.push((offset + eq + 1, offset + part.len()));
                    }
                }
                offset += part.len() + 1;
            }
        }
    }
    if ranges.is_empty() {
        return (line.into(), false);
    }
    ranges.sort_unstable();
    let mut safe = String::new();
    let mut pos = 0;
    for (start, end) in ranges {
        if start < pos || end < start {
            continue;
        }
        safe.push_str(&line[pos..start]);
        safe.push_str("[REDACTED]");
        pos = end;
    }
    safe.push_str(&line[pos..]);
    (safe, true)
}

pub(super) fn excerpt(
    source: &str,
    source_start: u64,
    source_end: u64,
    offset: u64,
    binding: &Value,
    key: &str,
    index: usize,
) -> Result<Value, &'static str> {
    let start = source_start
        .checked_sub(1)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(PREVIEW)?;
    let end = usize::try_from(source_end).map_err(|_| PREVIEW)?;
    let offset = usize::try_from(offset).map_err(|_| PREVIEW)?;
    if start >= end || end > source.split_inclusive('\n').count() || offset >= end - start {
        return Err(PREVIEW);
    }
    let mut text = String::new();
    let mut redacted = false;
    let first = start + offset;
    let mut last = first;
    let mut quoted = None;
    let mut pem = false;
    let mut depth = 0;
    let mut snmp_depth = None;
    for (i, line) in source.split_inclusive('\n').enumerate().take(end) {
        if i >= first && i - first >= 80 {
            break;
        }
        let (safe, masked) = redact_line(line, &mut quoted, &mut pem, &mut depth, &mut snmp_depth);
        if i < first {
            continue;
        }
        if safe.len() > 64 * 1024 {
            return Err(PREVIEW);
        }
        if safe.len() > (64 * 1024usize).saturating_sub(text.len()) {
            break;
        }
        text.push_str(&safe);
        redacted |= masked;
        last = i + 1;
    }
    let next = (last < end).then_some((last - start) as u64);
    Ok(
        json!({"binding":binding,"findingKey":key,"exampleIndex":index,"sourceStartLine":source_start,"sourceEndLine":source_end,"startLine":first+1,"endLine":last,"text":text,"redacted":redacted,"nextOffsetLine":next}),
    )
}
