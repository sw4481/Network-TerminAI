//! Strict content contract and evidence validation. These checks never dispatch inference.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[path = "engine_run.rs"]
mod run;
pub use run::public_provider;
#[path = "engine_production.rs"]
mod production;
pub(crate) use production::support_check_prompt;
pub use production::{lesson_task_key, media_task_key, support_task_key, LessonView};
#[path = "engine_compiled.rs"]
mod compiled;
pub use compiled::compiler_task_key;
#[path = "engine_reviews.rs"]
mod reviews;

macro_rules! dto {
    ($name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $(pub $field: $ty),* }
    };
}
dto!(ArtifactRef {
    sha256: String,
    bytes: u64
});
dto!(ProviderDisclosure {
    provider: String,
    model: String,
    destination: String,
    config_fingerprint: String
});
dto!(Citation { evidence_id: String, quote: Option<String> });
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageCategory {
    Included,
    IntentionallyExcluded,
    Unreadable,
    Unresolved,
}
dto!(CoverageEntry { evidence_id: String, category: CoverageCategory, lesson_ids: Vec<String>, reason: Option<String> });
dto!(PriceEstimate { currency: Option<String>, estimated_micros: Option<u64>, maximum_micros: Option<u64>, basis: String, known: bool });
dto!(VideoSelection { selected: bool, rationale: Option<String>, estimated_seconds: Option<u32>, estimate: PriceEstimate });
dto!(LessonPlan { id: String, title: String, objectives: Vec<String>, prerequisites: Vec<String>, study_minutes: u32, evidence_ids: Vec<String>, video: VideoSelection });
dto!(Syllabus { schema_version: u32, title: String, source_fingerprint: String, analysis_manifest: ArtifactRef, coverage: ArtifactRef, lessons: Vec<LessonPlan>, exclusions: Vec<String>, conflicts: Vec<String>, provider: ProviderDisclosure, production_estimate: PriceEstimate, prompt_version: String });
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRole {
    NavigationOnly,
    Substantive,
    Mixed,
    Uncertain,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisSummary {
    pub evidence_id: String,
    pub summary: String,
    pub issues: Vec<String>,
    // Historical manifests remain readable; fresh inference requires an explicit role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<SourceRole>,
}
dto!(AnalysisBatch { schema_version: u32, batch_id: String, input_evidence_ids: Vec<String>, summaries: Vec<AnalysisSummary>, provider: ProviderDisclosure });
dto!(AnalysisManifest { schema_version: u32, source_fingerprint: String, batches: Vec<ArtifactRef>, processed_evidence_ids: Vec<String>, coverage: ArtifactRef, complete: bool, prompt_version: String });
dto!(WorkedExample { title: String, hypothetical: bool, steps: Vec<String>, result: String, citations: Vec<Citation> });
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagramKind {
    Text,
}
dto!(StaticDiagram { title: String, kind: DiagramKind, body: String, citations: Vec<Citation> });
dto!(Lesson { schema_version: u32, id: String, title: String, objectives: Vec<String>, explanation_markdown: String, worked_examples: Vec<WorkedExample>, misconceptions: Vec<String>, diagrams: Vec<StaticDiagram>, citations: Vec<Citation>, conflicts: Vec<String>, limitations: Vec<String>, provider: ProviderDisclosure, prompt_version: String });
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationState {
    Passed,
    NeedsReview,
    Failed,
}
dto!(Validation { state: ValidationState, checks: Vec<String>, issues: Vec<String> });
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetRole {
    Lesson,
    Video,
    Captions,
    Transcript,
    Coverage,
    Analysis,
}
dto!(OutputAsset { role: AssetRole, lesson_id: Option<String>, artifact: ArtifactRef, mime: String });
dto!(MediaOutput { schema_version: u32, lesson_id: String, video: ArtifactRef, captions: ArtifactRef, transcript: ArtifactRef, duration_ms: u64, width: u32, height: u32, voice: String, renderer_version: String, citations: Vec<Citation> });
dto!(CourseOutput { schema_version: u32, course_id: String, revision: i64, approval_id: String, fingerprint: String, assets: Vec<OutputAsset>, validation: Validation, missing_outputs: Vec<String> });
dto!(ManualProgress { revision: i64, last_lesson_id: Option<String>, position: f64, completed_lesson_ids: Vec<String> });

/// Explicit operator tariff, independent of endpoint/provider identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PricingPolicy {
    Metered {
        currency: String,
        input_micros_per_million: u64,
        output_micros_per_million: u64,
        provenance: String,
    },
    NoProviderCharge {
        currency: String,
        provenance: String,
        acknowledged: bool,
    },
}
impl PricingPolicy {
    pub fn currency(&self) -> &str {
        match self {
            Self::Metered { currency, .. } | Self::NoProviderCharge { currency, .. } => currency,
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.currency().len() == 3 && self.currency().bytes().all(|b| b.is_ascii_uppercase()),
            "pricing requires ISO-style uppercase currency"
        );
        let provenance = match self {
            Self::Metered {
                input_micros_per_million,
                output_micros_per_million,
                provenance,
                ..
            } => {
                ensure!(
                    *input_micros_per_million <= JS_MAX && *output_micros_per_million <= JS_MAX,
                    "pricing rate exceeds safe integer bound"
                );
                provenance
            }
            Self::NoProviderCharge {
                provenance,
                acknowledged,
                ..
            } => {
                ensure!(
                    *acknowledged,
                    "explicit no-provider-charge acknowledgement required"
                );
                provenance
            }
        };
        ensure!(nonempty(provenance, 2048), "pricing provenance required");
        Ok(())
    }
    /// Round the combined tariff upwards; absent metered usage is never zero.
    pub fn cost_micros(&self, input: Option<u64>, output: Option<u64>) -> Result<Option<i64>> {
        self.validate()?;
        let Self::Metered {
            input_micros_per_million: a,
            output_micros_per_million: b,
            ..
        } = self
        else {
            return Ok(Some(0));
        };
        let (Some(input), Some(output)) = (input, output) else {
            return Ok(None);
        };
        ensure!(
            input <= JS_MAX && output <= JS_MAX,
            "usage exceeds safe integer bound"
        );
        let units = u128::from(input) * u128::from(*a) + u128::from(output) * u128::from(*b);
        let micros = units.div_ceil(1_000_000);
        ensure!(
            micros <= u128::from(JS_MAX),
            "cost exceeds safe integer bound"
        );
        Ok(Some(i64::try_from(micros)?))
    }
    /// Caller must include complete serialized prompt bytes and provider framing in input bound.
    /// Byte-count bounds must be enforced by the adapter; this is not a provider hard cap.
    pub fn reservation_micros(&self, input_bound: u64, output_bound: u64) -> Result<i64> {
        ensure!(
            input_bound > 0 && output_bound > 0,
            "positive enforced token bounds required"
        );
        self.cost_micros(Some(input_bound), Some(output_bound))?
            .ok_or_else(|| anyhow::anyhow!("known reservation required"))
    }
}

