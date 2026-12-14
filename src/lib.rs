use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Address {
    pub email: String,
    pub name: Option<String>,
}

impl Address {
    pub fn new(email: impl Into<String>) -> Result<Self, MailhookError> {
        let email = email.into();
        if valid_email(&email) {
            Ok(Self { email, name: None })
        } else {
            Err(MailhookError::InvalidRecipient(email))
        }
    }

    pub fn named(email: impl Into<String>, name: impl Into<String>) -> Result<Self, MailhookError> {
        let mut address = Self::new(email.into())?;
        address.name = Some(name.into());
        Ok(address)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Email {
    pub from: Address,
    pub to: Vec<Address>,
    pub subject: String,
    pub text: Option<String>,
    pub html: Option<String>,
}

impl Email {
    pub fn new(
        from: Address,
        to: Vec<Address>,
        subject: impl Into<String>,
    ) -> Result<Self, MailhookError> {
        if to.is_empty() {
            return Err(MailhookError::MissingRecipient);
        }
        let subject = subject.into();
        if subject.trim().is_empty() {
            return Err(MailhookError::MissingSubject);
        }
        Ok(Self {
            from,
            to,
            subject,
            text: None,
            html: None,
        })
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn html(mut self, html: impl Into<String>) -> Self {
        self.html = Some(html.into());
        self
    }
}

#[derive(Debug)]
pub enum MailhookError {
    InvalidRecipient(String),
    MissingRecipient,
    MissingSubject,
    Http(String),
}

impl std::fmt::Display for MailhookError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRecipient(email) => write!(formatter, "Invalid recipient: {email}"),
            Self::MissingRecipient => write!(formatter, "At least one recipient is required"),
            Self::MissingSubject => write!(formatter, "A subject is required"),
            Self::Http(message) => write!(formatter, "HTTP error: {message}"),
        }
    }
}

impl std::error::Error for MailhookError {}

pub fn valid_email(email: &str) -> bool {
    let email = email.trim();
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !email.chars().any(char::is_whitespace)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct SendResult {
    pub provider_status: u16,
    pub recipient_count: usize,
}

pub struct Provider {
    endpoint: String,
    api_key: String,
    client: reqwest::Client,
}

impl Provider {
    pub fn new(
        endpoint: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Result<Self, MailhookError> {
        let endpoint = endpoint.into();
        if reqwest::Url::parse(&endpoint).is_err() {
            return Err(MailhookError::Http("Invalid endpoint URL".to_string()));
        }
        Ok(Self {
            endpoint,
            api_key: api_key.into(),
            client: reqwest::Client::new(),
        })
    }

    pub async fn send(&self, email: &Email) -> Result<SendResult, MailhookError> {
        let response = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .json(email)
            .send()
            .await
            .map_err(|error| MailhookError::Http(error.to_string()))?;
        let status = response.status();
        if status.is_success() {
            Ok(SendResult {
                provider_status: status.as_u16(),
                recipient_count: email.to.len(),
            })
        } else {
            Err(MailhookError::Http(format!("HTTP {}", status.as_u16())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_email_addresses() {
        assert!(valid_email("hello@example.com"));
        assert!(!valid_email("not-an-email"));
        assert!(!valid_email("hello @example.com"));
    }

    #[test]
    fn builds_email_payload() {
        let from = Address::named("sender@example.com", "Atlas").unwrap();
        let to = vec![Address::new("team@example.com").unwrap()];
        let email = Email::new(from, to, "Deployment complete")
            .unwrap()
            .text("All checks passed");
        assert_eq!(email.subject, "Deployment complete");
        assert_eq!(email.text.as_deref(), Some("All checks passed"));
    }

    #[test]
    fn rejects_empty_recipients() {
        let from = Address::new("sender@example.com").unwrap();
        assert!(Email::new(from, vec![], "Subject").is_err());
    }
}
