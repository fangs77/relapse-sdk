use std::{fmt, io};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    ConnectionFailed,
    Disconnected,
    ProtocolError,
    ChannelRejected,
    MessageTooLarge,
    Backpressure,
    NotReady,
    ExecutionFailed,
    SessionChanged,
    Timeout,
    Aborted,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::ConnectionFailed => "connection_failed",
            ErrorCode::Disconnected => "disconnected",
            ErrorCode::ProtocolError => "protocol_error",
            ErrorCode::ChannelRejected => "channel_rejected",
            ErrorCode::MessageTooLarge => "message_too_large",
            ErrorCode::Backpressure => "backpressure",
            ErrorCode::NotReady => "not_ready",
            ErrorCode::ExecutionFailed => "execution_failed",
            ErrorCode::SessionChanged => "session_changed",
            ErrorCode::Timeout => "timeout",
            ErrorCode::Aborted => "aborted",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Error {
    Relapse { code: ErrorCode, message: String },
    InvalidArgument(String),
    Io { kind: io::ErrorKind, message: String },
    Json(String),
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn code(&self) -> Option<ErrorCode> {
        match self {
            Error::Relapse { code, .. } => Some(*code),
            _ => None,
        }
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, Error::Io { kind: io::ErrorKind::NotFound, .. })
    }

    pub(crate) fn relapse(code: ErrorCode, message: impl Into<String>) -> Error {
        Error::Relapse { code, message: message.into() }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Error {
        Error::InvalidArgument(message.into())
    }

    pub(crate) fn other(message: impl Into<String>) -> Error {
        Error::Other(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Relapse { message, .. } | Error::InvalidArgument(message) | Error::Io { message, .. } | Error::Json(message) | Error::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        Error::Io { kind: error.kind(), message: error.to_string() }
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Error {
        Error::Json(error.to_string())
    }
}
