use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiRoomError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Serial port error: {0}")]
    Serial(String),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Permission or sandbox error: {0}")]
    Permission(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, AiRoomError>;
