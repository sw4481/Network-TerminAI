//! Finite approved URLs and attempt-owned checkpoints; source/page commits are one transaction.
use super::*;
pub const CRAWL_BUDGET: u64 = 32 * 1024 * 1024;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrawlStatus {
    Preview,
    Approved,
    Running,
    Interrupted,
    Completed,
    NeedsReview,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrawlPlan {
    pub id: String,
    pub course_id: String,
    pub expected_revision: i64,
    pub root: String,
    pub scope_path: String,
    pub root_asset: TaskAsset,
    pub root_fetched_at: String,
    pub robots_asset: Option<TaskAsset>,
    pub robots_hash: String,
    pub delay_secs: u32,
    pub max_pages: u32,
    pub page_bytes: u64,
    pub body_budget: u64,
    pub candidates: Vec<String>,
    pub discovery_truncated: bool,
    pub approved: Option<Vec<String>>,
    pub status: CrawlStatus,
    /// Body allowances, retained for failed/ambiguous attempts; NOT exact wire-bandwidth accounting.
    pub bytes_reserved: u64,
    pub robots_reserved: u64,
    pub claim: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrawlPage {
    pub ordinal: u32,
    pub url: String,
    pub status: String,
    pub source_id: Option<String>,
    pub bytes: u64,
    pub error: Option<String>,
}
fn plan(conn: &Connection, id: &str) -> Result<CrawlPlan> {
    let body: String = conn
        .query_row("SELECT body FROM course_crawls WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .optional()?
        .context("crawl not found")?;
    Ok(serde_json::from_str(&body)?)
}
fn save(conn: &Connection, p: &CrawlPlan) -> Result<()> {
    conn.execute(
        "UPDATE course_crawls SET body=?2 WHERE id=?1",
        params![p.id, bounded(p)?],
    )?;
    Ok(())
}
fn owned(conn: &Connection, id: &str, claim: &str) -> Result<CrawlPlan> {
    let p = plan(conn, id)?;
    ensure!(
        p.status == CrawlStatus::Running && p.claim.as_deref() == Some(claim),
        "stale crawl claim"
    );
    ensure!(
        course(conn, &p.course_id)?.revision == p.expected_revision,
        "stale course revision"
    );
    Ok(p)
}
impl CourseStore {
    pub fn get_crawl(&self, id: &str) -> Result<CrawlPlan> {
        plan(&self.conn.lock(), id)
    }
    pub fn crawl_pages(&self, id: &str) -> Result<Vec<CrawlPage>> {
        let conn = self.conn.lock();
        plan(&conn, id)?;
        let mut s=conn.prepare("SELECT ordinal,url,status,source_id,bytes,error FROM course_crawl_pages WHERE crawl_id=?1 ORDER BY ordinal")?;
        let rows = s
            .query_map([id], |r| {
                Ok(CrawlPage {
                    ordinal: r.get(0)?,
                    url: r.get(1)?,
                    status: r.get(2)?,
                    source_id: r.get(3)?,
                    bytes: r.get(4)?,
                    error: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub(crate) fn create_crawl(&self, p: CrawlPlan) -> Result<CrawlPlan> {
        ensure!(
            p.status == CrawlStatus::Preview
                && p.claim.is_none()
                && p.approved.is_none()
                && !p.candidates.is_empty()
                && p.candidates.len() <= 50
                && p.candidates[0] == p.root
                && p.bytes_reserved <= CRAWL_BUDGET
                && (1..=30).contains(&p.delay_secs),
            "invalid crawl preview"
        );
        ensure!(
            p.max_pages == 50
                && p.page_bytes == 8 * 1024 * 1024
                && p.body_budget == CRAWL_BUDGET
                && p.root_asset.bytes > 0
                && p.root_asset.bytes <= p.page_bytes,
            "invalid crawl limits or root snapshot"
        );
        let scope = crate::courses::fetch::FetchScope::pages(&p.root, &p.scope_path)?;
        let mut unique = std::collections::BTreeSet::new();
        for url in &p.candidates {
            scope.check(url)?;
            ensure!(unique.insert(url), "duplicate crawl candidate");
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        ensure!(
            course(&tx, &p.course_id)?.revision == p.expected_revision,
            "stale course revision"
        );
        tx.execute(
            "INSERT INTO course_crawls VALUES (?1,?2,?3)",
            params![p.id, p.course_id, bounded(&p)?],
        )?;
        tx.commit()?;
        Ok(p)
    }
    pub fn approve_crawl(&self, id: &str, selected: &[usize]) -> Result<CrawlPlan> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut p = plan(&tx, id)?;
        ensure!(
            p.status == CrawlStatus::Preview
                && course(&tx, &p.course_id)?.revision == p.expected_revision,
            "crawl requires a current unapproved preview"
        );
        let indices = selected
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        ensure!(
            !indices.is_empty()
                && indices.len() == selected.len()
                && indices.iter().all(|i| *i < p.candidates.len()),
            "approval must select original unique candidate indices"
        );
        let urls = indices
            .into_iter()
            .map(|i| p.candidates[i].clone())
            .collect::<Vec<_>>();
        for (ordinal, url) in urls.iter().enumerate() {
            tx.execute("INSERT INTO course_crawl_pages(crawl_id,ordinal,url,status) VALUES (?1,?2,?3,'pending')",params![id,ordinal,url])?;
        }
        p.approved = Some(urls);
        p.status = CrawlStatus::Approved;
        save(&tx, &p)?;
        tx.commit()?;
        Ok(p)
    }
    pub(crate) fn claim_crawl(&self, id: &str) -> Result<CrawlPlan> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut p = plan(&tx, id)?;
        ensure!(
            matches!(p.status, CrawlStatus::Approved | CrawlStatus::Interrupted)
                && p.approved.is_some(),
            "crawl must be approved or explicitly resumed"
        );
        ensure!(
            course(&tx, &p.course_id)?.revision == p.expected_revision,
            "stale course revision"
        );
        p.status = CrawlStatus::Running;
        p.claim = Some(Uuid::new_v4().to_string());
        save(&tx, &p)?;
        tx.commit()?;
        Ok(p)
    }
    pub(crate) fn reserve_crawl_robots(&self, id: &str, claim: &str) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut p = owned(&tx, id, claim)?;
        ensure!(p.robots_reserved == 0, "robots attempt already reserved");
        p.robots_reserved = 512 * 1024;
        p.bytes_reserved = p
            .bytes_reserved
            .checked_add(512 * 1024)
            .context("crawl byte budget exhausted")?;
        ensure!(
            p.bytes_reserved <= CRAWL_BUDGET,
            "crawl byte budget exhausted"
        );
        save(&tx, &p)?;
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn settle_crawl_robots(&self, id: &str, claim: &str, actual: u64) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut p = owned(&tx, id, claim)?;
        ensure!(
            p.robots_reserved == 512 * 1024 && actual <= p.robots_reserved,
            "invalid robots settlement"
        );
        p.bytes_reserved -= p.robots_reserved - actual;
        p.robots_reserved = 0;
        save(&tx, &p)?;
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn start_crawl_page(&self, id: &str, claim: &str, ordinal: u32) -> Result<u64> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut p = owned(&tx, id, claim)?;
        let url: String = tx.query_row(
            "SELECT url FROM course_crawl_pages WHERE crawl_id=?1 AND ordinal=?2",
            params![id, ordinal],
            |r| r.get(0),
        )?;
        let cached_root = url == p.root;
        let allowance = if cached_root {
            0
        } else {
            (CRAWL_BUDGET - p.bytes_reserved).min(8 * 1024 * 1024)
        };
        ensure!(cached_root || allowance > 0, "crawl byte budget exhausted");
        let changed=tx.execute("UPDATE course_crawl_pages SET status='running',claim=?3,bytes=bytes+?4,reservation=?4,error=NULL WHERE crawl_id=?1 AND ordinal=?2 AND status IN ('pending','failed')",params![id,ordinal,claim,allowance])?;
        ensure!(changed == 1, "crawl page already claimed or completed");
        p.bytes_reserved += allowance;
        save(&tx, &p)?;
        tx.commit()?;
        Ok(allowance)
    }
    pub(crate) fn complete_crawl_page(
        &self,
        id: &str,
        claim: &str,
        ordinal: u32,
        draft: SourceDraft,
        sections: Vec<SourceSection>,
    ) -> Result<SourceRecord> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut p = owned(&tx, id, claim)?;
        let (reservation,url):(u64,String)=tx.query_row("SELECT reservation,url FROM course_crawl_pages WHERE crawl_id=?1 AND ordinal=?2 AND status='running' AND claim=?3",params![id,ordinal,claim],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.context("stale crawl page claim")?;
        let cached_root = url == p.root;
        ensure!(
            draft.kind == SourceKind::Html
                && draft.extractor_version == "basic-v1"
                && draft.warnings.is_empty()
                && draft.bytes > 0
                && if cached_root {
                    reservation == 0
                        && draft.sha256 == p.root_asset.sha256
                        && draft.bytes == p.root_asset.bytes
                } else {
                    reservation > 0 && draft.bytes <= reservation
                },
            "invalid crawl source metadata"
        );
        let SourceOrigin::Web {
            display_url,
            origin_hash,
            query_omitted,
            fetched_at,
        } = &draft.origin
        else {
            bail!("crawl source must retain web provenance")
        };
        ensure!(
            !query_omitted
                && *display_url == url
                && (!cached_root || *fetched_at == p.root_fetched_at)
                && *origin_hash == format!("{:x}", Sha256::digest(display_url.as_bytes())),
            "source is outside approved crawl URLs"
        );
        let actual = draft.bytes;
        let record = super::sources::attach_source_in(
            &tx,
            &p.course_id,
            p.expected_revision,
            draft,
            sections,
        )?;
        p.expected_revision = course(&tx, &p.course_id)?.revision;
        let refund = if cached_root { 0 } else { reservation - actual };
        p.bytes_reserved -= refund;
        tx.execute("UPDATE course_crawl_pages SET status='completed',claim=NULL,source_id=?3,bytes=bytes-?4,reservation=0,error=NULL WHERE crawl_id=?1 AND ordinal=?2",params![id,ordinal,record.id,refund])?;
        save(&tx, &p)?;
        tx.commit()?;
        Ok(record)
    }
    pub(crate) fn stop_crawl(
        &self,
        id: &str,
        claim: &str,
        status: CrawlStatus,
        error: &str,
    ) -> Result<()> {
        ensure!(
            matches!(
                status,
                CrawlStatus::Interrupted | CrawlStatus::NeedsReview | CrawlStatus::Completed
            ),
            "invalid crawl terminal status"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut p = plan(&tx, id)?;
        ensure!(
            p.status == CrawlStatus::Running && p.claim.as_deref() == Some(claim),
            "stale crawl claim"
        );
        if status == CrawlStatus::Completed {
            ensure!(
                course(&tx, &p.course_id)?.revision == p.expected_revision,
                "stale course revision"
            );
            let pending: i64 = tx.query_row(
                "SELECT COUNT(*) FROM course_crawl_pages WHERE crawl_id=?1 AND status!='completed'",
                [id],
                |r| r.get(0),
            )?;
            ensure!(pending == 0, "crawl has incomplete pages");
        }
        tx.execute("UPDATE course_crawl_pages SET status='failed',claim=NULL,reservation=0,error=?2 WHERE crawl_id=?1 AND status='running'",params![id,error])?;
        p.status = status;
        p.claim = None;
        p.robots_reserved = 0;
        save(&tx, &p)?;
        tx.commit()?;
        Ok(())
    }
    pub fn interrupt_orphan_crawls(&self) -> Result<usize> {
        let mut conn = self.conn.lock();
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='course_crawls')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(0);
        }
        let tx = conn.transaction()?;
        let bodies = {
            let mut s = tx.prepare(
                "SELECT body FROM course_crawls WHERE json_extract(body,'$.status')='running'",
            )?;
            let rows = s
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for body in &bodies {
            let mut p: CrawlPlan = serde_json::from_str(body)?;
            p.status = CrawlStatus::Interrupted;
            p.claim = None;
            p.robots_reserved = 0;
            save(&tx, &p)?;
            tx.execute("UPDATE course_crawl_pages SET status='failed',claim=NULL,reservation=0,error='interrupted' WHERE crawl_id=?1 AND status='running'",[&p.id])?;
        }
        tx.commit()?;
        Ok(bodies.len())
    }
}
