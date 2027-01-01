//! HTTP transports: Resend, Postmark and a generic JSON webhook.

use crate::{Address, Email, Error, Receipt};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Map, Value};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Resend,
    Postmark,
    /// POSTs the `Email` struct as JSON with a bearer token, for your own service.
    Webhook,
}

impl Provider {
    fn default_endpoint(self) -> Option<&'static str> {
        match self {
            Self::Resend => Some("https://api.resend.com/emails"),
            Self::Postmark => Some("https://api.postmarkapp.com/email"),
            Self::Webhook => None,
        }
    }

    /// The exact JSON body this provider receives.
    pub fn payload(self, email: &Email) -> Result<Value, Error> {
        email.validate()?;
        match self {
            Self::Resend => resend(email),
            Self::Postmark => postmark(email),
            Self::Webhook => serde_json::to_value(email).map_err(|e| Error::Invalid(e.to_string())),
        }
    }
}

fn headers(list: &[Address]) -> Result<Vec<String>, Error> {
    list.iter().map(Address::header).collect()
}

fn resend(email: &Email) -> Result<Value, Error> {
    let mut body = Map::new();
    body.insert("from".into(), email.from.header()?.into());
    body.insert("to".into(), headers(&email.to)?.into());
    body.insert("subject".into(), email.subject.clone().into());
    if !email.cc.is_empty() {
        body.insert("cc".into(), headers(&email.cc)?.into());
    }
    if !email.bcc.is_empty() {
        body.insert("bcc".into(), headers(&email.bcc)?.into());
    }
    if let Some(reply_to) = &email.reply_to {
        body.insert("reply_to".into(), reply_to.header()?.into());
    }
    if let Some(text) = &email.text {
        body.insert("text".into(), text.clone().into());
    }
    if let Some(html) = &email.html {
        body.insert("html".into(), html.clone().into());
    }
    if !email.attachments.is_empty() {
        let files: Vec<Value> = email
            .attachments
            .iter()
            .map(|f| json!({ "filename": f.filename, "content": STANDARD.encode(&f.content) }))
            .collect();
        body.insert("attachments".into(), files.into());
    }
    Ok(body.into())
}

fn postmark(email: &Email) -> Result<Value, Error> {
    let join = |list: &[Address]| headers(list).map(|h| h.join(", "));
    let mut body = Map::new();
    body.insert("From".into(), email.from.header()?.into());
    body.insert("To".into(), join(&email.to)?.into());
    body.insert("Subject".into(), email.subject.clone().into());
    if !email.cc.is_empty() {
        body.insert("Cc".into(), join(&email.cc)?.into());
    }
    if !email.bcc.is_empty() {
        body.insert("Bcc".into(), join(&email.bcc)?.into());
    }
    if let Some(reply_to) = &email.reply_to {
        body.insert("ReplyTo".into(), reply_to.header()?.into());
    }
    if let Some(text) = &email.text {
        body.insert("TextBody".into(), text.clone().into());
    }
    if let Some(html) = &email.html {
        body.insert("HtmlBody".into(), html.clone().into());
    }
    if !email.attachments.is_empty() {
        let files: Vec<Value> = email
            .attachments
            .iter()
            .map(|f| {
                json!({
                    "Name": f.filename,
                    "Content": STANDARD.encode(&f.content),
                    "ContentType": f.content_type,
                })
            })
            .collect();
        body.insert("Attachments".into(), files.into());
    }
    Ok(body.into())
}

/// The wait the server asked for in seconds, never longer than half a minute.
fn wait_before_retry(headers: &reqwest::header::HeaderMap) -> Duration {
    let asked = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    Duration::from_secs(asked.unwrap_or(1).min(30))
}

pub struct Api {
    provider: Provider,
    endpoint: reqwest::Url,
    key: String,
    client: reqwest::Client,
}

impl Api {
    /// `endpoint` overrides the provider's address and is required for a webhook.
    pub fn new(
        provider: Provider,
        key: impl Into<String>,
        endpoint: Option<&str>,
    ) -> Result<Self, Error> {
        let endpoint = endpoint
            .or(provider.default_endpoint())
            .ok_or_else(|| Error::Invalid("a webhook needs an endpoint URL".into()))?;
        let endpoint = reqwest::Url::parse(endpoint)
            .map_err(|_| Error::Invalid(format!("invalid endpoint URL: {endpoint:?}")))?;
        let local = endpoint.host_str().is_some_and(crate::is_loopback);
        if endpoint.scheme() != "https" && !(endpoint.scheme() == "http" && local) {
            return Err(Error::Invalid(
                "the endpoint must use https so the API key stays private".into(),
            ));
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            // A redirect could carry the key or the message to another host.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(Self {
            provider,
            endpoint,
            key: key.into(),
            client,
        })
    }

    /// Why the request did not get through. Only the server is named, because
    /// the path or query of a webhook address is often a secret of its own.
    fn unreachable(&self, error: reqwest::Error) -> String {
        let error = error.without_url();
        let mut cause: &dyn std::error::Error = &error;
        while let Some(deeper) = cause.source() {
            cause = deeper;
        }
        let server = self.endpoint.origin().ascii_serialization();
        if error.is_timeout() {
            format!("{server} did not answer in time")
        } else {
            format!("could not reach {server}: {cause}")
        }
    }

    async fn post(&self, body: &Value) -> Result<reqwest::Response, Error> {
        let request = self.client.post(self.endpoint.clone()).json(body);
        let request = match self.provider {
            Provider::Postmark => request
                .header("Accept", "application/json")
                .header("X-Postmark-Server-Token", &self.key),
            _ => request
                .header(
                    "User-Agent",
                    concat!("mailhook/", env!("CARGO_PKG_VERSION")),
                )
                .bearer_auth(&self.key),
        };
        request
            .send()
            .await
            .map_err(|e| Error::Send(self.unreachable(e)))
    }

    pub async fn send(&self, email: &Email) -> Result<Receipt, Error> {
        let body = self.provider.payload(email)?;
        let mut response = self.post(&body).await?;
        // "Too many requests" means nothing was accepted, so asking once more
        // cannot send the message twice.
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            tokio::time::sleep(wait_before_retry(response.headers())).await;
            response = self.post(&body).await?;
        }
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let reason: String = text.chars().take(300).collect();
            return Err(Error::Send(format!("HTTP {}: {reason}", status.as_u16())));
        }
        let reply: Value = serde_json::from_str(&text).unwrap_or_default();
        let id = reply
            .get("id")
            .or_else(|| reply.get("MessageID"))
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok(Receipt {
            id,
            detail: format!("HTTP {}", status.as_u16()),
            recipients: email.recipient_count(),
        })
    }
}
