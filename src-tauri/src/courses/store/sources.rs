//! Immutable evidence DATA only. Importer must verify the original snapshot through
//! ArtifactStore before attachment; this repository never opens paths or executes text.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Pdf,
    Txt,
    Md,
    Html,
    Docx,
    Pptx,
    Xlsx,
    Audio,
    Video,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceOrigin {
    Local {
        display_name: String,
    },
    Web {
        display_url: String,
        origin_hash: String,
        query_omitted: bool,
        fetched_at: String,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceWarning {
    NonTextContent,
    UnstructuredTables,
    SpreadsheetFormulasNotEvaluated,
    MachineTranscript,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceDraft {
    pub title: String,
    pub kind: SourceKind,
    pub origin: SourceOrigin,
    pub sha256: String,
    pub bytes: u64,
    pub extractor_version: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<SourceWarning>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Locator {
    Pdf { page: u32 },
    PdfPages { pages: Vec<u32> },
    Lines { start: u32, end: u32 },
    Html { block: u32, heading: Option<String> },
    Document { block: u32, heading: Option<String> },
    Slide { slide: u32 },
    Sheet { index: u32, name: String },
    Time { start_ms: u64, end_ms: u64 },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionStatus {
    Ready,
    NoText,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSection {
    pub ordinal: u32,
    pub locator: Locator,
    pub status: SectionStatus,
    pub text: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceQuality {
    Ready,
    Partial,
    NoText,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRecord {
    pub id: String,
    pub metadata: SourceDraft,
    pub quality: SourceQuality,
    pub sections: u32,
}
impl SourceRecord {
    /// Stable evidence key; resolve only ordinals present in get_source_sections.
    pub fn evidence_id(&self, ordinal: u32) -> String {
        format!("{}:{ordinal}", self.id)
    }
}
fn label(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}
fn hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn validate(d: &SourceDraft, sections: &[SourceSection]) -> Result<(String, SourceQuality)> {
    ensure!(
        label(&d.title, 512) && label(&d.extractor_version, 128),
        "bounded source title/extractor required"
    );
    ensure!(
        hash(&d.sha256) && d.bytes > 0 && d.bytes <= 256 * 1024 * 1024,
        "invalid source hash/size"
    );
    ensure!(
        d.warnings.len() <= 3
            && d.warnings
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == d.warnings.len(),
        "invalid repeated source warnings"
    );
    match &d.origin {
        SourceOrigin::Local { display_name } => {
            ensure!(
                label(display_name, 512)
                    && !display_name.contains(['/', '\\'])
                    && display_name != "."
                    && display_name != "..",
                "local display name must be a basename"
            );
        }
        SourceOrigin::Web {
            display_url,
            origin_hash,
            fetched_at,
            ..
        } => {
            ensure!(
                label(display_url, 2048) && hash(origin_hash),
                "invalid web origin"
            );
            let url = url::Url::parse(display_url).context("invalid display URL")?;
            ensure!(
                matches!(url.scheme(), "http" | "https")
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "display URL must be HTTP(S) without credentials/query/fragment"
            );
            let timestamp =
                chrono::DateTime::parse_from_rfc3339(fetched_at).context("invalid fetched_at")?;
            ensure!(
                fetched_at.len() <= 40 && timestamp.offset().local_minus_utc() == 0,
                "fetched_at must be ISO UTC"
            );
        }
    };
    ensure!(
        !sections.is_empty() && sections.len() <= 10000,
        "source requires 1..10000 sections"
    );
    let mut total = 0usize;
    let mut ready = 0usize;
    let mut has_text = false;
    let mut previous_anchor = (0, 0);
    for (i, s) in sections.iter().enumerate() {
        ensure!(
            s.ordinal as usize == i,
            "section ordinals must be contiguous from zero"
        );
        let (start, end) = match (&d.kind, &s.locator) {
            (SourceKind::Pdf, Locator::Pdf { page }) => {
                ensure!(*page <= 2000, "PDF page exceeds limit");
                (u64::from(*page), u64::from(*page))
            }
            (SourceKind::Pdf, Locator::PdfPages { pages }) => {
                ensure!(
                    (2..=2000).contains(&pages.len())
                        && pages.windows(2).all(|p| p[0] < p[1])
                        && pages[0] > 0
                        && pages[pages.len() - 1] <= 2000,
                    "PDF pages must be sorted unique physical pages"
                );
                (u64::from(pages[0]), u64::from(pages[pages.len() - 1]))
            }
            (SourceKind::Txt | SourceKind::Md, Locator::Lines { start, end }) => {
                (u64::from(*start), u64::from(*end))
            }
            (SourceKind::Docx, Locator::Document { block, heading })
            | (SourceKind::Html, Locator::Html { block, heading }) => {
                ensure!(
                    heading.as_ref().is_none_or(|h| label(h, 512)),
                    "invalid HTML heading"
                );
                (u64::from(*block), u64::from(*block))
            }
            (SourceKind::Pptx, Locator::Slide { slide }) => (u64::from(*slide), u64::from(*slide)),
            (SourceKind::Xlsx, Locator::Sheet { index, name }) => {
                ensure!(label(name, 512), "invalid worksheet name");
                (u64::from(*index), u64::from(*index))
            }
            (SourceKind::Audio | SourceKind::Video, Locator::Time { start_ms, end_ms }) => {
                (*start_ms, *end_ms)
            }
            _ => bail!("locator does not match source kind"),
        };
        if matches!(d.kind, SourceKind::Audio | SourceKind::Video) {
            ensure!(
                end > start && start >= previous_anchor.0,
                "time ranges must have end > start and nondecreasing starts"
            );
        } else {
            ensure!(
                start > 0
                    && end >= start
                    && start >= previous_anchor.0
                    && (d.kind == SourceKind::Pdf || end >= previous_anchor.1),
                "physical anchors must be positive and nondecreasing"
            );
        }
        // Large physical units may span multiple bounded sections with the same anchor.
        previous_anchor = (start, end);
        ensure!(s.text.len() <= 32 * 1024, "section text exceeds 32 KiB");
        total += s.text.len();
        ensure!(total <= 16 * 1024 * 1024, "source text exceeds 16 MiB");
        match s.status {
            SectionStatus::Ready => {
                ensure!(!s.text.is_empty(), "ready section requires nonempty bytes");
                has_text |= !s.text.trim().is_empty();
                ready += 1;
            }
            SectionStatus::NoText => ensure!(s.text.is_empty(), "no_text section must be empty"),
        }
    }
    // No OCR implied: retain empty PDF pages, but reject entirely unextractable inputs.
    ensure!(has_text, "source contains no extractable text");
    // Snapshot metadata is immutable too; blob deduplication belongs to ArtifactStore.
    let identity = format!("{:x}", Sha256::digest(serde_json::to_vec(d)?));
    Ok((
        identity,
        if ready == sections.len() && d.warnings.is_empty() {
            SourceQuality::Ready
        } else {
            SourceQuality::Partial
        },
    ))
}
pub(super) fn copy_revision_sources(conn: &Connection, id: &str, old: i64, new: i64) -> Result<()> {
    conn.execute("INSERT INTO course_revision_sources SELECT course_id,?3,source_id FROM course_revision_sources WHERE course_id=?1 AND revision=?2", params![id,old,new])?;
    Ok(())
}
fn source(conn: &Connection, id: &str) -> Result<SourceRecord> {
    let body: String = conn
        .query_row("SELECT body FROM course_sources WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .optional()?
        .context("source not found")?;
    serde_json::from_str(&body).context("decode source")
}
/// Both single-source and crawl completion use this exact SQL inside their caller's transaction.
pub(super) fn attach_source_in(
    tx: &Connection,
    id: &str,
    expected_revision: i64,
    draft: SourceDraft,
    sections: Vec<SourceSection>,
) -> Result<SourceRecord> {
    let (identity, quality) = validate(&draft, &sections)?;
    let mut c = course(tx, id)?;
    ensure!(c.revision == expected_revision, "stale course revision");
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM course_sources WHERE identity=?1",
            [&identity],
            |r| r.get(0),
        )
        .optional()?;
    let record = if let Some(source_id) = existing {
        let record = source(tx, &source_id)?;
        let linked:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM course_revision_sources WHERE course_id=?1 AND revision=?2 AND source_id=?3)",params![id,c.revision,source_id],|r|r.get(0))?;
        if linked {
            return Ok(record);
        }
        record
    } else {
        let record = SourceRecord {
            id: Uuid::new_v4().to_string(),
            metadata: draft,
            quality,
            sections: sections.len() as u32,
        };
        tx.execute(
            "INSERT INTO course_sources VALUES (?1,?2,?3)",
            params![record.id, identity, bounded(&record)?],
        )?;
        for section in sections {
            tx.execute(
                "INSERT INTO course_sections VALUES (?1,?2,?3)",
                params![record.id, section.ordinal, bounded(&section)?],
            )?;
        }
        record
    };
    let previous = c.revision;
    c.revision = c
        .revision
        .checked_add(1)
        .context("course revision exhausted")?;
    c.plan = None;
    c.fingerprint.clear();
    c.active_approval_id = None;
    tx.execute(
        "INSERT INTO course_revisions VALUES (?1,?2,?3)",
        params![id, c.revision, bounded(&c)?],
    )?;
    copy_revision_sources(tx, id, previous, c.revision)?;
    tx.execute(
        "INSERT INTO course_revision_sources VALUES (?1,?2,?3)",
        params![id, c.revision, record.id],
    )?;
    tx.execute(
        "UPDATE courses SET revision=?2,active_approval_id=NULL WHERE id=?1",
        params![id, c.revision],
    )?;
    Ok(record)
}
impl CourseStore {
    /// Caller verifies original bytes/hash in ArtifactStore before calling. No path inputs.
    /// expected_revision is captured BEFORE slow fetching/extraction, never refreshed on retry.
    pub fn attach_source(
        &self,
        id: &str,
        expected_revision: i64,
        draft: SourceDraft,
        sections: Vec<SourceSection>,
    ) -> Result<SourceRecord> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let record = attach_source_in(&tx, id, expected_revision, draft, sections)?;
        tx.commit()?;
        Ok(record)
    }
    /// Current revision's immutable source IDs and metadata.
    pub fn list_sources(&self, id: &str) -> Result<Vec<SourceRecord>> {
        let conn = self.conn.lock();
        let c = course(&conn, id)?;
        let mut stmt=conn.prepare("SELECT s.body FROM course_revision_sources r JOIN course_sources s ON s.id=r.source_id WHERE r.course_id=?1 AND r.revision=?2 ORDER BY s.rowid")?;
        let rows = stmt
            .query_map(params![id, c.revision], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter()
            .map(|body| Ok(serde_json::from_str(body)?))
            .collect()
    }
    pub fn get_source(&self, id: &str) -> Result<SourceRecord> {
        source(&self.conn.lock(), id)
    }
    pub fn get_source_sections(&self, id: &str) -> Result<Vec<SourceSection>> {
        let conn = self.conn.lock();
        source(&conn, id)?;
        let mut stmt =
            conn.prepare("SELECT body FROM course_sections WHERE source_id=?1 ORDER BY ordinal")?;
        let rows = stmt
            .query_map([id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter()
            .map(|body| Ok(serde_json::from_str(body)?))
            .collect()
    }
}
