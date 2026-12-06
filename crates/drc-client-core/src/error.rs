//! The error of the client core: what the identity store and the hello credential report to the
//! gate, which prints the message and exits with a code of its own.

use std::fmt;

#[derive(Debug)]
pub enum ClientError {
    /// Local I/O of the identity file.
    Io(String),
    /// A stored file or a value is not what the format allows.
    Protocol(String),
}

impl ClientError {
    pub fn message(&self) -> &str {
        match self {
            ClientError::Io(message) | ClientError::Protocol(message) => message,
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message())
    }
}

impl std::error::Error for ClientError {}

impl From<std::io::Error> for ClientError {
    fn from(e: std::io::Error) -> Self {
        ClientError::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, ClientError>;
