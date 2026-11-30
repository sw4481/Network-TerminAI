//! Revision-bound reading state and separate analysis consent. No inference authority.
use super::*;
use crate::courses::engine::{
    ManualProgress, PriceEstimate, PricingPolicy, ProviderDisclosure, Syllabus,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisAuthorization {
    pub source_fingerprint: String,
    pub provider_fingerprint: String,
    pub budget: Budget,
    pub accept_unknown_pricing: bool,
    pub allow_external_processing: bool,
    pub pricing: PricingPolicy,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisDisclosure {
    pub course_id: String,
    pub revision: i64,
    pub source_fingerprint: String,
    pub provider: ProviderDisclosure,
    pub section_count: u32,
    pub text_bytes: u64,
    pub estimate: PriceEstimate,
    pub pricing: Option<PricingPolicy>,
    pub warnings: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisGrant {
    pub id: String,
    pub course_id: String,
    pub revision: i64,
    pub authorization: AnalysisAuthorization,
    pub provider: ProviderDisclosure,
    #[serde(default)]
    pub acknowledged_overruns: Vec<String>,
}

fn current_grant(
    conn: &Connection,
    id: &str,
    grant_id: &str,
    provider_fingerprint: &str,
) -> Result<AnalysisGrant> {
    let c = course(conn, id)?;
    ensure!(
        c.active_approval_id.is_none(),
        "analysis cannot dispatch across production approval"
    );
    let body: String = conn.query_row("SELECT body FROM course_analysis_grants WHERE course_id=?1 AND revision=?2 ORDER BY rowid DESC LIMIT 1", params![id, c.revision], |r| r.get(0)).optional()?.context("current analysis grant required")?;
    let grant: AnalysisGrant = serde_json::from_str(&body)?;
    ensure!(
        grant.id == grant_id
            && grant.provider.config_fingerprint == provider_fingerprint
            && grant.authorization.source_fingerprint == fingerprint(conn, id, c.revision)?,
        "analysis grant superseded or saved provider/sources changed"
    );
    Ok(grant)
}

fn inventory(conn: &Connection, id: &str, revision: i64) -> Result<BTreeMap<String, String>> {
    let mut stmt = conn.prepare("SELECT s.source_id,s.body FROM course_sections s JOIN course_revision_sources r ON r.source_id=s.source_id WHERE r.course_id=?1 AND r.revision=?2 ORDER BY s.source_id,s.ordinal")?;
    let records = stmt
        .query_map(params![id, revision], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut result = BTreeMap::new();
    for (source, body) in records {
        let section: SourceSection = serde_json::from_str(&body)?;
        result.insert(format!("{source}:{}", section.ordinal), section.text);
    }
    Ok(result)
}
/// Exact retained section records, ordered independently of query/insertion order.
/// Kept separate from the historical source-ID analysis fingerprint.
pub(super) fn content_fingerprint(conn: &Connection, id: &str, revision: i64) -> Result<String> {
    let mut stmt = conn.prepare("SELECT s.source_id,s.ordinal,s.body FROM course_sections s JOIN course_revision_sources r ON r.source_id=s.source_id WHERE r.course_id=?1 AND r.revision=?2 ORDER BY s.source_id,s.ordinal")?;
    let records = stmt
        .query_map(params![id, revision], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&records)?)
    ))
}
fn fingerprint(conn: &Connection, id: &str, revision: i64) -> Result<String> {
    let mut stmt = conn.prepare("SELECT source_id FROM course_revision_sources WHERE course_id=?1 AND revision=?2 ORDER BY source_id")?;
    let ids = stmt
        .query_map(params![id, revision], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(!ids.is_empty(), "import source evidence before analysis");
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(&ids)?)))
}
impl CourseStore {
    pub fn analysis_grant(&self, grant_id: &str) -> Result<AnalysisGrant> {
        let conn = self.conn.lock();
        let body: String = conn
            .query_row(
                "SELECT body FROM course_analysis_grants WHERE id=?1",
                [grant_id],
                |r| r.get(0),
            )
            .optional()?
            .context("analysis grant not found")?;
        Ok(serde_json::from_str(&body)?)
    }
    pub fn owns_source(&self, id: &str, source_id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        course(&conn, id)?;
        Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM course_revision_sources WHERE course_id=?1 AND source_id=?2)",params![id,source_id],|r|r.get(0))?)
    }
    pub fn revision(&self, id: &str, revision: i64) -> Result<Course> {
        ensure!(
            revision > 0 && revision <= 9_007_199_254_740_991,
            "invalid course revision"
        );
        let conn = self.conn.lock();
        let body: String = conn
            .query_row(
                "SELECT body FROM course_revisions WHERE course_id=?1 AND revision=?2",
                params![id, revision],
                |r| r.get(0),
            )
            .optional()?
            .context("course revision not found")?;
        Ok(serde_json::from_str(&body)?)
    }
    pub fn revision_inventory(&self, id: &str, revision: i64) -> Result<BTreeMap<String, String>> {
        self.revision(id, revision)?;
        inventory(&self.conn.lock(), id, revision)
    }
    pub fn revision_sources(&self, id: &str, revision: i64) -> Result<Vec<SourceRecord>> {
        self.revision(id, revision)?;
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT s.body FROM course_sources s JOIN course_revision_sources r ON r.source_id=s.id WHERE r.course_id=?1 AND r.revision=?2 ORDER BY s.id")?;
        let bodies = stmt
            .query_map(params![id, revision], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        bodies
            .iter()
            .map(|b| Ok(serde_json::from_str(b)?))
            .collect()
    }
    pub(crate) fn analysis_checkpoint(
        &self,
        grant_id: &str,
        key: &str,
    ) -> Result<Option<crate::courses::engine::ArtifactRef>> {
        let conn = self.conn.lock();
        let body: Option<String> = conn
            .query_row(
                "SELECT body FROM course_analysis_checkpoints WHERE grant_id=?1 AND task_key=?2",
                params![grant_id, key],
                |r| r.get(0),
            )
            .optional()?;
        body.map(|body| Ok(serde_json::from_str(&body)?))
            .transpose()
    }
    /// Only the engine's schema validator may discard an unusable receipt. Ledger history remains.
    pub(crate) fn discard_analysis_checkpoint(
        &self,
        id: &str,
        grant_id: &str,
        provider: &str,
        key: &str,
        artifact: &crate::courses::engine::ArtifactRef,
    ) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        current_grant(&tx, id, grant_id, provider)?;
        tx.execute(
            "DELETE FROM course_analysis_checkpoints WHERE grant_id=?1 AND task_key=?2 AND body=?3",
            params![grant_id, key, bounded(artifact)?],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn next_analysis_attempt(&self, id: &str, grant_id: &str, key: &str) -> Result<i32> {
        let conn = self.conn.lock();
        let previous: i32 = conn.query_row(
            "SELECT COALESCE(MAX(attempt),0) FROM course_analysis_costs WHERE course_id=?1 AND approval_id=?2 AND task_key=?3",
            params![id, grant_id, key], |row| row.get(0),
        )?;
        previous
            .checked_add(1)
            .context("analysis attempt limit exceeded")
    }
    pub(crate) fn save_analysis_checkpoint(
        &self,
        id: &str,
        grant_id: &str,
        provider: &str,
        key: &str,
        artifact: &crate::courses::engine::ArtifactRef,
    ) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        current_grant(&tx, id, grant_id, provider)?;
        let body = bounded(artifact)?;
        let old: Option<String> = tx
            .query_row(
                "SELECT body FROM course_analysis_checkpoints WHERE grant_id=?1 AND task_key=?2",
                params![grant_id, key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(old) = old {
            ensure!(old == body, "analysis checkpoint is immutable");
        } else {
            tx.execute(
                "INSERT INTO course_analysis_checkpoints VALUES (?1,?2,?3)",
                params![grant_id, key, body],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn record_analysis_result(
        &self,
        id: &str,
        grant_id: &str,
        provider: &str,
        manifest: &crate::courses::engine::ArtifactRef,
    ) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let grant = current_grant(&tx, id, grant_id, provider)?;
        let body = bounded(manifest)?;
        let previous: Option<String> = tx
            .query_row(
                "SELECT body FROM course_analysis_results WHERE grant_id=?1",
                [grant_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(previous) = previous {
            ensure!(body == previous, "analysis result is immutable");
        } else {
            tx.execute(
                "INSERT INTO course_analysis_results VALUES (?1,?2,?3,?4)",
                params![grant_id, id, grant.authorization.source_fingerprint, body],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn analysis_result_owned(
        &self,
        id: &str,
        source_fingerprint: &str,
        manifest: &crate::courses::engine::ArtifactRef,
    ) -> Result<()> {
        let conn = self.conn.lock();
        let body = bounded(manifest)?;
        ensure!(conn.query_row("SELECT EXISTS(SELECT 1 FROM course_analysis_results WHERE course_id=?1 AND source_fingerprint=?2 AND body=?3)",params![id,source_fingerprint,body],|r|r.get::<_,bool>(0))?, "analysis artifact is not owned by this course source revision");
        Ok(())
    }
    pub fn production_pricing(&self, approval_id: &str) -> Result<PricingPolicy> {
        let conn = self.conn.lock();
        let body: String = conn
            .query_row(
                "SELECT body FROM course_production_pricing WHERE approval_id=?1",
                [approval_id],
                |r| r.get(0),
            )
            .optional()?
            .context("explicit production pricing required")?;
        let pricing: PricingPolicy = serde_json::from_str(&body)?;
        pricing.validate()?;
        Ok(pricing)
    }
    pub fn reserve_priced_cost(
        &self,
        id: &str,
        approval_id: &str,
        key: &str,
        attempt: i32,
        request: &str,
        input_bound: u64,
        output_bound: u64,
    ) -> Result<CostEntry> {
        let pricing = self.production_pricing(approval_id)?;
        self.reserve_cost(
            id,
            approval_id,
            key,
            attempt,
            request,
            Some(pricing.reservation_micros(input_bound, output_bound)?),
        )
    }
    /// Retain usage, compute only from the immutable authorized tariff. Missing usage stays Unknown.
    pub fn settle_priced_cost(&self, id: &str, request: &str, usage: Usage) -> Result<CostEntry> {
        let pricing = {
            let conn = self.conn.lock();
            let e = budget::entry(&conn, id, request)?;
            let body: Option<String> = conn
                .query_row(
                    "SELECT body FROM course_analysis_grants WHERE id=?1",
                    [&e.approval_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(body) = body {
                serde_json::from_str::<AnalysisGrant>(&body)?
                    .authorization
                    .pricing
            } else {
                let body: String = conn
                    .query_row(
                        "SELECT body FROM course_production_pricing WHERE approval_id=?1",
                        [&e.approval_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .context("immutable request pricing required")?;
                serde_json::from_str::<PricingPolicy>(&body)?
            }
        };
        let actual = pricing.cost_micros(usage.input_tokens, usage.output_tokens)?;
        self.settle_cost(id, request, actual, usage)
    }
    /// Separate grant-backed hold in the SAME course-total accounting projection.
    /// A returned hold is not permission to dispatch; call submit_analysis_cost exactly once.
    pub fn reserve_analysis_cost(
        &self,
        id: &str,
        grant_id: &str,
        provider_fingerprint: &str,
        key: &str,
        attempt: i32,
        request: &str,
        input_bound: u64,
        output_bound: u64,
    ) -> Result<CostEntry> {
        ensure!(
            attempt > 0
                && [key, request].iter().all(|s| !s.is_empty()
                    && s.len() <= 128
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))),
            "invalid analysis request identity"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let grant = current_grant(&tx, id, grant_id, provider_fingerprint)?;
        let maximum = grant
            .authorization
            .pricing
            .reservation_micros(input_bound, output_bound)?;
        let existing: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM course_costs WHERE request_id=?1 UNION ALL SELECT 1 FROM course_analysis_costs WHERE request_id=?1)", [request], |r| r.get(0))?;
        if existing {
            let e = budget::entry(&tx, id, request)?;
            ensure!(
                e.approval_id == grant_id
                    && e.task_key == key
                    && e.attempt == attempt
                    && e.max_micros == maximum,
                "conflicting analysis reservation"
            );
            return Ok(e);
        }
        let items = budget::entries(&tx, id)?;
        let (known, held, unknown, _) = budget::totals(&items)?;
        let unacknowledged = items.iter().any(|e| {
            e.actual_micros.is_some_and(|v| v > e.max_micros)
                && !grant.acknowledged_overruns.contains(&e.request_id)
        });
        ensure!(
            unknown == 0 && !unacknowledged,
            "unresolved or overrun course liability requires reconciliation before analysis"
        );
        ensure!(
            known
                .checked_add(held)
                .and_then(|v| v.checked_add(maximum))
                .context("course liability overflow")?
                <= grant.authorization.budget.limit_micros,
            "course analysis budget exhausted"
        );
        tx.execute("INSERT INTO course_analysis_costs VALUES (?1,?2,?3,?4,?5,?6,?7,?8,NULL,'held',?9,NULL)", params![request, id, grant.revision, grant_id, key, attempt, grant.authorization.budget.currency, maximum, bounded(&Usage::default())?])?;
        let e = budget::entry(&tx, id, request)?;
        tx.commit()?;
        Ok(e)
    }
    /// Caller supplies a freshly re-read effective SAVED config fingerprint, never a UI claim.
    pub fn submit_analysis_cost(
        &self,
        id: &str,
        request: &str,
        saved_provider_fingerprint: &str,
    ) -> Result<CostEntry> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let e = budget::entry(&tx, id, request)?;
        ensure!(
            e.state == CostState::Held,
            "analysis request already submitted or unavailable"
        );
        let grant = current_grant(&tx, id, &e.approval_id, saved_provider_fingerprint)?;
        let items = budget::entries(&tx, id)?;
        let (known, held, unknown, _) = budget::totals(&items)?;
        let unacknowledged = items.iter().any(|e| {
            e.actual_micros.is_some_and(|v| v > e.max_micros)
                && !grant.acknowledged_overruns.contains(&e.request_id)
        });
        ensure!(
            unknown == 0
                && !unacknowledged
                && known
                    .checked_add(held)
                    .context("course liability overflow")?
                    <= grant.authorization.budget.limit_micros,
            "unresolved or exhausted course analysis liability"
        );
        ensure!(tx.execute("UPDATE course_analysis_costs SET state='submitted' WHERE request_id=?1 AND state='held'", [request])? == 1, "analysis hold unavailable");
        let e = budget::entry(&tx, id, request)?;
        tx.commit()?;
        Ok(e)
    }
    /// Whole inventory: no top-k truncation. IDs are restricted to immutable revision links.
    pub fn evidence_inventory(
        &self,
        id: &str,
        expected_revision: i64,
    ) -> Result<BTreeMap<String, String>> {
        let conn = self.conn.lock();
        let c = course(&conn, id)?;
        ensure!(c.revision == expected_revision, "course revision changed");
        inventory(&conn, id, expected_revision)
    }
    pub fn source_fingerprint(&self, id: &str, expected_revision: i64) -> Result<String> {
        let conn = self.conn.lock();
        ensure!(
            course(&conn, id)?.revision == expected_revision,
            "course revision changed"
        );
        fingerprint(&conn, id, expected_revision)
    }
    /// Called only with a private, resolved saved-config public projection. No provider probe.
    pub fn analysis_disclosure(
        &self,
        id: &str,
        expected_revision: i64,
        provider: ProviderDisclosure,
    ) -> Result<AnalysisDisclosure> {
        provider.validate()?;
        let conn = self.conn.lock();
        ensure!(
            course(&conn, id)?.revision == expected_revision,
            "course revision changed"
        );
        let source_fingerprint = fingerprint(&conn, id, expected_revision)?;
        let evidence = inventory(&conn, id, expected_revision)?;
        Ok(AnalysisDisclosure { course_id: id.into(), revision: expected_revision, source_fingerprint, provider, section_count: u32::try_from(evidence.len())?, text_bytes: evidence.values().map(|s| s.len() as u64).sum(), estimate: PriceEstimate { currency: None, estimated_micros: None, maximum_micros: None, basis: "No verified provider tariff has been configured; dispatch is blocked until conservative reservation and reconciliation are available.".into(), known: false }, pricing: None, warnings: vec!["All retained source sections would be sent to the disclosed provider; source text is untrusted data.".into(), "Analysis consent is not production approval. Unknown pricing is not free.".into()] })
    }
    /// Persist exact consent separately. This does NOT reserve money or authorize dispatch.
    pub fn save_analysis_grant(
        &self,
        disclosure: &AnalysisDisclosure,
        authorization: AnalysisAuthorization,
    ) -> Result<AnalysisGrant> {
        disclosure.provider.validate()?;
        authorization.pricing.validate()?;
        ensure!(
            authorization.pricing.currency() == authorization.budget.currency,
            "pricing currency differs from budget"
        );
        ensure!(
            authorization.allow_external_processing,
            "explicit external processing permission required"
        );
        ensure!(
            authorization.source_fingerprint == disclosure.source_fingerprint
                && authorization.provider_fingerprint == disclosure.provider.config_fingerprint,
            "analysis disclosure changed"
        );
        ensure!(
            authorization.budget.limit_micros >= 0
                && authorization.budget.limit_micros <= 9_007_199_254_740_991
                && authorization.budget.currency.len() == 3
                && authorization
                    .budget
                    .currency
                    .bytes()
                    .all(|b| b.is_ascii_uppercase()),
            "invalid analysis budget"
        );
        ensure!(
            disclosure.estimate.known || authorization.accept_unknown_pricing,
            "unknown pricing acknowledgement required"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        ensure!(
            course(&tx, &disclosure.course_id)?.revision == disclosure.revision
                && fingerprint(&tx, &disclosure.course_id, disclosure.revision)?
                    == authorization.source_fingerprint,
            "analysis revision or sources changed"
        );
        ensure!(
            course(&tx, &disclosure.course_id)?
                .active_approval_id
                .is_none(),
            "create an unapproved revision before new analysis"
        );
        budget::validate_authorization(&tx, &disclosure.course_id, &authorization.budget)?;
        let acknowledged_overruns = budget::entries(&tx, &disclosure.course_id)?
            .into_iter()
            .filter(|e| e.actual_micros.is_some_and(|v| v > e.max_micros))
            .map(|e| e.request_id)
            .collect();
        let grant = AnalysisGrant {
            id: Uuid::new_v4().to_string(),
            course_id: disclosure.course_id.clone(),
            revision: disclosure.revision,
            authorization,
            provider: disclosure.provider.clone(),
            acknowledged_overruns,
        };
        tx.execute(
            "INSERT INTO course_analysis_grants VALUES (?1,?2,?3,?4)",
            params![grant.id, grant.course_id, grant.revision, bounded(&grant)?],
        )?;
        tx.commit()?;
        Ok(grant)
    }
    pub fn reading_progress(&self, id: &str) -> Result<ManualProgress> {
        let conn = self.conn.lock();
        let c = course(&conn, id)?;
        let body: Option<String> = conn
            .query_row(
                "SELECT body FROM course_reading_progress WHERE course_id=?1 AND revision=?2",
                params![id, c.revision],
                |r| r.get(0),
            )
            .optional()?;
        let progress = match body {
            Some(body) => serde_json::from_str(&body)?,
            None => ManualProgress {
                revision: c.revision,
                last_lesson_id: None,
                position: 0.0,
                completed_lesson_ids: vec![],
            },
        };
        Ok(progress)
    }
    /// Only explicit reader actions call this; lesson retrieval never writes completion.
    pub fn save_reading_progress(
        &self,
        id: &str,
        expected_revision: i64,
        progress: ManualProgress,
    ) -> Result<ManualProgress> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, id)?;
        ensure!(c.revision == expected_revision, "course revision changed");
        let ids = match c.plan {
            Some(plan) => serde_json::from_value::<Syllabus>(plan)?
                .lessons
                .into_iter()
                .map(|l| l.id)
                .collect(),
            None => vec![],
        };
        progress.validate(c.revision, &ids)?;
        tx.execute("INSERT INTO course_reading_progress VALUES (?1,?2,?3) ON CONFLICT(course_id,revision) DO UPDATE SET body=excluded.body", params![id, c.revision, bounded(&progress)?])?;
        tx.commit()?;
        Ok(progress)
    }
    pub fn save_intake(
        &self,
        id: &str,
        expected_revision: i64,
        title: &str,
        intake: Intake,
    ) -> Result<Course> {
        validate_intake(&intake)?;
        ensure!(
            !title.trim().is_empty() && title.len() <= 512,
            "bounded title required"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut c = course(&tx, id)?;
        ensure!(c.revision == expected_revision, "course revision changed");
        if c.title == title && c.intake == intake {
            return Ok(c);
        }
        c.revision = c
            .revision
            .checked_add(1)
            .context("course revision exhausted")?;
        c.title = title.into();
        c.intake = intake;
        c.plan = None;
        c.fingerprint.clear();
        c.active_approval_id = None;
        tx.execute(
            "INSERT INTO course_revisions VALUES (?1,?2,?3)",
            params![id, c.revision, bounded(&c)?],
        )?;
        sources::copy_revision_sources(&tx, id, expected_revision, c.revision)?;
        tx.execute(
            "UPDATE courses SET title=?2,revision=?3,active_approval_id=NULL WHERE id=?1",
            params![id, title, c.revision],
        )?;
        tx.commit()?;
        Ok(c)
    }
}
