//! Parallel, verified downloads into temp files next to where they'll be installed, so
//! the final step is a rename on the same disk.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use tokio::sync::Semaphore;

use crate::content::Source;
use crate::error::{AppError, AppResult};
use crate::http::{self, Expect};
use crate::jobs::Job;
use crate::sources::VersionInfo;
use crate::util;

pub struct Fetch {
    pub label: String,
    pub url: String,
    pub expect: Expect,
    pub tmp: PathBuf,
}

impl Fetch {
    /// A version's file, downloaded to `<dir>/<file name>.fluxwb-part`. Fails when the
    /// author blocked third-party downloads or the source gave no checksum to verify
    /// (GitHub excepted: it only has digests for assets uploaded since mid-2025).
    pub fn from_version(label: &str, dir: &Path, v: &VersionInfo) -> AppResult<Self> {
        let url = v
            .download_url
            .clone()
            .ok_or_else(|| AppError::Invalid(format!("{label} can only be downloaded from its website")))?;
        if v.source != Source::GitHub && v.sha1.is_none() && v.sha512.is_none() && v.sha256.is_none() {
            return Err(AppError::Invalid(format!("{label} has no checksum to verify the download")));
        }
        Ok(Self {
            label: label.to_string(),
            url,
            expect: Expect {
                sha1: v.sha1.clone(),
                sha512: v.sha512.clone(),
                sha256: v.sha256.clone(),
                size: None,
            },
            tmp: util::child(dir, &format!("{}.fluxwb-part", v.file_name))?,
        })
    }
}

/// Downloads everything, `concurrency` at a time. Returns each item's result in order.
/// If the job is cancelled, removes what was downloaded and returns `Cancelled`.
pub async fn fetch_all(job: &Job, concurrency: u8, items: &[Fetch]) -> AppResult<Vec<AppResult<()>>> {
    let sem = Arc::new(Semaphore::new(concurrency.max(1).into()));
    let handles: Vec<_> = items
        .iter()
        .map(|f| {
            let (sem, job, url, tmp, expect) =
                (sem.clone(), job.clone(), f.url.clone(), f.tmp.clone(), f.expect.clone());
            tauri::async_runtime::spawn(async move {
                let _permit = sem.acquire_owned().await;
                http::download(&url, &tmp, &expect, || job.cancelled()).await
            })
        })
        .collect();
    let mut out = Vec::with_capacity(items.len());
    for (n, (f, h)) in items.iter().zip(handles).enumerate() {
        job.progress(n, items.len(), &f.label);
        out.push(h.await.map_err(|e| AppError::Invalid(e.to_string())).and_then(|r| r));
    }
    if job.cancelled() {
        discard(items, &out);
        return Err(AppError::Cancelled);
    }
    job.progress(items.len(), items.len(), "");
    Ok(out)
}

/// Removes the temp files of downloads that succeeded.
pub fn discard(items: &[Fetch], results: &[AppResult<()>]) {
    for (f, r) in items.iter().zip(results) {
        if r.is_ok() {
            let _ = fs::remove_file(&f.tmp);
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub file_name: String,
    pub error: String,
}

/// Outcome of a batch that changed files in an instance.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub snapshot_id: Option<i64>,
    pub done: usize,
    pub failed: Vec<Failure>,
}