const JS_MAX: u64 = 9_007_199_254_740_991;
fn nonempty(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max
}
pub fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
impl ArtifactRef {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            valid_hash(&self.sha256)
                && self.bytes > 0
                && self.bytes <= super::artifacts::MAX_ARTIFACT_BYTES,
            "invalid content artifact"
        );
        Ok(())
    }
    pub fn artifact(&self) -> super::artifacts::Artifact {
        super::artifacts::Artifact {
            sha256: self.sha256.clone(),
            bytes: self.bytes,
        }
    }
}
impl PriceEstimate {
    pub fn validate(&self) -> Result<()> {
        ensure!(nonempty(&self.basis, 2048), "price provenance required");
        if self.known {
            ensure!(
                self.currency
                    .as_ref()
                    .is_some_and(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase())),
                "price currency required"
            );
            ensure!(
                matches!((self.estimated_micros, self.maximum_micros), (Some(a), Some(b)) if a <= b && b <= JS_MAX),
                "bounded known price required"
            );
        } else {
            ensure!(
                self.estimated_micros.is_none() && self.maximum_micros.is_none(),
                "unknown price must remain unknown"
            );
        }
        Ok(())
    }
}
impl ProviderDisclosure {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            nonempty(&self.provider, 128)
                && nonempty(&self.model, 256)
                && valid_hash(&self.config_fingerprint),
            "invalid provider disclosure"
        );
        let url = url::Url::parse(&self.destination)?;
        ensure!(
            matches!(url.scheme(), "https" | "http")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "unsafe provider disclosure destination"
        );
        Ok(())
    }
}

