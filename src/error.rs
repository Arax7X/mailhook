use std::fmt;

#[derive(Debug)]
pub enum Error {
    /// The message or the transport settings are wrong. Nothing was sent.
    Invalid(String),
    /// The server or provider refused the message, or could not be reached.
    Send(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(f, "{message}"),
            Self::Send(message) => write!(f, "send failed: {message}"),
        }
    }
}

impl std::error::Error for Error {}
