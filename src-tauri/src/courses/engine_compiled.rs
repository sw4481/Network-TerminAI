//! Active native text production. Compiled output is a reviewable draft, never
//! an automatic factual pass. Historical verified lessons retain their bindings.
use super::production::{binding, canonicalize_source_citations, Attempts};
use super::run::Liability;
use super::*;
use crate::courses::{
    store::{CostState, CoverageMode, Task, TaskKind, TaskStatus},
    worker::{CompilerInput, CompilerResult, ProbeCancellation, ProviderConfig, WorkerSupervisor},
};
use sha2::{Digest, Sha256};

pub fn compiler_task_key(lesson: &str, index: u8) -> String {
    format!("compiler_{:x}_{index}", Sha256::digest(lesson.as_bytes()))
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct ContentRejection(&'static str);

fn checked(receipt: &CompilerResult, assignment: &str) -> Result<()> {
    ensure!(
        receipt.compiler_version == "1.7.4" && receipt.assignment_sha256 == assignment,
        "native block belongs to another compiler assignment"
    );
    // Only fixed local diagnostics may escape a provider-controlled finish reason.
    let rejection = match receipt.finish_reason.as_str() {
        "prohibited_assessment" => {
            "native compiler assessment content rejected; explicit inspection/retry required"
        }
        "prohibited_markup" => {
            "native compiler active markup rejected; explicit inspection/retry required"
        }
        "invalid_fence" => {
            "native compiler malformed code fence; explicit inspection/retry required"
        }
        "prohibited_output" => {
            "native compiler prohibited output rejected; explicit inspection/retry required"
        }
        "stop" if nonempty(&receipt.markdown, 40000) => return Ok(()),
        _ => anyhow::bail!("native compiler output incomplete; explicit inspection/retry required"),
    };
    Err(ContentRejection(rejection).into())
}

impl CourseEngine<'_> {
    fn replay_native_block(
        &self,
        id: &str,
        task: &Task,
        approval: &crate::courses::store::Approval,
        plan: &LessonPlan,
        inventory: &BTreeMap<String, String>,
        index: u8,
    ) -> Result<String> {
        let mut bound = self
            .runtime
            .store
            .completed_binding_at(id, task.revision, &task.key)?;
        let assets = bound.assets.clone();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..32 {
            let origin = &bound.task;
            ensure!(
                seen.insert((origin.revision, origin.approval_id.clone())),
                "native replay lineage cycle"
            );
            let old = self.runtime.store.approval(&origin.approval_id)?;
            ensure!(
                old.course_id == id
                    && old.revision == origin.revision
                    && old.plan == approval.plan
                    && serde_json::to_value(&old.intake)?
                        == serde_json::to_value(&approval.intake)?
                    && old.source_content_sha256.is_some()
                    && old.source_content_sha256 == approval.source_content_sha256,
                "native replay approval content differs"
            );
            self.runtime
                .store
                .verify_revision_content(id, origin.revision, &origin.approval_id)?;
            ensure!(
                bound.assets == assets && origin.key == task.key && origin.attempt == task.attempt,
                "native replay lineage binding differs"
            );
            if let Some(copy) = origin
                .checkpoint
                .as_ref()
                .and_then(|c| c.get("copied_from"))
            {
                let revision = copy
                    .get("revision")
                    .and_then(serde_json::Value::as_i64)
                    .ok_or_else(|| anyhow::anyhow!("invalid native replay lineage"))?;
                ensure!(
                    revision < origin.revision
                        && copy.get("task_key").and_then(serde_json::Value::as_str)
                            == Some(task.key.as_str()),
                    "invalid native replay lineage"
                );
                let previous = self
                    .runtime
                    .store
                    .completed_binding_at(id, revision, &task.key)?;
                ensure!(
                    copy.get("approval_id").and_then(serde_json::Value::as_str)
                        == Some(previous.task.approval_id.as_str())
                        && copy.get("attempt").and_then(serde_json::Value::as_i64)
                            == Some(i64::from(previous.task.attempt)),
                    "native replay lineage ownership differs"
                );
                bound = previous;
                continue;
            }
            let request = format!(
                "{:x}",
                Sha256::digest(
                    format!("{}:{}:{}", origin.approval_id, origin.key, origin.attempt).as_bytes()
                )
            );
            ensure!(
                self.runtime
                    .store
                    .costs_get(id, approval.revision)?
                    .iter()
                    .any(|cost| cost.revision == origin.revision
                        && cost.approval_id == origin.approval_id
                        && cost.task_key == origin.key
                        && cost.attempt == origin.attempt
                        && cost.request_id == request
                        && cost.state == CostState::Known
                        && cost.actual_micros.is_some()),
                "native replay requires original known cost"
            );
            let hashes = plan
                .evidence_ids
                .iter()
                .map(|key| {
                    let text = inventory
                        .get(key)
                        .ok_or_else(|| anyhow::anyhow!("assigned evidence missing"))?;
                    Ok((
                        key.clone(),
                        format!("{:x}", Sha256::digest(text.as_bytes())),
                    ))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            let maximum = if approval.intake.mode == CoverageMode::Full {
                2600u64
            } else {
                1400u64
            };
            let assignment = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&(
                    id,
                    origin.revision,
                    &origin.approval_id,
                    plan,
                    &hashes,
                    approval.source_content_sha256.as_ref().unwrap(),
                    index,
                    maximum
                ))?)
            );
            let asset = assets
                .iter()
                .find(|a| a.name == "native_block")
                .ok_or_else(|| anyhow::anyhow!("native block artifact missing"))?;
            let receipt: CompilerResult = self.read_json(&ArtifactRef {
                sha256: asset.sha256.clone(),
                bytes: asset.bytes,
            })?;
            checked(&receipt, &assignment)?;
            return Ok(receipt.markdown);
        }
        anyhow::bail!("native replay lineage exceeds bound")
    }

    async fn native_block<F>(
        &self,
        id: &str,
        task: &Task,
        mut input: CompilerInput,
        provider: &ProviderDisclosure,
        saved: &F,
        compiler: &WorkerSupervisor,
        cancel: ProbeCancellation,
    ) -> Result<String>
    where
        F: Fn() -> Result<ProviderConfig>,
    {
        ensure!(!cancel.is_cancelled(), "course job cancelled");
        ensure!(
            self.runtime
                .store
                .verify_content_approval(id, &task.approval_id)?
                == input.source_content_sha256,
            "source manifest changed"
        );
        ensure!(
            self.runtime.store.cost_summary(id)?.unknown_count == 0,
            "reconcile unknown provider liability first"
        );
        // Receipt identity excludes credentials and includes the full approved plan,
        // exact source hashes, immutable approval and selected native block.
        if let Some(value) = task
            .checkpoint
            .as_ref()
            .filter(|_| task.checkpoint_attempt == Some(task.attempt))
            .and_then(|c| c.get("receipt"))
        {
            let reference: ArtifactRef = serde_json::from_value(value.clone())?;
            let receipt: CompilerResult = self.read_json(&reference)?;
            checked(&receipt, &input.assignment_sha256)?;
            self.runtime.store.complete_with_assets(
                id,
                &task.approval_id,
                &task.key,
                task.attempt,
                &[binding("native_block", &reference)],
            )?;
            return Ok(receipt.markdown);
        }
        let request = format!(
            "{:x}",
            Sha256::digest(
                format!("{}:{}:{}", task.approval_id, task.key, task.attempt).as_bytes()
            )
        );
        // Reserve the complete bounded wire prompt, not just source characters.
        let encoded = serde_json::to_vec(&input)?;
        ensure!(
            encoded.len() + 1024 < 65536,
            "native compiler assignment exceeds bounded transport"
        );
        self.runtime.store.reserve_priced_cost(
            id,
            &task.approval_id,
            &task.key,
            task.attempt,
            &request,
            65536,
            input.max_output_tokens,
        )?;
        let mut liability = Liability {
            store: &self.runtime.store,
            course: id,
            request: request.clone(),
            submitted: false,
            settled: false,
        };
        input.config = saved()?;
        ensure!(
            public_provider(&input.config)? == *provider && !cancel.is_cancelled(),
            "saved provider changed or job cancelled before dispatch"
        );
        ensure!(
            serde_json::to_vec(&input)?.len() + 1024 < 65536,
            "updated private compiler assignment exceeds transport"
        );
        ensure!(
            self.runtime
                .store
                .verify_content_approval(id, &task.approval_id)?
                == input.source_content_sha256,
            "source manifest changed before dispatch"
        );
        self.runtime.store.mark_priced_cost_submitted(
            id,
            &request,
            &provider.config_fingerprint,
        )?;
        liability.submitted = true;
        let receipt = compiler
            .compile_block(
                &task.approval_id,
                &task.key,
                task.attempt,
                &input,
                cancel.clone(),
            )
            .await
            .map_err(anyhow::Error::new)?;
        let cost = if matches!(
            receipt.finish_reason.as_str(),
            "transport_unknown" | "response_limit"
        ) && !matches!(
            self.runtime.store.production_pricing(&task.approval_id)?,
            PricingPolicy::NoProviderCharge {
                acknowledged: true,
                ..
            }
        ) {
            self.runtime
                .store
                .settle_cost(id, &request, None, receipt.usage.clone())?
        } else {
            self.runtime
                .store
                .settle_priced_cost(id, &request, receipt.usage.clone())?
        };
        liability.settled = true;
        let reference = self.publish_json(&receipt)?;
        if let Err(error) = checked(&receipt, &input.assignment_sha256) {
            self.runtime.store.fail(
                id,
                &task.approval_id,
                &task.key,
                task.attempt,
                serde_json::json!({"receipt":reference,"reason":error.to_string()}),
            )?;
            return Err(error);
        }
        self.runtime.store.checkpoint(
            id,
            &task.approval_id,
            &task.key,
            task.attempt,
            serde_json::json!({"receipt":reference,"assignment_sha256":input.assignment_sha256}),
        )?;
        ensure!(
            cost.state == CostState::Known,
            "provider usage unavailable; reconciliation required"
        );
        ensure!(!cancel.is_cancelled(), "course job cancelled");
        self.runtime.store.complete_with_assets(
            id,
            &task.approval_id,
            &task.key,
            task.attempt,
            &[binding("native_block", &reference)],
        )?;
        Ok(receipt.markdown)
    }

    /// Single active application compiler. No old-writer fallback is attempted.
    /// The caller supplies the configured optional runtime (or a trusted test seam).
    pub async fn generate_compiled<F>(
        &self,
        id: &str,
        expected_revision: i64,
        approval_id: &str,
        saved: F,
        compiler: &WorkerSupervisor,
        cancel: ProbeCancellation,
    ) -> Result<CourseOutput>
    where
        F: Fn() -> Result<ProviderConfig> + Sync,
    {
        let _slot = self
            .runtime
            .active_job
            .try_lock()
            .map_err(|_| anyhow::anyhow!("another course job is active"))?;
        let c = self.runtime.store.get(id)?;
        ensure!(
            c.revision == expected_revision && c.active_approval_id.as_deref() == Some(approval_id),
            "current immutable production approval required"
        );
        let approval = self.runtime.store.approval(approval_id)?;
        ensure!(
            approval.course_id == id
                && approval.revision == expected_revision
                && approval.fingerprint == c.fingerprint,
            "approval ownership changed"
        );
        self.runtime.store.production_pricing(approval_id)?;
        let syllabus: Syllabus = serde_json::from_value(approval.plan.clone())?;
        let inventory = self
            .runtime
            .store
            .evidence_inventory(id, expected_revision)?;
        let coverage = self.checked_analysis(id, expected_revision, &syllabus)?;
        syllabus.validate(&approval.intake, &inventory, &coverage)?;
        ensure!(
            !coverage
                .iter()
                .any(|c| c.category == CoverageCategory::Unresolved),
            "unresolved required coverage"
        );
        let current_provider = saved()?;
        ensure!(
            WorkerSupervisor::compiler_provider_supported(&current_provider.provider),
            "native compiler requires an OpenAI-compatible saved provider (vllm, openai or nvidia)"
        );
        ensure!(
            public_provider(&current_provider)? == syllabus.provider,
            "saved provider changed after approval"
        );
        let has_new_writes = syllabus.lessons.iter().any(|plan| {
            !self
                .runtime
                .store
                .get_task(id, &lesson_task_key(&plan.id))
                .is_ok_and(|t| t.status == TaskStatus::Completed)
        });
        let source_digest = if has_new_writes {
            let digest = self
                .runtime
                .store
                .verify_content_approval(id, approval_id)?;
            let capabilities = compiler
                .compiler_capabilities()
                .await
                .map_err(anyhow::Error::new)?;
            ensure!(
                capabilities.available && capabilities.version.as_deref() == Some("1.7.4"),
                "pinned optional native compiler unavailable"
            );
            Some(digest)
        } else {
            None
        };
        let mut attempts = Attempts {
            store: &self.runtime.store,
            tasks: Vec::new(),
        };
        for plan in &syllabus.lessons {
            let lesson_key = lesson_task_key(&plan.id);
            let lesson = match self.runtime.store.get_task(id, &lesson_key) {
                Ok(task) => task,
                Err(_) => {
                    self.runtime
                        .store
                        .begin_task(id, approval_id, &lesson_key, TaskKind::Text)?
                }
            };
            ensure!(
                lesson.approval_id == approval_id
                    && matches!(lesson.status, TaskStatus::Running | TaskStatus::Completed),
                "explicit task resume/retry required"
            );
            if lesson.status != TaskStatus::Completed {
                attempts.tasks.push(lesson);
                for index in 0..3 {
                    let key = compiler_task_key(&plan.id, index);
                    let task = match self.runtime.store.get_task(id, &key) {
                        Ok(task) => task,
                        Err(_) => {
                            self.runtime
                                .store
                                .begin_task(id, approval_id, &key, TaskKind::Text)?
                        }
                    };
                    ensure!(
                        task.approval_id == approval_id
                            && matches!(task.status, TaskStatus::Running | TaskStatus::Completed),
                        "explicit native block resume/retry required"
                    );
                    if task.status == TaskStatus::Completed {
                        self.replay_native_block(id, &task, &approval, plan, &inventory, index)?;
                    }
                    attempts.tasks.push(task);
                }
            }
        }
        'lessons: for plan in &syllabus.lessons {
            ensure!(!cancel.is_cancelled(), "course job cancelled");
            let task = self
                .runtime
                .store
                .get_task(id, &lesson_task_key(&plan.id))?;
            if task.status == TaskStatus::Completed {
                continue;
            }
            let digest = source_digest
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("content-bound approval required"))?;
            let evidence = plan
                .evidence_ids
                .iter()
                .map(|key| {
                    Ok((
                        key.clone(),
                        inventory
                            .get(key)
                            .ok_or_else(|| anyhow::anyhow!("assigned evidence missing"))?
                            .clone(),
                    ))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            let hashes: BTreeMap<_, _> = evidence
                .iter()
                .map(|(key, text)| {
                    (
                        key.clone(),
                        format!("{:x}", Sha256::digest(text.as_bytes())),
                    )
                })
                .collect();
            let mut blocks = Vec::new();
            for index in 0..3 {
                ensure!(
                    self.runtime
                        .store
                        .verify_content_approval(id, approval_id)?
                        == *digest,
                    "approved evidence changed before block replay"
                );
                let max_output_tokens = if approval.intake.mode == CoverageMode::Full {
                    2600
                } else {
                    1400
                };
                let assignment = format!(
                    "{:x}",
                    Sha256::digest(serde_json::to_vec(&(
                        id,
                        expected_revision,
                        approval_id,
                        plan,
                        &hashes,
                        digest,
                        index,
                        max_output_tokens
                    ))?)
                );
                let key = compiler_task_key(&plan.id, index);
                let block_task = self.runtime.store.get_task(id, &key)?;
                let markdown = if block_task.status == TaskStatus::Completed {
                    self.replay_native_block(id, &block_task, &approval, plan, &inventory, index)?
                } else {
                    match self
                        .native_block(
                            id,
                            &block_task,
                            CompilerInput {
                                config: saved()?,
                                course_id: id.into(),
                                revision: expected_revision,
                                approval_id: approval_id.into(),
                                plan: plan.clone(),
                                evidence: evidence.clone(),
                                source_hashes: hashes.clone(),
                                source_content_sha256: digest.clone(),
                                assignment_sha256: assignment,
                                block_index: index,
                                max_output_tokens,
                            },
                            &syllabus.provider,
                            &saved,
                            compiler,
                            cancel.clone(),
                        )
                        .await
                    {
                        Ok(markdown) => markdown,
                        Err(error) if error.is::<ContentRejection>() => {
                            // Content rejection is lesson-local, never a retry or fallback.
                            ensure!(!cancel.is_cancelled(), "course job cancelled");
                            ensure!(
                                self.runtime.store.cost_summary(id)?.unknown_count == 0,
                                "provider usage unavailable; reconciliation required"
                            );
                            self.runtime.store.interrupt(
                                id,
                                approval_id,
                                &task.key,
                                task.attempt,
                                serde_json::json!({"reason":error.to_string()}),
                            )?;
                            continue 'lessons;
                        }
                        Err(error) => return Err(error),
                    }
                };
                blocks.push(markdown);
            }
            let mut steps: Vec<String> = blocks[1]
                .split("\n\n")
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .collect();
            let result = steps
                .last()
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("native worked demonstration missing"))?;
            if steps.len() > 1 {
                steps.pop();
            }
            let mut lesson = Lesson { schema_version: 1, id: plan.id.clone(), title: plan.title.clone(), objectives: plan.objectives.clone(),
                explanation_markdown: format!("{}\n\n## Source cautions and limitations\n\n{}", blocks[0], blocks[2]),
                worked_examples: vec![WorkedExample { title: "Worked demonstration".into(), hypothetical: false, steps, result, citations: Vec::new() }],
                misconceptions: Vec::new(), diagrams: Vec::new(), citations: Vec::new(), conflicts: Vec::new(),
                limitations: vec!["Native compiler output is an unverified draft. Review every substantive claim against the retained source; source-reference ambiguity is unresolved unless explicitly reviewed.".into()],
                provider: syllabus.provider.clone(), prompt_version: "courses-native-1".into() };
            canonicalize_source_citations(&mut lesson, plan, &inventory)?;
            lesson.worked_examples[0].citations = lesson.citations.clone();
            let mut validation = lesson.validate(plan, &inventory)?;
            validation.state = ValidationState::NeedsReview;
            validation
                .checks
                .push("native_blocks_full_assigned_evidence_and_content_bound_approval".into());
            validation.issues.push("Generated, not factually verified. Inspect the source cautions, worked demonstration and original evidence before accepting this lesson. Other lessons may continue independently.".into());
            let lesson_ref = self.publish_json(&lesson)?;
            let validation_ref = self.publish_json(&validation)?;
            ensure!(!cancel.is_cancelled(), "course job cancelled");
            ensure!(
                self.runtime
                    .store
                    .verify_content_approval(id, approval_id)?
                    == *digest,
                "approved evidence changed before draft publication"
            );
            self.runtime.store.complete_with_assets(
                id,
                approval_id,
                &task.key,
                task.attempt,
                &[
                    binding("lesson", &lesson_ref),
                    binding("validation", &validation_ref),
                ],
            )?;
        }
        self.runtime
            .output_snapshot(id)?
            .ok_or_else(|| anyhow::anyhow!("native draft output unavailable"))
    }
}
