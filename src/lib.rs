//! Send email over SMTP, Resend, Postmark or your own webhook.

mod api;
mod error;
mod message;
mod smtp;

pub use api::{Api, Provider};
pub use error::Error;
pub use message::{Address, Attachment, Email};
pub use smtp::{Security, Smtp};

/// What the server said after it accepted a message.
/// Accepted is not the same as delivered to the inbox.
#[derive(Clone, Debug, PartialEq)]
pub struct Receipt {
    pub id: Option<String>,
    pub detail: String,
    pub recipients: usize,
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}