/// Inventory must be built only from the requested revision's linked source sections.
pub fn validate_coverage(
    inventory: &BTreeMap<String, String>,
    lessons: &[String],
    coverage: &[CoverageEntry],
) -> Result<()> {
    let lessons: BTreeSet<_> = lessons.iter().collect();
    let mut seen = BTreeSet::new();
    ensure!(
        coverage.len() == inventory.len(),
        "coverage must account for every source section"
    );
    for item in coverage {
        ensure!(
            inventory.contains_key(&item.evidence_id) && seen.insert(&item.evidence_id),
            "unknown or duplicate coverage evidence"
        );
        let assigned: BTreeSet<_> = item.lesson_ids.iter().collect();
        ensure!(
            assigned.len() == item.lesson_ids.len()
                && assigned.iter().all(|id| lessons.contains(id)),
            "invalid coverage lesson assignment"
        );
        if item.category == CoverageCategory::Included {
            ensure!(
                !assigned.is_empty() && !inventory[&item.evidence_id].trim().is_empty(),
                "included evidence needs readable text and lessons"
            );
        } else {
            ensure!(
                item.reason.as_ref().is_some_and(|s| nonempty(s, 2048)) && assigned.is_empty(),
                "excluded evidence requires reason and no lesson assignment"
            );
        }
        if inventory[&item.evidence_id].trim().is_empty() {
            ensure!(
                item.category == CoverageCategory::Unreadable,
                "empty source section must remain unreadable"
            );
        }
    }
    Ok(())
}
pub fn validate_citations(
    inventory: &BTreeMap<String, String>,
    assigned: &[String],
    citations: &[Citation],
) -> Result<()> {
    ensure!(citations.len() <= 1000, "too many citations");
    for citation in citations {
        ensure!(
            assigned.contains(&citation.evidence_id),
            "citation is not assigned to this lesson"
        );
        let text = inventory
            .get(&citation.evidence_id)
            .ok_or_else(|| anyhow::anyhow!("citation evidence not in revision"))?;
        if let Some(quote) = &citation.quote {
            ensure!(
                nonempty(quote, 2048) && text.contains(quote),
                "citation quote is not retained source text"
            );
        }
    }
    Ok(())
}
impl Syllabus {
    pub fn validate(
        &self,
        intake: &super::store::Intake,
        inventory: &BTreeMap<String, String>,
        coverage: &[CoverageEntry],
    ) -> Result<()> {
        ensure!(
            self.schema_version == 1
                && nonempty(&self.title, 512)
                && valid_hash(&self.source_fingerprint)
                && nonempty(&self.prompt_version, 128),
            "invalid syllabus metadata"
        );
        self.provider.validate()?;
        self.analysis_manifest.validate()?;
        self.coverage.validate()?;
        self.production_estimate.validate()?;
        ensure!(
            !self.lessons.is_empty() && self.lessons.len() <= 500,
            "bounded nonempty syllabus required"
        );
        let ids: Vec<_> = self.lessons.iter().map(|l| l.id.clone()).collect();
        ensure!(
            ids.iter().collect::<BTreeSet<_>>().len() == ids.len(),
            "duplicate lesson IDs"
        );
        validate_coverage(inventory, &ids, coverage)?;
        for lesson in &self.lessons {
            ensure!(
                nonempty(&lesson.id, 128)
                    && lesson
                        .id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    && nonempty(&lesson.title, 512)
                    && lesson.study_minutes > 0
                    && !lesson.objectives.is_empty()
                    && lesson.objectives.iter().all(|s| nonempty(s, 2048)),
                "invalid lesson plan"
            );
            ensure!(
                !lesson.evidence_ids.is_empty()
                    && lesson.evidence_ids.iter().collect::<BTreeSet<_>>().len()
                        == lesson.evidence_ids.len(),
                "lesson needs unique evidence"
            );
            let covered: BTreeSet<_> = coverage
                .iter()
                .filter(|c| c.lesson_ids.contains(&lesson.id))
                .map(|c| &c.evidence_id)
                .collect();
            ensure!(
                covered == lesson.evidence_ids.iter().collect(),
                "lesson evidence differs from coverage"
            );
            ensure!(
                lesson.prerequisites.len() <= 128
                    && lesson.prerequisites.iter().collect::<BTreeSet<_>>().len()
                        == lesson.prerequisites.len()
                    && lesson
                        .prerequisites
                        .iter()
                        .all(|s| nonempty(s, 2048) && s != &lesson.id),
                "invalid or self-referential prerequisite"
            );
            // Named lesson dependencies must precede this lesson; free-text knowledge prerequisites remain valid.
            let position = ids.iter().position(|id| id == &lesson.id).unwrap();
            ensure!(
                lesson.prerequisites.iter().all(|p| ids
                    .iter()
                    .position(|id| id == p)
                    .is_none_or(|dependency| dependency < position)),
                "cyclic or forward lesson dependency"
            );
            lesson.video.estimate.validate()?;
            ensure!(
                !lesson.video.selected
                    || (intake.generate_videos
                        && lesson
                            .video
                            .rationale
                            .as_ref()
                            .is_some_and(|s| nonempty(s, 2048))
                        && lesson.video.estimated_seconds.is_some_and(|s| s > 0)),
                "video selection lacks opt-in, rationale or duration"
            );
        }
        ensure!(
            serde_json::to_vec(self)?.len() <= 256 * 1024,
            "syllabus exceeds storage limit"
        );
        Ok(())
    }
}
impl Lesson {
    /// Structural/evidence support checks are not a claim of factual correctness.
    pub fn validate(
        &self,
        plan: &LessonPlan,
        inventory: &BTreeMap<String, String>,
    ) -> Result<Validation> {
        ensure!(
            self.schema_version == 1
                && self.id == plan.id
                && self.title == plan.title
                && self.objectives == plan.objectives
                && nonempty(&self.explanation_markdown, 128 * 1024)
                && nonempty(&self.prompt_version, 128),
            "lesson differs from approved plan"
        );
        self.provider.validate()?;
        ensure!(
            !self.worked_examples.is_empty() && !self.citations.is_empty(),
            "worked example and citations required"
        );
        validate_citations(inventory, &plan.evidence_ids, &self.citations)?;
        for example in &self.worked_examples {
            ensure!(
                nonempty(&example.title, 512)
                    && !example.steps.is_empty()
                    && example.steps.iter().all(|s| nonempty(s, 8192))
                    && nonempty(&example.result, 8192)
                    && !example.citations.is_empty(),
                "incomplete worked example"
            );
            validate_citations(inventory, &plan.evidence_ids, &example.citations)?;
        }
        for diagram in &self.diagrams {
            ensure!(
                nonempty(&diagram.title, 512)
                    && nonempty(&diagram.body, 16 * 1024)
                    && !diagram.citations.is_empty(),
                "incomplete text diagram"
            );
            validate_citations(inventory, &plan.evidence_ids, &diagram.citations)?;
        }
        ensure!(
            serde_json::to_vec(self)?.len() <= 256 * 1024,
            "lesson exceeds content limit"
        );
        Ok(Validation { state: ValidationState::NeedsReview, checks: vec!["approved_plan_identity".into(), "revision_evidence_and_exact_quotes".into(), "worked_examples_present".into()], issues: vec!["Automated structural checks do not establish factual support for every claim; human review is required.".into()] })
    }
}
/// Authoritative synchronous read/edit boundary. Retains runtime ownership through its borrow.
/// No getter initiates provider, media, extraction or filesystem export work.
pub struct CourseEngine<'a> {
    runtime: &'a super::runtime::CourseRuntime,
}
dto!(CoveragePage { entries: Vec<CoverageEntry>, total: usize });
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanView {
    pub course: super::store::Course,
    pub syllabus: Option<Syllabus>,
    pub analysis_complete: bool,
    pub blockers: Vec<String>,
}
impl<'a> CourseEngine<'a> {
    pub fn new(runtime: &'a super::runtime::CourseRuntime) -> Self {
        Self { runtime }
    }
    pub fn read_json<T: serde::de::DeserializeOwned>(&self, reference: &ArtifactRef) -> Result<T> {
        use std::io::Read;
        reference.validate()?;
        ensure!(
            reference.bytes <= 32 * 1024 * 1024,
            "course JSON artifact exceeds bound"
        );
        let mut bytes = Vec::new();
        self.runtime
            .assets
            .open(&reference.artifact())?
            .take(reference.bytes + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == reference.bytes,
            "course JSON artifact changed"
        );
        Ok(serde_json::from_slice(&bytes)?)
    }
    pub fn publish_json(&self, content: &impl Serialize) -> Result<ArtifactRef> {
        use sha2::{Digest, Sha256};
        use std::io::Write;
        let bytes = serde_json::to_vec(content)?;
        ensure!(
            !bytes.is_empty() && bytes.len() <= 32 * 1024 * 1024,
            "bounded course JSON required"
        );
        let mut file = tempfile::tempfile()?;
        file.write_all(&bytes)?;
        let artifact = self.runtime.assets.publish(
            file,
            bytes.len() as u64,
            &format!("{:x}", Sha256::digest(&bytes)),
        )?;
        Ok(ArtifactRef {
            sha256: artifact.sha256,
            bytes: artifact.bytes,
        })
    }
    fn checked_analysis(
        &self,
        id: &str,
        revision: i64,
        syllabus: &Syllabus,
    ) -> Result<Vec<CoverageEntry>> {
        self.runtime.store.analysis_result_owned(
            id,
            &syllabus.source_fingerprint,
            &syllabus.analysis_manifest,
        )?;
        let manifest: AnalysisManifest = self.read_json(&syllabus.analysis_manifest)?;
        ensure!(
            manifest.complete
                && manifest.schema_version == 1
                && manifest.source_fingerprint == syllabus.source_fingerprint
                && manifest.coverage == syllabus.coverage,
            "syllabus analysis binding changed"
        );
        for reference in &manifest.batches {
            reference.validate()?;
            self.runtime.assets.verify(&reference.artifact())?;
        }
        let inventory = self.runtime.store.revision_inventory(id, revision)?;
        ensure!(
            manifest
                .processed_evidence_ids
                .iter()
                .collect::<BTreeSet<_>>()
                .len()
                == inventory.len()
                && manifest.processed_evidence_ids.len() == inventory.len()
                && manifest
                    .processed_evidence_ids
                    .iter()
                    .all(|id| inventory.contains_key(id)),
            "whole-source analysis is incomplete"
        );
        self.read_json(&syllabus.coverage)
    }
    /// Worker/coordinator publication seam; strict all-section and batch provenance checks.
    /// Semantic correctness remains needs_review, not certified by metadata existence.
    pub fn record_analysis(
        &self,
        id: &str,
        revision: i64,
        grant: &super::store::AnalysisGrant,
        manifest_ref: &ArtifactRef,
        lesson_ids: &[String],
    ) -> Result<()> {
        ensure!(
            grant.course_id == id && grant.revision == revision,
            "analysis grant ownership mismatch"
        );
        let manifest: AnalysisManifest = self.read_json(manifest_ref)?;
        ensure!(
            manifest.schema_version == 1
                && manifest.complete
                && manifest.source_fingerprint
                    == self.runtime.store.source_fingerprint(id, revision)?
                && nonempty(&manifest.prompt_version, 128),
            "incomplete or stale analysis manifest"
        );
        let inventory = self.runtime.store.evidence_inventory(id, revision)?;
        let coverage: Vec<CoverageEntry> = self.read_json(&manifest.coverage)?;
        validate_coverage(&inventory, lesson_ids, &coverage)?;
        let by_evidence: BTreeMap<_, _> = coverage
            .iter()
            .map(|entry| (entry.evidence_id.as_str(), entry))
            .collect();
        let mut seen = BTreeSet::new();
        for reference in &manifest.batches {
            let batch: AnalysisBatch = self.read_json(reference)?;
            ensure!(
                batch.schema_version == 1
                    && nonempty(&batch.batch_id, 128)
                    && batch.provider == grant.provider
                    && !batch.input_evidence_ids.is_empty()
                    && batch.input_evidence_ids.len() <= 64
                    && batch.input_evidence_ids.len() == batch.summaries.len(),
                "invalid analysis batch"
            );
            for (id, summary) in batch.input_evidence_ids.iter().zip(&batch.summaries) {
                ensure!(
                    inventory.contains_key(id)
                        && seen.insert(id.clone())
                        && summary.evidence_id == *id
                        && nonempty(&summary.summary, 4096)
                        && summary.issues.iter().all(|s| nonempty(s, 2048)),
                    "invalid, foreign or duplicated analysis summary"
                );
                if manifest.prompt_version == "source_roles_v1" {
                    let role = summary
                        .role
                        .context("source role required by analysis contract")?;
                    let expected = if inventory[id].trim().is_empty() {
                        CoverageCategory::Unreadable
                    } else {
                        match role {
                            SourceRole::NavigationOnly => CoverageCategory::IntentionallyExcluded,
                            SourceRole::Substantive | SourceRole::Mixed => {
                                CoverageCategory::Included
                            }
                            SourceRole::Uncertain => {
                                anyhow::bail!("uncertain source role requires review")
                            }
                        }
                    };
                    ensure!(
                        by_evidence[id.as_str()].category == expected,
                        "source role differs from coverage decision"
                    );
                }
            }
        }
        ensure!(
            seen.len() == inventory.len()
                && manifest.processed_evidence_ids.len() == inventory.len()
                && manifest
                    .processed_evidence_ids
                    .iter()
                    .collect::<BTreeSet<_>>()
                    .len()
                    == inventory.len()
                && manifest
                    .processed_evidence_ids
                    .iter()
                    .all(|id| seen.contains(id)),
            "analysis omitted source sections"
        );
        self.runtime.store.record_analysis_result(
            id,
            &grant.id,
            &grant.provider.config_fingerprint,
            manifest_ref,
        )
    }
    pub fn plan_get(&self, id: &str) -> Result<PlanView> {
        let course = self.runtime.store.get(id)?;
        let syllabus = course
            .plan
            .clone()
            .map(serde_json::from_value::<Syllabus>)
            .transpose()?;
        let analysis_complete = syllabus
            .as_ref()
            .is_some_and(|s| self.checked_analysis(id, course.revision, s).is_ok());
        let blockers = if analysis_complete {
            vec![]
        } else {
            vec!["Complete authorized whole-source analysis before approving production.".into()]
        };
        Ok(PlanView {
            course,
            syllabus,
            analysis_complete,
            blockers,
        })
    }
    pub fn coverage_get(
        &self,
        id: &str,
        revision: i64,
        offset: usize,
        limit: usize,
    ) -> Result<CoveragePage> {
        ensure!(
            (1..=100).contains(&limit) && offset <= JS_MAX as usize,
            "invalid coverage pagination"
        );
        let c = self.runtime.store.revision(id, revision)?;
        let syllabus: Syllabus = serde_json::from_value(
            c.plan
                .ok_or_else(|| anyhow::anyhow!("course has no syllabus"))?,
        )?;
        let coverage = self.checked_analysis(id, revision, &syllabus)?;
        let inventory = self.runtime.store.revision_inventory(id, revision)?;
        syllabus.validate(&c.intake, &inventory, &coverage)?;
        let total = coverage.len();
        Ok(CoveragePage {
            entries: coverage.into_iter().skip(offset).take(limit).collect(),
            total,
        })
    }
    pub fn plan_save(
        &self,
        id: &str,
        expected_revision: i64,
        intake: super::store::Intake,
        syllabus: Syllabus,
    ) -> Result<super::store::Course> {
        ensure!(
            syllabus.source_fingerprint
                == self
                    .runtime
                    .store
                    .source_fingerprint(id, expected_revision)?,
            "syllabus source fingerprint changed"
        );
        let coverage = self.checked_analysis(id, expected_revision, &syllabus)?;
        syllabus.validate(
            &intake,
            &self
                .runtime
                .store
                .evidence_inventory(id, expected_revision)?,
            &coverage,
        )?;
        self.runtime.store.save_plan_at(
            id,
            expected_revision,
            intake,
            serde_json::to_value(syllabus)?,
        )
    }
    pub fn plan_approve(
        &self,
        id: &str,
        expected_revision: i64,
        fingerprint: &str,
        saved_provider_fingerprint: &str,
        budget: super::store::Budget,
        pricing: PricingPolicy,
    ) -> Result<super::store::Approval> {
        let c = self.runtime.store.get(id)?;
        ensure!(
            c.revision == expected_revision && c.fingerprint == fingerprint,
            "course revision or plan changed"
        );
        let syllabus: Syllabus =
            serde_json::from_value(c.plan.ok_or_else(|| anyhow::anyhow!("syllabus required"))?)?;
        let coverage = self.checked_analysis(id, expected_revision, &syllabus)?;
        syllabus.validate(
            &c.intake,
            &self
                .runtime
                .store
                .evidence_inventory(id, expected_revision)?,
            &coverage,
        )?;
        ensure!(
            !coverage
                .iter()
                .any(|c| c.category == CoverageCategory::Unresolved),
            "resolve required coverage before production approval"
        );
        self.runtime.store.approve_priced(
            id,
            expected_revision,
            fingerprint,
            saved_provider_fingerprint,
            budget,
            pricing,
        )
    }
}

impl ManualProgress {
    pub fn validate(&self, revision: i64, lesson_ids: &[String]) -> Result<()> {
        ensure!(
            self.revision == revision
                && revision > 0
                && (revision as u64) <= JS_MAX
                && self.position.is_finite()
                && (0.0..=1.0).contains(&self.position),
            "invalid reader progress revision or position"
        );
        ensure!(
            self.last_lesson_id
                .as_ref()
                .is_none_or(|id| lesson_ids.contains(id)),
            "unknown last lesson"
        );
        ensure!(
            self.completed_lesson_ids.len()
                == self
                    .completed_lesson_ids
                    .iter()
                    .collect::<BTreeSet<_>>()
                    .len()
                && self
                    .completed_lesson_ids
                    .iter()
                    .all(|id| lesson_ids.contains(id)),
            "unknown or duplicate completed lesson"
        );
        Ok(())
    }
}
