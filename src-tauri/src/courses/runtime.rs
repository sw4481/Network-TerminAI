//! Process-lifetime ownership of course scheduling and startup recovery.
use super::{
    artifacts::{Artifact, ArtifactStore},
    store::CourseStore,
};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use rusqlite::Connection;
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct CourseRuntime {
    pub store: CourseStore,
    pub assets: ArtifactStore,
    #[cfg(unix)]
    pub(crate) media_root: PathBuf,
    pub(crate) active_job: tokio::sync::Mutex<()>,
    pub(crate) controls: Mutex<std::collections::HashMap<String, super::worker::ProbeCancellation>>,
    pub(crate) requests: Mutex<()>,
    pub(crate) closing: std::sync::atomic::AtomicBool,
    pub(crate) crawl_last: parking_lot::Mutex<tokio::time::Instant>,
    _lock: File,
}

impl CourseRuntime {
    /// Serialize native edit/dispatch/cancel preflights without holding a database lock.
    pub fn workspace_request(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.requests.lock()
    }
    /// `db_path` is the application's native database path, never frontend input.
    /// Keep this runtime alive for every worker/store operation it authorizes.
    pub fn open(conn: Arc<Mutex<Connection>>, db_path: &Path) -> Result<Self> {
        let canonical_db = db_path
            .canonicalize()
            .context("course runtime unavailable: cannot resolve existing database path")?;
        let mut assets_path = canonical_db.clone().into_os_string();
        assets_path.push(".courses-assets");
        let assets_path = PathBuf::from(assets_path);
        #[cfg(unix)]
        let media_root = {
            let mut media_path = canonical_db.clone().into_os_string();
            media_path.push(".courses-media");
            PathBuf::from(media_path)
        };
        let mut lock_path = canonical_db.into_os_string();
        lock_path.push(".courses.lock");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .context("course runtime unavailable: cannot open ownership file")?;
        lock.try_lock().map_err(|error| {
            anyhow::anyhow!(
                "course runtime unavailable: ownership lock busy or unsupported: {error}"
            )
        })?;
        let assets = ArtifactStore::new(&assets_path)
            .context("open managed course assets (Unix required)")?;
        let store = CourseStore::new(conn);
        for binding in store.completed_asset_bindings()? {
            if binding.assets.is_empty()
                || binding.assets.iter().any(|a| {
                    assets
                        .verify(&Artifact {
                            sha256: a.sha256.clone(),
                            bytes: a.bytes,
                        })
                        .is_err()
                })
            {
                store.invalidate_task_assets(&binding)?;
            }
        }
        store.recover_workspace_jobs()?;
        store.reconcile_costs()?;
        store.interrupt_orphan_crawls()?;
        store
            .interrupt_orphan_tasks()
            .context("recover interrupted course tasks")?;
        // Never unlink the companion file: deleting it permits competing lock inodes.
        Ok(Self {
            store,
            assets,
            #[cfg(unix)]
            media_root,
            active_job: tokio::sync::Mutex::new(()),
            controls: Mutex::new(std::collections::HashMap::new()),
            requests: Mutex::new(()),
            closing: std::sync::atomic::AtomicBool::new(false),
            crawl_last: parking_lot::Mutex::new(tokio::time::Instant::now()),
            _lock: lock,
        })
    }
}
