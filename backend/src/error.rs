use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

/// Error type shared by every API handler. It renders as `{"error": "..."}`
/// with a matching status code; internal details are logged, never returned.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("authentication required")]
    Unauthorized,
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Conflict(String),
    #[error("not found")]
    NotFound,
    #[error("too many attempts, try again in {0} seconds")]
    TooManyRequests(u64),
    /// The action waits for approval on the user's phone (HTTP 428). The
    /// value tells the web app which request to wait for.
    #[error("approve this on your phone")]
    ApprovalRequired(serde_json::Value),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        Self::Internal(err.into())
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        Self::Internal(err.into())
    }
}

impl From<feather_core::CoreError> for AppError {
    fn from(err: feather_core::CoreError) -> Self {
        use feather_core::ErrorKind as K;
        match err.kind {
            K::BadRequest => Self::BadRequest(err.message),
            K::Forbidden => Self::Forbidden(err.message),
            K::NotFound => Self::BadRequest(err.message),
            K::Conflict => Self::Conflict(err.message),
            K::Unavailable => Self::Unavailable(err.message),
            K::Internal => Self::Internal(anyhow::anyhow!(err.message)),
        }
    }
}

impl From<bollard::errors::Error> for AppError {
    fn from(err: bollard::errors::Error) -> Self {
        use bollard::errors::Error as E;
        match err {
            E::DockerResponseServerError { status_code, message } => match status_code {
                404 => Self::BadRequest(message),
                409 => Self::Conflict(message),
                400 => Self::BadRequest(message),
                _ => Self::Internal(anyhow::anyhow!("docker returned {status_code}: {message}")),
            },
            E::IOError { .. }
            | E::HyperResponseError { .. }
            | E::HyperLegacyError { .. }
            | E::HttpClientError { .. }
            | E::RequestTimeoutError
            | E::SocketNotFoundError(_) => {
                Self::Unavailable("Docker is not running or its socket is not reachable".into())
            }
            other => Self::Internal(other.into()),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::TooManyRequests(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::ApprovalRequired(_) => StatusCode::PRECONDITION_REQUIRED,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        if let Self::ApprovalRequired(approval) = &self {
            return (status, Json(json!({ "error": self.to_string(), "approval": approval }))).into_response();
        }
        let message = match &self {
            Self::Internal(err) => {
                tracing::error!(error = ?err, "internal error");
                "internal server error".to_owned()
            }
            other => other.to_string(),
        };
        let mut response = (status, Json(json!({ "error": message }))).into_response();
        if let Self::TooManyRequests(secs) = self {
            if let Ok(value) = HeaderValue::from_str(&secs.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response
    }
}

pub type ApiResult<T> = Result<T, AppError>;
