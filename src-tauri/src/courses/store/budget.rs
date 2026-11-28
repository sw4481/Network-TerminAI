//! Course-total authorization; accounting survives content revisions and stale results.
use super::*;
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub provider_request_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostState {
    Held,
    Submitted,
    Known,
    Unknown,
    Released,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostEntry {
    pub request_id: String,
    pub course_id: String,
    pub revision: i64,
    pub approval_id: String,
    pub task_key: String,
    pub attempt: i32,
    pub currency: String,
    pub max_micros: i64,
    pub actual_micros: Option<i64>,
    pub state: CostState,
    pub usage: Usage,
    pub settled_revision: Option<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CostSummary {
    pub currency: Option<String>,
    pub authorized_micros: Option<i64>,
    pub known_micros: i64,
    pub held_micros: i64,
    pub unknown_count: u64,
    pub remaining_micros: Option<i64>,
    pub overrun: bool,
}
fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CostEntry> {
    let state = match r.get::<_, String>(9)?.as_str() {
        "held" => CostState::Held,
        "submitted" => CostState::Submitted,
        "known" => CostState::Known,
        "unknown" => CostState::Unknown,
        "released" => CostState::Released,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let usage = serde_json::from_str(&r.get::<_, String>(10)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(CostEntry {
        request_id: r.get(0)?,
        course_id: r.get(1)?,
        revision: r.get(2)?,
        approval_id: r.get(3)?,
        task_key: r.get(4)?,
        attempt: r.get(5)?,
        currency: r.get(6)?,
        max_micros: r.get(7)?,
        actual_micros: r.get(8)?,
        state,
        usage,
        settled_revision: r.get(11)?,
    })
}
// ponytail: course-history scan; use SQL aggregates if individual histories become large.
pub(super) fn entries(conn: &Connection, id: &str) -> Result<Vec<CostEntry>> {
    let mut stmt = conn.prepare("SELECT * FROM course_costs WHERE course_id=?1 UNION ALL SELECT * FROM course_analysis_costs WHERE course_id=?1")?;
    let rows = stmt
        .query_map([id], row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
pub(super) fn entry(conn: &Connection, id: &str, request: &str) -> Result<CostEntry> {
    conn.query_row(
        "SELECT * FROM course_costs WHERE request_id=?1 AND course_id=?2 UNION ALL SELECT * FROM course_analysis_costs WHERE request_id=?1 AND course_id=?2",
        params![request, id],
        row,
    )
    .optional()?
    .context("cost request not found or wrong course ownership")
}
fn committed(e: &CostEntry) -> bool {
    matches!(e.state, CostState::Unknown | CostState::Submitted)
        || (e.state == CostState::Held && e.max_micros > 0)
        || (e.state == CostState::Known && e.actual_micros.unwrap_or(0) > 0)
}
fn unacknowledged(items: &[CostEntry], a: &Approval) -> bool {
    items.iter().any(|e| {
        e.actual_micros.is_some_and(|v| v > e.max_micros)
            && e.settled_revision.unwrap_or(e.revision) >= a.revision
    })
}
pub(super) fn totals(items: &[CostEntry]) -> Result<(i64, i64, u64, bool)> {
    let (mut known, mut held, mut unknown, mut overrun) = (0i64, 0i64, 0u64, false);
    for e in items {
        if e.state == CostState::Known {
            let actual = e
                .actual_micros
                .context("known cost missing actual amount")?;
            known = known.checked_add(actual).context("known cost overflow")?;
            overrun |= actual > e.max_micros;
        } else if matches!(
            e.state,
            CostState::Held | CostState::Submitted | CostState::Unknown
        ) {
            held = held
                .checked_add(e.max_micros)
                .context("held cost overflow")?;
            if e.state == CostState::Unknown {
                unknown = unknown.checked_add(1).context("unknown count overflow")?;
            }
        }
    }
    Ok((known, held, unknown, overrun))
}
pub(super) fn validate_authorization(conn: &Connection, id: &str, budget: &Budget) -> Result<()> {
    let items = entries(conn, id)?;
    ensure!(
        items
            .iter()
            .filter(|e| committed(e))
            .all(|e| e.currency == budget.currency),
        "currency change conflicts with committed course costs"
    );
    let (known, held, _, _) = totals(&items)?;
    ensure!(
        known.checked_add(held).context("committed cost overflow")? <= budget.limit_micros,
        "budget below committed course costs"
    );
    Ok(())
}
fn running(
    conn: &Connection,
    id: &str,
    approval: &str,
    key: &str,
    attempt: i32,
) -> Result<Approval> {
    let c = course(conn, id)?;
    let a = active(conn, &c, approval)?;
    let t = task(conn, &c, key)?;
    ensure!(
        t.approval_id == approval && t.attempt == attempt && t.status == TaskStatus::Running,
        "cost requires current running task attempt"
    );
    ensure!(
        t.kind != TaskKind::Media || a.intake.generate_videos,
        "media disabled by approval"
    );
    Ok(a)
}
const SAFE_INTEGER: i64 = 9_007_199_254_740_991;
fn safe_entry(e: &CostEntry) -> bool {
    e.revision > 0
        && e.revision <= SAFE_INTEGER
        && (0..=SAFE_INTEGER).contains(&e.max_micros)
        && e.actual_micros
            .is_none_or(|v| (0..=SAFE_INTEGER).contains(&v))
        && e.settled_revision
            .is_none_or(|v| (0..=SAFE_INTEGER).contains(&v))
        && [e.usage.input_tokens, e.usage.output_tokens]
            .into_iter()
            .flatten()
            .all(|v| v <= SAFE_INTEGER as u64)
}
fn settle(
    conn: &Connection,
    id: &str,
    request: &str,
    actual: Option<i64>,
    mut usage: Usage,
) -> Result<CostEntry> {
    // Internal accounting retains actual truth up to SQLite's integer bound. The
    // operator IPC below rejects JS-unsafe values rather than rounding or zeroing them.
    ensure!(
        actual.is_none_or(|v| v >= 0),
        "actual cost must be nonnegative"
    );
    ensure!(
        [usage.input_tokens, usage.output_tokens]
            .into_iter()
            .flatten()
            .all(|v| v <= i64::MAX as u64),
        "token count exceeds supported bound"
    );
    ensure!(
        usage
            .provider_request_id
            .as_ref()
            .is_none_or(|s| !s.is_empty()
                && s.len() <= 256
                && s.bytes().all(|b| b.is_ascii_graphic())),
        "invalid provider request id"
    );
    let e = entry(conn, id, request)?;
    if let Some(previous) = &e.usage.provider_request_id {
        ensure!(
            usage
                .provider_request_id
                .as_ref()
                .is_none_or(|new| new == previous),
            "provider request identity changed"
        );
        usage.provider_request_id = Some(previous.clone());
    }
    if e.state == CostState::Known {
        ensure!(
            e.actual_micros == actual && e.usage == usage,
            "conflicting known cost settlement"
        );
        return Ok(e);
    }
    ensure!(
        matches!(e.state, CostState::Submitted | CostState::Unknown),
        "cost was never submitted or was released"
    );
    // Persist verified truth even when it exceeds the authorization. A subsequent
    // approval, not reconciliation, acknowledges any overrun for future dispatch.
    let settled_revision = actual
        .map(|_| course(conn, id).map(|c| c.revision - i64::from(c.active_approval_id.is_none())))
        .transpose()?;
    for table in ["course_costs", "course_analysis_costs"] {
        conn.execute(&format!("UPDATE {table} SET actual_micros=?3,state=?4,usage=?5,settled_revision=?6 WHERE request_id=?1 AND course_id=?2"), params![request,id,actual,if actual.is_some(){"known"}else{"unknown"},bounded(&usage)?,settled_revision])?;
    }
    entry(conn, id, request)
}
impl CourseStore {
    /// Includes historical revisions: unresolved charges survive content changes.
    pub fn costs_get(&self, id: &str, revision: i64) -> Result<Vec<CostEntry>> {
        let conn = self.conn.lock();
        ensure!(
            revision > 0 && revision <= SAFE_INTEGER && course(&conn, id)?.revision == revision,
            "stale course revision"
        );
        let items = entries(&conn, id)?;
        ensure!(
            items.iter().all(safe_entry),
            "ledger contains unsupported unsafe integers"
        );
        Ok(items)
    }
    /// The exact ledger snapshot is the operator's optimistic ownership/identity token.
    /// Unknown remains blocking unless real usage/charge, provider request and provenance
    /// have been explicitly verified; acknowledgement alone never changes accounting.
    #[allow(clippy::too_many_arguments)]
    pub fn reconcile_cost(
        &self,
        id: &str,
        revision: i64,
        expected: CostEntry,
        actual: i64,
        usage: Usage,
        acknowledged: bool,
        provenance: &str,
    ) -> Result<CostEntry> {
        ensure!(
            acknowledged
                && !provenance.trim().is_empty()
                && provenance.len() <= 4096
                && !provenance.chars().any(|c| c.is_control()),
            "verified charge acknowledgement and bounded provenance required"
        );
        ensure!(
            (0..=SAFE_INTEGER).contains(&actual)
                && [usage.input_tokens, usage.output_tokens]
                    .into_iter()
                    .flatten()
                    .all(|v| v <= SAFE_INTEGER as u64),
            "verified charge and usage must be nonnegative safe integers"
        );
        ensure!(
            usage.provider_request_id.is_some(),
            "verified provider request identity required"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        ensure!(
            revision > 0 && revision <= SAFE_INTEGER && course(&tx, id)?.revision == revision,
            "stale course revision"
        );
        let busy: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM course_workspace_jobs WHERE state IN ('running','cancelling'))", [], |r| r.get(0))?;
        ensure!(!busy, "stop active jobs before operator reconciliation");
        let before = entry(&tx, id, &expected.request_id)?;
        ensure!(
            before.state == CostState::Unknown
                && safe_entry(&before)
                && serde_json::to_value(&before)? == serde_json::to_value(&expected)?,
            "liability identity or state changed; refresh before reconciling"
        );
        ensure!(
            before.currency.len() == 3 && before.currency.bytes().all(|b| b.is_ascii_uppercase()),
            "invalid liability currency"
        );
        let settled = settle(&tx, id, &before.request_id, Some(actual), usage)?;
        tx.execute("INSERT INTO course_cost_reconciliations(id,course_id,revision,request_id,cost_revision,approval_id,task_key,attempt,currency,provider_request_id,actual_micros,usage,provenance,acknowledged,previous_entry) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,1,?14)", params![Uuid::new_v4().to_string(),id,revision,before.request_id,before.revision,before.approval_id,before.task_key,before.attempt,before.currency,settled.usage.provider_request_id,actual,bounded(&settled.usage)?,provenance,bounded(&before)?])?;
        tx.commit()?;
        Ok(settled)
    }
    pub fn cost_summary(&self, id: &str) -> Result<CostSummary> {
        let conn = self.conn.lock();
        let c = course(&conn, id)?;
        let items = entries(&conn, id)?;
        let (known, held, unknown, overrun) = totals(&items)?;
        let a = c
            .active_approval_id
            .as_deref()
            .map(|a| active(&conn, &c, a))
            .transpose()?;
        let grant_budget = if a.is_none() {
            conn.query_row("SELECT body FROM course_analysis_grants WHERE course_id=?1 AND revision=?2 ORDER BY rowid DESC LIMIT 1", params![id, c.revision], |r| r.get::<_, String>(0)).optional()?
                .map(|body| serde_json::from_str::<learning::AnalysisGrant>(&body).map(|g| g.authorization.budget)).transpose()?
        } else {
            None
        };
        let authorized = a
            .as_ref()
            .map(|a| a.budget.limit_micros)
            .or_else(|| grant_budget.as_ref().map(|b| b.limit_micros));
        let remaining = authorized
            .map(|limit| {
                limit
                    .checked_sub(known)
                    .and_then(|v| v.checked_sub(held))
                    .context("remaining cost overflow")
            })
            .transpose()?;
        let currency = a
            .map(|a| a.budget.currency)
            .or_else(|| grant_budget.map(|b| b.currency))
            .or_else(|| {
                items
                    .iter()
                    .find(|e| committed(e))
                    .map(|e| e.currency.clone())
            });
        Ok(CostSummary {
            currency,
            authorized_micros: authorized,
            known_micros: known,
            held_micros: held,
            unknown_count: unknown,
            remaining_micros: remaining,
            overrun,
        })
    }
    pub fn reserve_cost(
        &self,
        id: &str,
        approval: &str,
        key: &str,
        attempt: i32,
        request: &str,
        max_micros: Option<i64>,
    ) -> Result<CostEntry> {
        ensure!(
            !request.is_empty()
                && request.len() <= 128
                && request
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "invalid cost request id"
        );
        let max = max_micros.context("unknown price requires explicit cost authorization")?;
        ensure!(max >= 0, "maximum cost must be nonnegative");
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        if let Some(e) = tx
            .query_row(
                "SELECT * FROM course_costs WHERE request_id=?1 UNION ALL SELECT * FROM course_analysis_costs WHERE request_id=?1",
                [request],
                row,
            )
            .optional()?
        {
            ensure!(
                e.course_id == id
                    && e.approval_id == approval
                    && e.task_key == key
                    && e.attempt == attempt
                    && e.max_micros == max,
                "conflicting cost reservation"
            );
            return Ok(e);
        }
        let a = running(&tx, id, approval, key, attempt)?;
        let items = entries(&tx, id)?;
        let (known, held, unknown, _) = totals(&items)?;
        ensure!(
            unknown == 0 && !unacknowledged(&items, &a),
            "unresolved or overrun course costs block dispatch"
        );
        ensure!(
            known
                .checked_add(held)
                .and_then(|v| v.checked_add(max))
                .context("cost reservation overflow")?
                <= a.budget.limit_micros,
            "course budget exhausted"
        );
        tx.execute(
            "INSERT INTO course_costs VALUES (?1,?2,?3,?4,?5,?6,?7,?8,NULL,'held',?9,NULL)",
            params![
                request,
                id,
                a.revision,
                approval,
                key,
                attempt,
                a.budget.currency,
                max,
                bounded(&Usage::default())?
            ],
        )?;
        let e = entry(&tx, id, request)?;
        tx.commit()?;
        Ok(e)
    }
    /// Exclusive dispatch claim; success authorizes exactly one outbound submission.
    pub fn mark_cost_submitted(&self, id: &str, request: &str) -> Result<CostEntry> {
        self.mark_cost_submitted_checked(id, request, None)
    }
    pub fn mark_priced_cost_submitted(
        &self,
        id: &str,
        request: &str,
        saved_provider_fingerprint: &str,
    ) -> Result<CostEntry> {
        self.mark_cost_submitted_checked(id, request, Some(saved_provider_fingerprint))
    }
    fn mark_cost_submitted_checked(
        &self,
        id: &str,
        request: &str,
        provider: Option<&str>,
    ) -> Result<CostEntry> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let e = entry(&tx, id, request)?;
        ensure!(
            e.state == CostState::Held,
            "cost request already submitted or unavailable"
        );
        let a = running(&tx, id, &e.approval_id, &e.task_key, e.attempt)?;
        if let Some(provider) = provider {
            ensure!(
                a.plan
                    .pointer("/provider/config_fingerprint")
                    .and_then(Value::as_str)
                    == Some(provider),
                "saved provider changed after approval"
            );
            let body: String = tx
                .query_row(
                    "SELECT body FROM course_production_pricing WHERE approval_id=?1",
                    [&a.id],
                    |r| r.get(0),
                )
                .optional()?
                .context("explicit production pricing required")?;
            serde_json::from_str::<crate::courses::engine::PricingPolicy>(&body)?.validate()?;
        }
        ensure!(
            e.currency == a.budget.currency,
            "cost currency differs from approval"
        );
        let items = entries(&tx, id)?;
        let (known, held, unknown, _) = totals(&items)?;
        ensure!(
            unknown == 0 && !unacknowledged(&items, &a),
            "unresolved or overrun course costs block dispatch"
        );
        ensure!(
            known.checked_add(held).context("committed cost overflow")? <= a.budget.limit_micros,
            "course budget exhausted"
        );
        tx.execute(
            "UPDATE course_costs SET state='submitted' WHERE request_id=?1",
            [request],
        )?;
        let e = entry(&tx, id, request)?;
        tx.commit()?;
        Ok(e)
    }
    /// Accounting may arrive after cancellation, revision changes or a stale content result.
    pub fn settle_cost(
        &self,
        id: &str,
        request: &str,
        actual: Option<i64>,
        usage: Usage,
    ) -> Result<CostEntry> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let e = settle(&tx, id, request, actual, usage)?;
        tx.commit()?;
        Ok(e)
    }
    /// Startup only under CourseRuntime ownership; never assumes a submitted call was free.
    pub fn reconcile_costs(&self) -> Result<usize> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut changed = 0;
        for table in ["course_costs", "course_analysis_costs"] {
            changed += tx.execute(&format!("UPDATE {table} SET state=CASE state WHEN 'held' THEN 'released' ELSE 'unknown' END WHERE state IN ('held','submitted')"), [])?;
        }
        tx.commit()?;
        Ok(changed)
    }
    pub fn release_cost(&self, id: &str, request: &str) -> Result<CostEntry> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let e = entry(&tx, id, request)?;
        ensure!(
            matches!(e.state, CostState::Held | CostState::Released),
            "only never-submitted holds can be released"
        );
        for table in ["course_costs", "course_analysis_costs"] {
            tx.execute(
                &format!("UPDATE {table} SET state='released' WHERE request_id=?1"),
                [request],
            )?;
        }
        let e = entry(&tx, id, request)?;
        tx.commit()?;
        Ok(e)
    }
}
