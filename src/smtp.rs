use crate::{Email, Error, Receipt};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    /// Connect in plain text, then require an upgrade to TLS (usually port 587).
    StartTls,
    /// TLS from the first byte (usually port 465).
    Tls,
    /// No encryption. Only allowed for a server on this machine.
    None,
}

pub struct Smtp {
    transport: AsyncSmtpTransport<Tokio1Executor>,
}

impl Smtp {
    pub fn new(
        host: &str,
        port: Option<u16>,
        security: Security,
        credentials: Option<(String, String)>,
    ) -> Result<Self, Error> {
        let bad = |e: lettre::transport::smtp::Error| Error::Invalid(format!("SMTP setup: {e}"));
        let mut builder = match security {
            Security::StartTls => {
                AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host).map_err(bad)?
            }
            Security::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host).map_err(bad)?,
            Security::None if crate::is_loopback(host) => {
                AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
            }
            Security::None => {
                return Err(Error::Invalid(format!(
                    "refusing to send unencrypted mail to {host}; use starttls or tls"
                )))
            }
        };
        if let Some(port) = port {
            builder = builder.port(port);
        }
        if let Some((user, password)) = credentials {
            builder = builder.credentials(Credentials::new(user, password));
        }
        Ok(Self {
            transport: builder.timeout(Some(Duration::from_secs(30))).build(),
        })
    }

    pub async fn send(&self, email: &Email) -> Result<Receipt, Error> {
        let message = email.to_mime()?;
        let response = self
            .transport
            .send(message)
            .await
            .map_err(|e| Error::Send(e.to_string()))?;
        Ok(Receipt {
            id: None,
            detail: response.message().collect::<Vec<_>>().join(" "),
            recipients: email.recipient_count(),
        })
    }
}
