//! Derived labels only: exact structured lesson citations determine numbering.
use super::super::engine::Citation;
use super::{escape_html, escape_markdown};
use pulldown_cmark::{Event, Parser, Tag};
use std::ops::Range;

pub(super) struct Labels {
    pub ids: Vec<String>,
    quotes: Vec<String>,
}

impl Labels {
    pub fn new(citations: &[&Citation]) -> Self {
        let mut result = Self {
            ids: Vec::new(),
            quotes: Vec::new(),
        };
        for citation in citations {
            if !result.ids.contains(&citation.evidence_id) {
                result.ids.push(citation.evidence_id.clone());
            }
            if let Some(quote) = &citation.quote {
                result.quotes.push(quote.clone());
            }
        }
        result
    }

    /// `format`: HTML / Markdown / plain slide prose. Only our own links are emitted.
    pub fn prose(&self, text: &str, format: Format, page: &str) -> String {
        let mut protected: Vec<Range<usize>> = Parser::new(text)
            .into_offset_iter()
            .filter_map(|(event, range)| {
                matches!(
                    event,
                    Event::Start(
                        Tag::CodeBlock(_)
                            | Tag::BlockQuote(_)
                            | Tag::Link { .. }
                            | Tag::Image { .. }
                    ) | Event::Code(_)
                        | Event::Html(_)
                        | Event::InlineHtml(_)
                )
                .then_some(range)
            })
            .collect();
        for quote in &self.quotes {
            protected.extend(
                text.match_indices(quote)
                    .map(|(start, _)| start..start + quote.len()),
            );
        }
        let escape = |s: &str| match format {
            Format::Html => escape_html(s),
            Format::Markdown => escape_markdown(s),
            Format::Plain => s.to_owned(),
        };
        let mut result = String::new();
        let mut copied = 0;
        for (start, _) in text.match_indices('[') {
            if start < copied {
                continue;
            }
            let Some(relative_end) = text[start..].find(']') else {
                continue;
            };
            let end = start + relative_end + 1;
            let id = &text[start + 1..end - 1];
            let Some((uuid, ordinal)) = id.rsplit_once(':') else {
                continue;
            };
            if uuid.len() != 36
                || uuid::Uuid::parse_str(uuid).is_err()
                || ordinal.is_empty()
                || !ordinal.bytes().all(|b| b.is_ascii_digit())
                || protected.iter().any(|r| r.start < end && start < r.end)
            {
                continue;
            }
            result.push_str(&escape(&text[copied..start]));
            if let Some(number) = self.ids.iter().position(|known| known == id).map(|n| n + 1) {
                result.push_str(&match format {
                    Format::Html => {
                        format!("<a href=\"{page}#source-{number}\">Source {number}</a>")
                    }
                    Format::Markdown => format!("[Source {number}]({page}#source-{number})"),
                    Format::Plain => format!("Source {number}"),
                });
            } else {
                result.push_str("Unresolved source");
            }
            copied = end;
        }
        result.push_str(&escape(&text[copied..]));
        result
    }

    pub fn controls(&self, page: &str) -> String {
        self.ids
            .iter()
            .enumerate()
            .map(|(n, _)| {
                let n = n + 1;
                format!("<a href=\"{page}#source-{n}\">Source {n}</a>")
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

#[derive(Clone, Copy)]
pub(super) enum Format {
    Html,
    Markdown,
    Plain,
}

/// Only this exact compiler-owned generic status is redundant with the export banner.
/// Other limitations (including TOC-only grounding) are never inferred or suppressed.
pub(super) fn generic_draft(text: &str) -> bool {
    text == "Native compiler output is an unverified draft. Review every substantive claim against the retained source; source-reference ambiguity is unresolved unless explicitly reviewed."
}
