use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("data error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("keychain error: {0}")]
    Keyring(#[from] keyring::Error),
    #[error("{0}")]
    Tauri(#[from] tauri::Error),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("network error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("{0}")]
    Api(String),
    #[error("Cancelled")]
    Cancelled,
    #[error("Your Microsoft sign-in has expired. Sign in again.")]
    SignInAgain,
    #[error("{0}")]
    Invalid(String),
}

impl AppError {
    /// Couldn't reach the server at all (as opposed to the server saying no).
    pub fn is_offline(&self) -> bool {
        matches!(self, AppError::Http(e) if e.is_connect() || e.is_timeout())
    }
}

// Tauri commands send errors to the frontend as plain strings.
impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let msg = self.to_string();
        if !matches!(self, AppError::Cancelled) {
            crate::logs::error(&msg);
        }
        s.serialize_str(&msg)
    }
}

pub type AppResult<T> = Result<T, AppError>;
