//! Portable static course export. No imported/generated HTML or code is evaluated.
//!
//! Production seam: `export_course_with_evidence`; resolve ExportCitation entries
//! ONLY from the requested approved course revision, including exact bounded quote
//! validation, BEFORE calling. The caller verifies approval/manifest ownership and
//! required roles against its immutable syllabus; content hashes alone grant no
//! course ownership. Call on a blocking job thread, never while holding the DB lock.
//!
//! Exports generated lesson HTML/escaped Markdown, local MP4/VTT/transcripts,
//! navigation, attributed source locations/warnings/excerpts and hashed manifest.
//! No originals, private source paths, provider configuration, scripts, fonts,
//! executable tools, Tauri runtime or network dependency is included. Markdown
//! content is deliberately literal prose; trusted navigation/media links are local.
//! Incomplete output needs explicit consent and a visible manifest/index warning.
//!
//! Unix directory-FD publication rejects symlinks/traversal. Replacements require
//! a course marker and explicit consent, and preserve the entire old directory in
//! a sibling backup (including user-added files). No recursive deletion. At most
//! 500 lessons/512MiB; non-Unix publication remains honestly unsupported.
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use super::artifacts::ArtifactStore;
use super::engine::{AssetRole, CourseOutput, Lesson, MediaOutput, ValidationState};
use super::store::{Locator, SourceOrigin, SourceWarning};

/// Caller resolves ONLY source links of the immutable approved revision. No originals.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ExportCitation {
    pub evidence_id: String,
    pub source_title: String,
    pub locator: Locator,
    pub origin: SourceOrigin,
    pub warnings: Vec<SourceWarning>,
}

