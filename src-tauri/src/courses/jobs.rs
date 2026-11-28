//! Only real, local health probes; no provider/generation execution surface.
use super::{
    artifacts::Artifact,
    runtime::CourseRuntime,
    store::{CompletedAssets, Task, TaskAsset, TaskKind, TaskStatus},
    worker::{ProbeCancellation, WorkerSupervisor},
};
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{io::Write, sync::Arc, time::Duration};

pub enum ProbeMode {
    Start,
    Resume,
    Retry,
}
pub struct CourseJobs {
    runtime: Arc<CourseRuntime>,
    worker: WorkerSupervisor,
}
struct Attempt<'a> {
    runtime: &'a CourseRuntime,
    task: Option<Task>,
}
impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if let Some(t) = &self.task {
            // Only this exact Running attempt can change; a newer approval/attempt is untouched.
            if self.runtime.store.finish_probe_attempt(t, false).is_err() {
                log::warn!("course probe interruption persistence failed: course={} task={} revision={} attempt={}",t.course_id,t.key,t.revision,t.attempt);
            }
        }
    }
}
impl CourseJobs {
    pub fn new(runtime: Arc<CourseRuntime>, worker: WorkerSupervisor) -> Self {
        Self { runtime, worker }
    }
    pub async fn probe(
        &self,
        id: &str,
        approval: &str,
        key: &str,
        mode: ProbeMode,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<Task> {
        let _slot = self
            .runtime
            .active_job
            .try_lock()
            .map_err(|_| anyhow::anyhow!("a course job is already active"))?;
        let c = self.runtime.store.get(id)?;
        ensure!(
            c.active_approval_id.as_deref() == Some(approval),
            "active matching approval required"
        );
        let t = match mode {
            ProbeMode::Start => self
                .runtime
                .store
                .begin_task(id, approval, key, TaskKind::Text)?,
            ProbeMode::Resume => {
                ensure!(
                    self.runtime.store.get_task(id, key)?.kind == TaskKind::Text,
                    "probe requires a text task"
                );
                self.runtime.store.resume(id, key, approval)?
            }
            ProbeMode::Retry => {
                ensure!(
                    self.runtime.store.get_task(id, key)?.kind == TaskKind::Text,
                    "probe requires a text task"
                );
                self.runtime.store.retry(id, key, approval)?
            }
        };
        if t.status == TaskStatus::Completed {
            let assets = self.runtime.store.get_task_assets(id, key)?;
            if assets.len() != 1
                || assets[0].name != "probe_receipt"
                || assets.iter().any(|a| {
                    self.runtime
                        .assets
                        .verify(&Artifact {
                            sha256: a.sha256.clone(),
                            bytes: a.bytes,
                        })
                        .is_err()
                })
            {
                self.runtime
                    .store
                    .invalidate_task_assets(&CompletedAssets { task: t, assets })?;
                bail!("saved probe assets are invalid; explicit resume required");
            }
            return self
                .runtime
                .store
                .current_completed_binding(&CompletedAssets { task: t, assets });
        }
        ensure!(
            t.status == TaskStatus::Running,
            "explicit resume or retry required"
        );
        let mut attempt = Attempt {
            runtime: &self.runtime,
            task: Some(t.clone()),
        };
        let execution = async {
            let result = self
                .worker
                .probe(id, key, t.attempt, deadline, cancel)
                .await
                .map_err(|e| anyhow::anyhow!("{}", e.code))?;
            let receipt = serde_json::to_vec(&serde_json::json!({
                "protocol": 1, "course_id": id, "revision": t.revision,
                "approval_id": approval, "task_id": key, "attempt": t.attempt,
                "result": {"worker": result.worker, "operations": result.operations}
            }))?;
            ensure!(receipt.len() <= 65536, "probe receipt exceeds limit");
            let hash = format!("{:x}", Sha256::digest(&receipt));
            let mut file = tempfile::tempfile().context("create private probe receipt")?;
            file.write_all(&receipt)?;
            file.sync_all()?;
            let asset = self
                .runtime
                .assets
                .publish(file, receipt.len() as u64, &hash)?;
            self.runtime.store.complete_with_assets(
                id,
                approval,
                key,
                t.attempt,
                &[TaskAsset {
                    name: "probe_receipt".into(),
                    sha256: asset.sha256,
                    bytes: asset.bytes,
                }],
            )
        }
        .await;
        match execution {
            Ok(done) => {
                attempt.task = None;
                Ok(done)
            }
            Err(error) => {
                let cancelled = error.to_string() == "worker_cancelled"
                    || error.to_string() == "worker_timeout";
                self.runtime
                    .store
                    .finish_probe_attempt(&t, !cancelled)
                    .with_context(|| {
                        format!("probe failed ({error}); persisting attempt outcome also failed")
                    })?;
                attempt.task = None;
                Err(error)
            }
        }
    }
}
