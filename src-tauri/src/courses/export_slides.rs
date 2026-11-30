//! Deterministic presentation of saved prose. No summarization or model calls.
use super::escape_html;
use base64::Engine;
use pulldown_cmark::{html, Event, Options, Parser, Tag, TagEnd};
use sha2::{Digest, Sha256};

// Keep Markdown structure, but never enable raw HTML, active links or images.
fn markdown(text: &str) -> String {
    let events = Parser::new_ext(text, Options::ENABLE_TABLES).filter_map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Some(Event::Text(text)),
        Event::Start(
            Tag::Link {
                dest_url, title, ..
            }
            | Tag::Image {
                dest_url, title, ..
            },
        ) => Some(Event::Text(
            format!(
                "[{}{}] ",
                dest_url,
                if title.is_empty() {
                    String::new()
                } else {
                    format!(" — {title}")
                }
            )
            .into(),
        )),
        Event::End(TagEnd::Link | TagEnd::Image) => None,
        other => Some(other),
    });
    let mut body = String::new();
    html::push_html(&mut body, events);
    body
}

/// Split between Markdown blocks or sentences in long prose; code/tables/lists stay atomic.
/// ponytail: oversized atomic blocks scroll rather than truncating or rewriting them.
fn chunks(text: &str, is_markdown: bool) -> Vec<&str> {
    let mut boundaries = vec![0];
    if is_markdown {
        let mut depth = 0usize;
        let mut paragraph_start = None;
        let mut sentence_boundaries = Vec::new();
        for (event, range) in Parser::new_ext(text, Options::ENABLE_TABLES).into_offset_iter() {
            match event {
                Event::Start(tag) => {
                    if depth == 0 && matches!(tag, Tag::Paragraph) {
                        paragraph_start = Some(range.start);
                    }
                    depth += 1;
                }
                Event::End(tag) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        if tag == TagEnd::Paragraph {
                            if let Some(start) = paragraph_start.take() {
                                // Sentence boundaries only in long prose, never inside code/tables/lists.
                                if text[start..range.end].split_whitespace().count() > 100 {
                                    boundaries.extend(sentence_boundaries.iter().copied());
                                }
                            }
                        }
                        boundaries.push(range.end);
                        sentence_boundaries.clear();
                    }
                }
                Event::Text(_) if depth == 1 && paragraph_start.is_some() => {
                    sentence_boundaries.extend(
                        text[range.clone()]
                            .match_indices(". ")
                            .map(|(offset, _)| range.start + offset + 2),
                    );
                }
                _ if depth == 0 => boundaries.push(range.end),
                _ => {}
            }
        }
    } else {
        let mut offset = 0;
        for line in text.split_inclusive('\n') {
            offset += line.len();
            boundaries.push(offset);
        }
    }
    boundaries.push(text.len());
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut result = Vec::new();
    let mut start = 0;
    let mut end = 0;
    for boundary in boundaries.into_iter().skip(1) {
        if end > start
            && (text[start..boundary].split_whitespace().count() > 90
                || text[start..boundary].chars().count() > 750)
        {
            result.push(&text[start..end]);
            start = end;
        }
        end = boundary;
    }
    if end > start {
        result.push(&text[start..end]);
    }
    if result.is_empty() {
        result.push(text);
    }
    result
}

