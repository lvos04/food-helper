pub mod ai;
pub mod api;
pub mod backup;
pub mod db;
pub mod domain;
pub mod events;
pub mod jobs;
pub mod prijsprofeet;
pub mod service;
pub mod sources;
pub mod v3;

use serde_json::json;

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub extra: Option<serde_json::Value>,
}
pub type Res<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        ApiError { status, code, message: message.into(), extra: None }
    }
    pub fn with(mut self, extra: serde_json::Value) -> Self {
        self.extra = Some(extra);
        self
    }
    pub fn body(&self) -> serde_json::Value {
        json!({"code": self.code, "message": self.message, "details": self.extra})
    }
}
pub fn not_found(what: &str) -> ApiError {
    ApiError::new(404, "niet_gevonden", format!("{what} niet gevonden."))
}
/// 422 met de naam van het veld
pub fn invalid(field: &str, message: impl Into<String>) -> ApiError {
    ApiError::new(422, "ongeldig", message).with(json!({ "veld": field }))
}
impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!("database: {e}");
        ApiError::new(500, "database", "De database gaf een fout. Probeer het opnieuw.")
    }
}
impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        invalid("json", format!("Gegevens niet leesbaar: {e}"))
    }
}
impl axum::response::IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        let s = axum::http::StatusCode::from_u16(self.status).unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        (s, axum::Json(self.body())).into_response()
    }
}

#[derive(Clone)]
pub struct App {
    pub db: sqlx::PgPool,
    pub cfg: std::sync::Arc<Config>,
    pub http: reqwest::Client,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub data_dir: std::path::PathBuf,
    pub backup_copy_dir: Option<std::path::PathBuf>,
    pub backup_passphrase: Option<String>,
    pub checkjebon_url: String,
    pub checkjebon_atom_url: String,
    pub prijsprofeet_url: String,
    /// Niet nodig; een gratis sleutel geeft alleen een ruimere limiet.
    pub prijsprofeet_key: Option<String>,
    pub prijsprofeet_pause_ms: u64,
    pub openai_key: Option<String>,
    pub openai_model: Option<String>,
    pub openai_url: String,
    pub anthropic_key: Option<String>,
    pub anthropic_model: Option<String>,
    pub anthropic_url: String,
    /// microcent per 1000 tokens: invoer, uitvoer. Zonder tarief blijft de taak lokaal.
    pub openai_price: Option<(i64, i64)>,
    pub anthropic_price: Option<(i64, i64)>,
    pub ai_studio_url: Option<String>,
    pub ai_studio_model: String,
    pub hub_url: Option<String>,
    pub hub_token: Option<String>,
    pub hub_fingerprint: Option<String>,
    pub gateway_url: Option<String>,
    pub gateway_upstream: Option<String>,
    pub gateway_proxy_key: Option<String>,
}

impl Config {
    pub fn from_env() -> Self {
        let v = |k: &str| {
            if let Some(f) = std::env::var(format!("{k}_FILE")).ok().filter(|f| !f.is_empty()) {
                return std::fs::read_to_string(f).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            }
            std::env::var(k).ok().filter(|s| !s.trim().is_empty())
        };
        let price = |k: &str| v(k).and_then(|s| s.split_once(',').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?))));
        Config {
            data_dir: v("LFM_DATA_DIR").unwrap_or_else(|| "/data".into()).into(),
            backup_copy_dir: v("LFM_BACKUP_COPY_DIR").map(Into::into),
            backup_passphrase: v("LFM_BACKUP_PASSPHRASE"),
            checkjebon_url: v("LFM_CHECKJEBON_URL").unwrap_or_else(|| "https://raw.githubusercontent.com/supermarkt/checkjebon/main/data/supermarkets.json".into()),
            checkjebon_atom_url: v("LFM_CHECKJEBON_ATOM_URL").unwrap_or_else(|| "https://github.com/supermarkt/checkjebon/commits/main/data/supermarkets.json.atom".into()),
            prijsprofeet_url: v("LFM_PRIJSPROFEET_URL").unwrap_or_else(|| "https://www.prijsprofeet.nl".into()),
            prijsprofeet_key: v("LFM_PRIJSPROFEET_KEY"),
            // Zonder sleutel zijn 30 verzoeken per minuut toegestaan.
            prijsprofeet_pause_ms: 2200,
            openai_key: v("OPENAI_API_KEY"),
            openai_model: v("OPENAI_MODEL"),
            openai_url: v("OPENAI_BASE_URL").unwrap_or_else(|| "https://api.openai.com".into()),
            anthropic_key: v("ANTHROPIC_API_KEY"),
            anthropic_model: v("ANTHROPIC_MODEL"),
            anthropic_url: v("ANTHROPIC_BASE_URL").unwrap_or_else(|| "https://api.anthropic.com".into()),
            openai_price: price("OPENAI_MICROCENT_PER_1K"),
            anthropic_price: price("ANTHROPIC_MICROCENT_PER_1K"),
            ai_studio_url: v("AI_STUDIO_URL"),
            ai_studio_model: v("AI_STUDIO_MODEL").unwrap_or_else(|| "llama3.2".into()),
            hub_url: v("HUB_URL"),
            hub_token: v("HUB_ENROLLMENT_TOKEN"),
            hub_fingerprint: v("HUB_KEY_FINGERPRINT"),
            gateway_url: v("GATEWAY_URL"),
            gateway_upstream: v("GATEWAY_UPSTREAM"),
            gateway_proxy_key: v("GATEWAY_PROXY_KEY"),
        }
    }
}
