//! The FluxWB API contract: every request and response body the desktop app and the
//! API exchange lives here, so the two can't drift apart.

use serde::{Deserialize, Serialize};

/// `GET /health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub status: String,
    pub version: String,
    /// The database answered; false means the API is up but degraded.
    pub database: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_uses_camel_case_json() {
        let h = Health { status: "ok".into(), version: "0.1.0".into(), database: true };
        let json = serde_json::to_string(&h).unwrap();
        assert_eq!(json, r#"{"status":"ok","version":"0.1.0","database":true}"#);
        assert_eq!(serde_json::from_str::<Health>(&json).unwrap(), h);
    }
}