pub(super) fn render(
    title: &str,
    name: &str,
    sections: &[(String, String, bool)],
    sources: &str,
    status: &str,
    provenance: &str,
    source_controls: &str,
) -> String {
    let mut slides = String::new();
    let mut count = 0;
    for (heading, text, is_markdown) in sections {
        for (part, chunk) in chunks(text, *is_markdown).iter().enumerate() {
            count += 1;
            let heading = escape_html(&if part == 0 {
                heading.clone()
            } else {
                format!("{heading} — continued {}", part + 1)
            });
            let content = if *is_markdown {
                markdown(chunk)
            } else {
                format!("<pre>{}</pre>", escape_html(chunk))
            };
            slides.push_str(&format!("<section class=\"slide\" data-title=\"{heading}\" role=\"group\" aria-roledescription=\"slide\" {}><h2 tabindex=\"-1\">{heading}</h2><div class=\"content\" tabindex=\"0\" role=\"region\" aria-label=\"Slide content; scroll if needed\">{content}<p class=\"source-navigation\">{source_controls}</p></div><p class=\"small overflow-note\">Scroll inside this slide if needed. All saved content is retained.</p></section>", if count == 1 { "" } else { "hidden" }));
        }
    }
    let script = include_str!("export_slides.js");
    let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script.as_bytes()));
    let css = include_str!("export_slides.css");
    let title = escape_html(title);
    let status = escape_html(status);
    let provenance = escape_html(provenance);
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-{hash}'; style-src 'unsafe-inline'; connect-src 'none'; img-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'"><title>{title} — Slides</title><style>{css}</style></head><body>
<header><p class="course-name">{title}</p><button class="draft" id="review-status" aria-haspopup="dialog">Derived presentation · Underlying lesson review</button></header>
<p class="review-label">Draft slide presentation — not independently reviewed. {status}</p>
<main class="stage" aria-label="Lesson slides">{slides}</main>
<footer><div class="navigation"><button id="previous" aria-label="Previous slide" disabled>Previous</button><span id="counter" class="counter" aria-live="polite" aria-atomic="true">1 of {count}</span><button id="next" class="next" aria-label="Next slide">Next</button><select id="jump" aria-label="Go to slide"></select></div><div class="tools"><button id="source-button" aria-haspopup="dialog">Sources</button><button id="fullscreen">Fullscreen</button><a class="reading" href="{name}.html">Reading-page version</a> · <a class="reading" href="index.html">Course</a></div></footer>
<p class="keys">Left / Right or Page Up / Page Down · Home / End · F for fullscreen. Oversized blocks scroll; nothing is omitted.</p><p id="message" role="status" hidden></p>
<dialog id="sources" aria-labelledby="sources-title"><div class="dialog-head"><h2 id="sources-title">Sources and review status</h2><button id="close-sources" aria-label="Close sources">Close</button></div><div class="dialog-body"><p>Derived presentation of saved lesson content, not a summary or new AI authorship. Refer to the underlying lesson review; these slides are not independently reviewed.</p><p>{status}</p><p>{provenance}</p><p>Exact saved citation excerpts only, not entire original source documents. Source controls are navigation excerpts, not verified support for individual claims. Reading or changing presentation does not accept or regenerate any lesson.</p><details class="course-sources"><summary>Sources and evidence</summary>{sources}</details></div></dialog>
<noscript><p>Use the <a href="{name}.html">reading-page version</a> when JavaScript is unavailable.</p></noscript><script>{script}</script></body></html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splitting_retains_every_byte_and_unsafe_markdown_is_inert() {
        let text = format!("# Heading\n\n{}\n\n```html\n<script>bad()</script>\n```\n\n| A | B |\n|---|---|\n| one | two |\n", "A qualified sentence. ".repeat(120));
        assert_eq!(chunks(&text, true).concat(), text);
        assert!(chunks(&text, true).len() > 3);
        let diagram = "a --> b\n  |    |\n  c <--d\n".repeat(100);
        assert_eq!(chunks(&diagram, false).concat(), diagram);
        let code = format!("```text\n{}\n```", "atomic code. ".repeat(200));
        assert_eq!(chunks(&code, true).len(), 1);
        let rendered = markdown("<script>bad()</script>\n\n<rpc><get/></rpc>\n\n[x](javascript:bad \"Keep the condition\") ![alt](https://remote.invalid/a \"Diagram qualifier\") **safe**");
        for retained in [
            "javascript:bad",
            "Keep the condition",
            "https://remote.invalid/a",
            "Diagram qualifier",
            "alt",
            "&lt;rpc&gt;&lt;get/&gt;&lt;/rpc&gt;",
        ] {
            assert!(
                rendered.contains(retained),
                "Dropped instructional content: {retained}"
            );
        }
        assert!(!rendered.contains("<script>"));
        assert!(!rendered.contains("href="));
        assert!(!rendered.contains("<img"));
        assert!(rendered.contains("<strong>safe</strong>"));
        assert!(rendered.contains("&lt;script&gt;"));
    }
}
