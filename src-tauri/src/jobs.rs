//! Long operations report progress to the UI as `job-progress` events and can be
//! cancelled. The frontend picks the job id so it can cancel before the call returns.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::error::{AppError, AppResult};

#[derive(Default)]
pub struct Jobs(Mutex<HashMap<String, Arc<AtomicBool>>>);

/// Cheap to clone; the job stays cancellable until the last clone is dropped.
#[derive(Clone)]
pub struct Job(Arc<Inner>);

struct Inner {
    id: String,
    cancel: Arc<AtomicBool>,
    app: AppHandle,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress<'a> {
    job_id: &'a str,
    done: usize,
    total: usize,
    label: &'a str,
}

impl Job {
    pub fn start(app: &AppHandle, id: String) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        app.state::<Jobs>().0.lock().unwrap().insert(id.clone(), cancel.clone());
        Self(Arc::new(Inner { id, cancel, app: app.clone() }))
    }

    pub fn progress(&self, done: usize, total: usize, label: &str) {
        let _ = self.0.app.emit("job-progress", Progress { job_id: &self.0.id, done, total, label });
    }

    pub fn cancelled(&self) -> bool {
        self.0.cancel.load(Ordering::Relaxed)
    }

    /// Call between steps; returns `Cancelled` once the user has cancelled.
    pub fn check(&self) -> AppResult<()> {
        if self.cancelled() { Err(AppError::Cancelled) } else { Ok(()) }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.app.state::<Jobs>().0.lock().unwrap().remove(&self.id);
    }
}

#[tauri::command]
pub fn cancel_job(jobs: State<Jobs>, job_id: String) {
    if let Some(flag) = jobs.0.lock().unwrap().get(&job_id) {
        flag.store(true, Ordering::Relaxed);
    }
}