/// Compatibility entry point: evidence-bearing lessons require resolved attribution.
/// Production callers should use export_course_with_evidence.
pub fn export_course(
    assets: &ArtifactStore,
    output: &CourseOutput,
    lessons: &[Lesson],
    media: &[MediaOutput],
    destination: &Path,
    overwrite: bool,
    allow_incomplete: bool,
) -> Result<ExportResult> {
    export_course_with_evidence(
        assets,
        output,
        lessons,
        media,
        &[],
        destination,
        overwrite,
        allow_incomplete,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_course_with_evidence(
    assets: &ArtifactStore,
    output: &CourseOutput,
    lessons: &[Lesson],
    media: &[MediaOutput],
    evidence: &[ExportCitation],
    destination: &Path,
    overwrite: bool,
    allow_incomplete: bool,
) -> Result<ExportResult> {
    export_course_with_reviews(
        assets,
        output,
        lessons,
        media,
        evidence,
        &[],
        destination,
        overwrite,
        allow_incomplete,
    )
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExportPresentation {
    #[default]
    Pages,
    Slides,
    Both,
}

#[path = "export_citations.rs"]
mod citation_labels;
#[path = "export_slides.rs"]
mod slides;

pub fn export_course_with_reviews(
    assets: &ArtifactStore,
    output: &CourseOutput,
    lessons: &[Lesson],
    media: &[MediaOutput],
    evidence: &[ExportCitation],
    reviews: &[super::store::LessonReview],
    destination: &Path,
    overwrite: bool,
    allow_incomplete: bool,
) -> Result<ExportResult> {
    export_course_with_presentation(
        assets,
        output,
        lessons,
        media,
        evidence,
        reviews,
        destination,
        overwrite,
        allow_incomplete,
        ExportPresentation::Pages,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_course_with_presentation(
    assets: &ArtifactStore,
    output: &CourseOutput,
    lessons: &[Lesson],
    media: &[MediaOutput],
    evidence: &[ExportCitation],
    reviews: &[super::store::LessonReview],
    destination: &Path,
    overwrite: bool,
    allow_incomplete: bool,
    presentation: ExportPresentation,
) -> Result<ExportResult> {
    use std::collections::BTreeSet;
    ensure!(
        output.schema_version == 1
            && output.revision > 0
            && !output.course_id.is_empty()
            && !output.approval_id.is_empty()
            && super::engine::valid_hash(&output.fingerprint),
        "Invalid approved output identity"
    );
    ensure!(
        lessons.len() <= 500
            && media.len() <= lessons.len()
            && evidence.len() <= 10000
            && output.assets.len() <= 2502,
        "Export exceeds item limits"
    );
    let mut review_ids = BTreeSet::new();
    ensure!(
        reviews.len() <= lessons.len()
            && reviews.iter().all(|r| {
                r.target.course_id == output.course_id
                    && r.target.revision == output.revision
                    && r.target.approval_id == output.approval_id
                    && r.reviewer == "local_operator"
                    && review_ids.insert(r.target.lesson_id.clone())
            }),
        "Foreign or duplicate lesson review"
    );
    let mut missing = output.missing_outputs.clone();
    if output.validation.state != ValidationState::Passed {
        missing.push("validation_requires_review".into());
    }
    if lessons.is_empty() {
        missing.push("lessons".into());
    }
    let source_bytes = output.assets.iter().try_fold(0u64, |sum, a| {
        sum.checked_add(a.artifact.bytes)
            .ok_or_else(|| anyhow::anyhow!("Export too large"))
    })?;
    ensure!(source_bytes <= MAX_EXPORT_BYTES as u64, "Export too large");
    let mut unique = BTreeSet::new();
    let mut files = BTreeMap::new();
    // Verify every manifest blob, even roles not exported (analysis/coverage).
    // Fail corruption/ownership mismatches even when incomplete export is allowed.
    for asset in &output.assets {
        ensure!(
            unique.insert((format!("{:?}", asset.role), asset.lesson_id.clone())),
            "Duplicate output role"
        );
        asset.artifact.validate()?;
        assets.verify(&asset.artifact.artifact())?;
    }
    let ids: BTreeSet<_> = lessons.iter().map(|l| l.id.as_str()).collect();
    ensure!(
        ids.len() == lessons.len() && media.iter().all(|m| ids.contains(m.lesson_id.as_str())),
        "Duplicate or foreign lesson/media"
    );
    ensure!(
        review_ids.iter().all(|id| ids.contains(id.as_str())),
        "Review lesson not supplied"
    );
    let media_ids: BTreeSet<_> = media.iter().map(|m| m.lesson_id.as_str()).collect();
    ensure!(media_ids.len() == media.len(), "Duplicate media");
    for asset in &output.assets {
        if let Some(id) = &asset.lesson_id {
            ensure!(ids.contains(id.as_str()), "Manifest lesson not supplied");
            if matches!(
                asset.role,
                AssetRole::Video | AssetRole::Captions | AssetRole::Transcript
            ) && !media_ids.contains(id.as_str())
            {
                missing.push(format!("media:{id}"));
            }
        } else {
            ensure!(
                matches!(asset.role, AssetRole::Coverage | AssetRole::Analysis),
                "Lesson output needs lesson ownership"
            );
        }
    }
    let mut attribution = BTreeMap::new();
    for entry in evidence {
        ensure!(
            !entry.evidence_id.is_empty()
                && entry.source_title.len() <= 512
                && !entry.source_title.trim().is_empty()
                && attribution
                    .insert(entry.evidence_id.as_str(), entry)
                    .is_none(),
            "Invalid resolved citation"
        );
        match &entry.origin {
            SourceOrigin::Local { display_name } => ensure!(
                !display_name.is_empty()
                    && !display_name.contains(['/', '\\'])
                    && display_name.len() <= 512,
                "Citation must not expose private paths"
            ),
            SourceOrigin::Web { display_url, .. } => {
                let url = url::Url::parse(display_url)?;
                ensure!(
                    matches!(url.scheme(), "https" | "http")
                        && url.host_str().is_some()
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none(),
                    "Unsafe citation URL"
                );
            }
        }
    }
    let mut index = String::from("<h1>Course</h1><p>Offline learning material. Automated checks do not guarantee factual correctness.</p><ol>");
    let mut markdown_index = String::from("# Course\n\n");
    for (number, lesson) in lessons.iter().enumerate() {
        let asset = output
            .assets
            .iter()
            .find(|a| a.role == AssetRole::Lesson && a.lesson_id.as_ref() == Some(&lesson.id))
            .ok_or_else(|| anyhow::anyhow!("Lesson lacks owned output binding"))?;
        ensure!(
            asset.artifact.bytes <= 256 * 1024 && asset.mime == "application/json",
            "Lesson exceeds bounded JSON contract"
        );
        let saved: Lesson =
            serde_json::from_slice(&super::media::read_asset(assets, &asset.artifact)?)?;
        ensure!(
            &saved == lesson && lesson.schema_version == 1,
            "Lesson differs from bound artifact"
        );
        let name = format!("lesson-{:03}", number + 1);
        let title = escape_html(&lesson.title);
        index.push_str(&match presentation {
            ExportPresentation::Pages => format!("<li><a href=\"{name}.html\">{title}</a></li>"),
            ExportPresentation::Slides => format!("<li><a href=\"{name}.slides.html\">{title} — Slides</a> · <a href=\"{name}.html\">Reading fallback</a></li>"),
            ExportPresentation::Both => format!("<li>{title} · <a href=\"{name}.html\">Read</a> · <a href=\"{name}.slides.html\">Slides</a></li>"),
        });
        markdown_index.push_str(&format!(
            "- [{}]({name}.md)\n",
            escape_markdown(&lesson.title)
        ));
        let mut body = format!("<nav><a href=\"index.html\">Course</a> · <a href=\"{name}.md\">Markdown</a></nav><h1>{}</h1>",escape_html(&lesson.title));
        let mut md = format!(
            "[Course](index.md)\n\n# {}\n\n",
            escape_markdown(&lesson.title)
        );
        let review = reviews.iter().find(|r| r.target.lesson_id == lesson.id);
        if let Some(review) = review {
            ensure!(
                review.target.lesson_sha256 == asset.artifact.sha256,
                "Review belongs to different lesson content"
            );
        }
        if lesson.prompt_version == "courses-native-1" {
            if let Some(review) =
                review.filter(|r| r.decision == super::store::ReviewDecision::Accepted)
            {
                let label = format!("Source reviewed by local operator at {}. This records explicit source comparison, not automated factual certification.",review.created_at);
                body.push_str(&format!("<p>{}</p>", escape_html(&label)));
                md.push_str(&format!("{}\n\n", escape_markdown(&label)));
            } else {
                missing.push(format!("{}:support_review", lesson.id));
                body.push_str("<p>UNVERIFIED DRAFT — source review or correction is required.</p>");
                md.push_str("UNVERIFIED DRAFT — source review or correction is required.\n\n");
            }
        }
        let citations: Vec<_> = lesson
            .citations
            .iter()
            .chain(lesson.worked_examples.iter().flat_map(|e| &e.citations))
            .chain(lesson.diagrams.iter().flat_map(|d| &d.citations))
            .chain(
                media
                    .iter()
                    .filter(|m| m.lesson_id == lesson.id)
                    .flat_map(|m| &m.citations),
            )
            .collect();
        let labels = citation_labels::Labels::new(&citations);
        let reading_page = format!("{name}.html");
        let mut sections = Vec::new();
        let mut prose = |title: &str, text: &str, markdown: bool, references: bool| {
            sections.push((
                title.to_owned(),
                if references {
                    labels.prose(text, citation_labels::Format::Plain, "")
                } else {
                    text.to_owned()
                },
                markdown,
            ));
            body.push_str(&format!(
                "<h2>{}</h2><pre>{}</pre>",
                escape_html(title),
                if references {
                    labels.prose(text, citation_labels::Format::Html, "")
                } else {
                    escape_html(text)
                }
            ));
            md.push_str(&format!(
                "## {}\n\n{}\n\n",
                escape_markdown(title),
                if references {
                    labels.prose(text, citation_labels::Format::Markdown, &reading_page)
                } else {
                    escape_markdown(text)
                }
            ));
        };
        prose("Objectives", &lesson.objectives.join("\n"), false, true);
        prose("Explanation", &lesson.explanation_markdown, true, true);
        for example in &lesson.worked_examples {
            let text = format!(
                "{}{}\nResult: {}",
                if example.hypothetical {
                    "Hypothetical illustration\n"
                } else {
                    ""
                },
                example
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(i, s)| format!("{}. {}", i + 1, s))
                    .collect::<Vec<_>>()
                    .join("\n"),
                example.result
            );
            prose(&example.title, &text, false, true);
        }
        for diagram in &lesson.diagrams {
            prose(&diagram.title, &diagram.body, false, false);
        }
        for (title, entries) in [
            ("Misconceptions", &lesson.misconceptions),
            ("Conflicts", &lesson.conflicts),
            ("Limitations", &lesson.limitations),
        ] {
            let entries: Vec<_> = entries
                .iter()
                .filter(|text| {
                    !(title == "Limitations"
                        && lesson.prompt_version == "courses-native-1"
                        && citation_labels::generic_draft(text))
                })
                .map(String::as_str)
                .collect();
            if !entries.is_empty() {
                prose(title, &entries.join("\n"), false, true);
            }
        }
        let mut source_html = String::new();
        let mut source_quotes: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for citation in &citations {
            ensure!(
                citation
                    .quote
                    .as_ref()
                    .is_none_or(|q| !q.is_empty() && q.len() <= 2048),
                "Invalid bounded citation quote"
            );
            let quotes = source_quotes.entry(&citation.evidence_id).or_default();
            if let Some(quote) = citation.quote.as_deref() {
                if !quotes.contains(&quote) {
                    quotes.push(quote);
                }
            }
        }
        for (index, evidence_id) in labels.ids.iter().enumerate() {
            let source_number = index + 1;
            let resolved = attribution.get(evidence_id.as_str()).ok_or_else(|| {
                anyhow::anyhow!("Resolved revision citation attribution required")
            })?;
            let origin = match &resolved.origin {
                SourceOrigin::Local { display_name } => display_name.as_str(),
                SourceOrigin::Web { display_url, .. } => display_url.as_str(),
            };
            let text = format!(
                "{}\n{}\nLocation: {}\nWarnings: {}{}",
                resolved.source_title,
                origin,
                serde_json::to_string(&resolved.locator)?,
                serde_json::to_string(&resolved.warnings)?,
                source_quotes
                    .get(evidence_id.as_str())
                    .into_iter()
                    .flatten()
                    .map(|quote| format!("\nExact excerpt: {quote}"))
                    .collect::<String>()
            );
            source_html.push_str(&format!("<details id=\"source-{source_number}\"><summary>Source {source_number} — {}</summary><pre>{}</pre><details><summary>Technical details</summary><pre>Evidence ID: {}</pre></details></details>", escape_html(&resolved.source_title), escape_html(&text), escape_html(evidence_id)));
            md.push_str(&format!("## Source\n\n[Source {source_number}]({reading_page}#source-{source_number})\n\n{}\n\n", escape_markdown(&text)));
        }
        if !source_html.is_empty() {
            let note = if lesson.prompt_version == "courses-native-1" {
                "Retained source references are navigation excerpts, not verified support for individual claims."
            } else {
                "Exact retained citation excerpts; automated checks do not certify factual correctness."
            };
            body.push_str(&format!("<p>{note} {}</p><details class=\"course-sources\"><summary>Sources and evidence</summary>{source_html}</details>", labels.controls("")));
            md.push_str(&format!("{}\n\n", escape_markdown(note)));
        }
        if let Some(video) = media.iter().find(|m| m.lesson_id == lesson.id) {
            super::media::validate_output(assets, video)?;
            for (role, reference, mime, extension) in [
                (AssetRole::Video, &video.video, "video/mp4", "mp4"),
                (AssetRole::Captions, &video.captions, "text/vtt", "vtt"),
                (
                    AssetRole::Transcript,
                    &video.transcript,
                    "text/plain",
                    "txt",
                ),
            ] {
                ensure!(
                    output.assets.iter().any(|a| a.role == role
                        && a.lesson_id.as_ref() == Some(&lesson.id)
                        && a.artifact == *reference
                        && a.mime == mime),
                    "Media lacks exact owned output binding"
                );
                add_file(
                    &mut files,
                    format!("{name}.{extension}"),
                    super::media::read_asset(assets, reference)?,
                )?;
            }
            // file:// tracks have opaque origins in browsers. Embed the verified,
            // <=128KiB VTT while retaining the separate file for external players.
            let caption_bytes = files
                .get(&format!("{name}.vtt"))
                .context("Missing verified captions")?;
            let mut caption_url = String::with_capacity(32 + caption_bytes.len() * 3);
            caption_url.push_str("data:text/vtt;charset=utf-8,");
            for byte in caption_bytes {
                write!(&mut caption_url, "%{byte:02X}")?;
            }
            body.push_str(&format!("<h2>Narrated video</h2><video controls preload=\"metadata\"><source src=\"{name}.mp4\" type=\"video/mp4\"><track kind=\"captions\" src=\"{caption_url}\" srclang=\"en\" label=\"English\" default></video><p><a href=\"{name}.txt\">Transcript</a> · <a href=\"{name}.vtt\">Captions</a></p>"));
            md.push_str(&format!(
                "[Video]({name}.mp4) · [Transcript]({name}.txt) · [Captions]({name}.vtt)\n"
            ));
        }
        if number > 0 {
            body.push_str(&format!(
                "<a href=\"lesson-{number:03}.html\">Previous</a> "
            ));
        }
        if number + 1 < lessons.len() {
            body.push_str(&format!(
                "<a href=\"lesson-{:03}.html\">Next</a>",
                number + 2
            ));
        }
        if presentation != ExportPresentation::Pages {
            let status = if lesson.prompt_version == "courses-native-1" {
                match review {
                    Some(r) if r.decision == super::store::ReviewDecision::Accepted => format!("Underlying lesson source reviewed by local operator at {}. Not automated factual certification.", r.created_at),
                    Some(r) => format!("UNVERIFIED DRAFT — needs correction. Local operator review at {}.", r.created_at),
                    None => "UNVERIFIED DRAFT — needs source review.".to_owned(),
                }
            } else {
                "Historical saved lesson validation; not re-certified by the native compiler."
                    .to_owned()
            };
            let provenance = format!(
                "Course {} · revision {} · lesson {} · SHA-256 {}",
                output.course_id, output.revision, lesson.id, asset.artifact.sha256
            );
            add_file(
                &mut files,
                format!("{name}.slides.html"),
                slides::render(
                    &lesson.title,
                    &name,
                    &sections,
                    &source_html,
                    &status,
                    &provenance,
                    &labels.controls(&reading_page),
                )
                .into_bytes(),
            )?;
            body.push_str(&format!(
                "<p><a href=\"{name}.slides.html\">Slides — derived presentation</a></p>"
            ));
        }
        add_file(
            &mut files,
            format!("{name}.html"),
            html_page(&lesson.title, &body).into_bytes(),
        )?;
        add_file(&mut files, format!("{name}.md"), md.into_bytes())?;
    }
    missing.sort();
    missing.dedup();
    ensure!(
        allow_incomplete || missing.is_empty(),
        "Course incomplete; explicit incomplete export required"
    );
    let warning = if missing.is_empty() {
        String::new()
    } else {
        format!(
            "<p class=\"warning\">INCOMPLETE EXPORT: {}</p>",
            escape_html(&missing.join(", "))
        )
    };
    index.push_str("</ol><p><a href=\"index.md\">Markdown index</a> · <a href=\"manifest.json\">Manifest</a></p>");
    add_file(
        &mut files,
        "index.html".into(),
        html_page("Course", &(warning + &index)).into_bytes(),
    )?;
    if !missing.is_empty() {
        markdown_index = format!(
            "INCOMPLETE EXPORT: {}\n\n{}",
            escape_markdown(&missing.join(", ")),
            markdown_index
        );
    }
    add_file(&mut files, "index.md".into(), markdown_index.into_bytes())?;
    let manifest_files: Vec<_> = files.iter().map(|(name,data)| { use sha2::{Digest,Sha256}; serde_json::json!({"name":name,"bytes":data.len(),"sha256":hex::encode(Sha256::digest(data))}) }).collect();
    add_file(
        &mut files,
        "manifest.json".into(),
        serde_json::to_vec_pretty(
            &serde_json::json!({"schema_version":1,"course_id":output.course_id,"revision":output.revision,"approval_id":output.approval_id,"fingerprint":output.fingerprint,"incomplete":!missing.is_empty(),"missing_outputs":missing,"originals_included":false,"presentation":presentation,"source_reviews":reviews,"files":manifest_files}),
        )?,
    )?;
    let directory_label = publish_bundle(files, destination, overwrite)?;
    Ok(ExportResult {
        directory_label,
        missing_outputs: missing,
    })
}

const MARKER: &str = ".terminai-course-export";
const MAX_EXPORT_BYTES: usize = 512 * 1024 * 1024;
fn add_file(files: &mut BTreeMap<String, Vec<u8>>, name: String, data: Vec<u8>) -> Result<()> {
    // ponytail: O(n²) accounting is bounded to <=2504 generated entries; stream if raised.
    let total = files.values().map(Vec::len).sum::<usize>();
    ensure!(
        data.len() <= MAX_EXPORT_BYTES.saturating_sub(total),
        "Export too large"
    );
    ensure!(files.insert(name, data).is_none(), "Duplicate export entry");
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ExportResult {
    pub directory_label: String,
    pub missing_outputs: Vec<String>,
}

pub(crate) fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Keep generated Markdown as literal prose, not executable HTML or active URLs.
pub(crate) fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_{}[]()#+-.!|>".contains(c) {
            out.push('\\');
        }
        match c {
            '<' => out.push_str("&lt;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn html_page(title: &str, body: &str) -> String {
    format!("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; media-src 'self' data:; img-src 'none'; base-uri 'none'; form-action 'none'\"><title>{}</title><style>body{{font:18px/1.6 system-ui,sans-serif;max-width:72ch;margin:2rem auto;padding:0 16px;background:#fff;color:#18212b}}pre{{white-space:pre-wrap;overflow-wrap:anywhere;font:inherit}}video{{width:100%}}a{{color:#164fa0}}.warning{{border:2px solid #8a4b00;padding:1rem}}</style><body>{}</body></html>", escape_html(title), body)
}

/// All names are generated by the exporter, never lesson IDs or source paths.
/// Replaced exports are retained as sibling backups; never recursively delete a
/// user-selected directory, even one carrying our marker.
pub(crate) fn publish_bundle(
    files: BTreeMap<String, Vec<u8>>,
    destination: &Path,
    overwrite: bool,
) -> Result<String> {
    ensure!(
        files.contains_key("index.html") && files.contains_key("manifest.json"),
        "Incomplete export bundle"
    );
    let mut total = 0usize;
    for (name, data) in &files {
        ensure!(
            !name.is_empty()
                && name.len() <= 128
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && name != "."
                && name != ".."
                && name != MARKER,
            "Invalid export entry"
        );
        total = total
            .checked_add(data.len())
            .ok_or_else(|| anyhow::anyhow!("Export is too large"))?;
        ensure!(total <= MAX_EXPORT_BYTES, "Export is too large");
    }
    #[cfg(unix)]
    {
        unix::publish(files, destination, overwrite)
    }
    #[cfg(not(unix))]
    {
        let _ = (files, destination, overwrite);
        bail!("Safe course export requires Unix directory handles")
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::CString;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    fn component(value: &std::ffi::OsStr) -> Result<CString> {
        Ok(CString::new(value.as_bytes())?)
    }
    fn open_dir(parent: &File, name: &CString) -> Result<File> {
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        ensure!(fd >= 0, "Export directory is unavailable or unsafe");
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    fn rename_exclusive(parent: &File, from: &CString, to: &CString) -> Result<()> {
        #[cfg(target_os = "macos")]
        let result = unsafe {
            libc::renameatx_np(
                parent.as_raw_fd(),
                from.as_ptr(),
                parent.as_raw_fd(),
                to.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                parent.as_raw_fd(),
                from.as_ptr(),
                parent.as_raw_fd(),
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let result = -1;
        ensure!(
            result == 0,
            "Export destination exists or atomic publication is unavailable"
        );
        Ok(())
    }
    fn write_file(dir: &File, name: &str, data: &[u8]) -> Result<()> {
        let name = CString::new(name)?;
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        ensure!(fd >= 0, "Cannot stage export file");
        let mut file = unsafe { File::from_raw_fd(fd) };
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    }
    pub(super) fn publish(
        files: BTreeMap<String, Vec<u8>>,
        destination: &Path,
        overwrite: bool,
    ) -> Result<String> {
        ensure!(
            destination.is_absolute(),
            "Choose an absolute export destination"
        );
        let mut components = destination.components();
        ensure!(
            matches!(components.next(), Some(Component::RootDir)),
            "Invalid export destination"
        );
        let mut parent = File::open("/")?;
        let parts: Vec<_> = components.collect();
        ensure!(!parts.is_empty(), "Cannot export over filesystem root");
        for part in &parts[..parts.len() - 1] {
            let Component::Normal(name) = part else {
                bail!("Export path traversal is prohibited")
            };
            parent = open_dir(&parent, &component(name)?)?;
        }
        let Component::Normal(label) = parts[parts.len() - 1] else {
            bail!("Invalid export directory name")
        };
        let target = component(label)?;
        // lstat through the anchored parent distinguishes absence from symlinks.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        let exists = unsafe {
            libc::fstatat(
                parent.as_raw_fd(),
                target.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } == 0;
        if !exists {
            ensure!(
                std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound,
                "Cannot inspect export destination"
            );
        }
        if exists {
            ensure!(
                overwrite,
                "Export destination exists; explicit overwrite required"
            );
            let old = open_dir(&parent, &target)?;
            let marker = CString::new(MARKER)?;
            let fd = unsafe {
                libc::openat(
                    old.as_raw_fd(),
                    marker.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            ensure!(fd >= 0, "Only an existing course export may be replaced");
            let mut marker = unsafe { File::from_raw_fd(fd) };
            ensure!(
                marker.metadata()?.is_file()
                    && marker.metadata()?.len() == b"terminai-course-export-v1\n".len() as u64,
                "Invalid course export marker"
            );
            let mut text = String::new();
            marker.read_to_string(&mut text)?;
            ensure!(
                text == "terminai-course-export-v1\n",
                "Invalid course export marker"
            );
        }
        let stage = CString::new(format!(".course-stage-{}", uuid::Uuid::new_v4()))?;
        ensure!(
            unsafe { libc::mkdirat(parent.as_raw_fd(), stage.as_ptr(), 0o700) } == 0,
            "Cannot create export stage"
        );
        let dir = open_dir(&parent, &stage)?;
        let staged_names: Vec<_> = files
            .keys()
            .cloned()
            .chain(std::iter::once(MARKER.to_owned()))
            .collect();
        let mut published = false;
        let result = (|| -> Result<()> {
            for (name, data) in &files {
                write_file(&dir, name, data)?;
            }
            write_file(&dir, MARKER, b"terminai-course-export-v1\n")?;
            dir.sync_all()?;
            if exists {
                // Preserve ALL old bytes, including unrelated user-added files.
                let backup = CString::new(format!(".course-backup-{}", uuid::Uuid::new_v4()))?;
                rename_exclusive(&parent, &target, &backup)?;
                if let Err(error) = rename_exclusive(&parent, &stage, &target) {
                    let _ = rename_exclusive(&parent, &backup, &target);
                    return Err(error);
                }
            } else {
                rename_exclusive(&parent, &stage, &target)?;
            }
            published = true;
            parent.sync_all()?;
            Ok(())
        })();
        if result.is_err() && !published {
            // Delete only fixed, exclusively created files through OUR stage FD.
            for name in staged_names {
                if let Ok(name) = CString::new(name) {
                    unsafe {
                        libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0);
                    }
                }
            }
            unsafe {
                libc::unlinkat(parent.as_raw_fd(), stage.as_ptr(), libc::AT_REMOVEDIR);
            }
        }
        result?;
        Ok(label.to_string_lossy().into_owned())
    }
}
