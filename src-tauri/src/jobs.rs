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

pub struct Job {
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
        Self { id, cancel, app: app.clone() }
    }

    pub fn progress(&self, done: usize, total: usize, label: &str) {
        let _ = self.app.emit("job-progress", Progress { job_id: &self.id, done, total, label });
    }

    /// Call between steps; returns `Cancelled` once the user has cancelled.
    pub fn check(&self) -> AppResult<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(AppError::Cancelled) } else { Ok(()) }
    }
}

impl Drop for Job {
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
