//! User-facing errors returned from Tauri commands.

use serde::Serialize;

/// Serialized to the frontend as `{ message, code? }`.
#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

impl ApiError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), code: None }
    }

    pub fn with_code(message: impl Into<String>, code: &str) -> Self {
        Self { message: message.into(), code: Some(code.to_string()) }
    }

    pub fn cancelled() -> Self {
        Self::with_code("Cancelled", "cancelled")
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

impl From<lopdf::Error> for ApiError {
    fn from(e: lopdf::Error) -> Self {
        Self::new(format!("PDF error: {e}"))
    }
}

impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        Self::new(format!("I/O error: {e}"))
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
