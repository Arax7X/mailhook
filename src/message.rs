use crate::Error;
use base64::{engine::general_purpose::STANDARD, Engine};
use lettre::message::{header::ContentType, Mailbox, Mailboxes, MultiPart, SinglePart};
use serde::{Serialize, Serializer};
use std::path::Path;

/// An email address with an optional display name.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Address {
    pub email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Address {
    /// Accepts `user@example.com` or `Display Name <user@example.com>`.
    pub fn parse(input: &str) -> Result<Self, Error> {
        let invalid = || Error::Invalid(format!("invalid address: {input:?}"));
        if input.contains(['\r', '\n']) {
            return Err(invalid());
        }
        let mailbox: Mailbox = input
            .trim()
            .parse()
            .ok()
            .or_else(|| unquoted_name(input.trim()))
            .ok_or_else(invalid)?;
        Ok(Self {
            email: mailbox.email.to_string(),
            name: mailbox.name,
        })
    }

    /// Accepts one address, or several separated by commas, as recipient
    /// lists are often kept in a single setting.
    pub fn parse_list(input: &str) -> Result<Vec<Self>, Error> {
        let trimmed = input.trim().trim_end_matches(',');
        // One address first, so that `Acme, Inc. <a@acme.com>` stays one.
        let one = Self::parse(trimmed);
        if one.is_ok() || trimmed.contains(['\r', '\n']) {
            return one.map(|a| vec![a]);
        }
        let list: Mailboxes = trimmed
            .parse()
            .map_err(|_| Error::Invalid(format!("invalid address: {input:?}")))?;
        Ok(list
            .into_iter()
            .map(|m| Self {
                email: m.email.to_string(),
                name: m.name,
            })
            .collect())
    }

    pub(crate) fn mailbox(&self) -> Result<Mailbox, Error> {
        let email = ascii_domain(&self.email)
            .parse()
            .map_err(|_| Error::Invalid(format!("invalid address: {:?}", self.email)))?;
        Ok(Mailbox::new(self.name.clone(), email))
    }

    /// The `Name <user@example.com>` form that HTTP providers accept.
    pub(crate) fn header(&self) -> Result<String, Error> {
        Ok(self.mailbox()?.to_string())
    }
}

/// `info@müller.de` as `info@xn--mller-kva.de`. Servers without SMTPUTF8 refuse
/// the first spelling, and every server takes the second.
fn ascii_domain(email: &str) -> String {
    let converted = email.rsplit_once('@').and_then(|(user, domain)| {
        // Anything a URL would read as more than a host name is left as it is.
        if domain.is_ascii() || domain.contains(['/', '?', '#', ':', '%', '\\', '[']) {
            return None;
        }
        let url = reqwest::Url::parse(&format!("http://{domain}")).ok()?;
        Some(format!("{user}@{}", url.host_str()?))
    });
    converted.unwrap_or_else(|| email.to_string())
}

/// `Acme, Inc. <billing@acme.com>`: people rarely quote a name with a comma or dot.
fn unquoted_name(input: &str) -> Option<Mailbox> {
    let (name, email) = input.strip_suffix('>')?.split_once('<')?;
    let name = name.trim();
    // An "@" or quote could mean a second address or a half-quoted name, so those stay errors.
    if name.is_empty() || name.contains(['@', '"', '>', '\\']) {
        return None;
    }
    Some(Mailbox::new(Some(name.to_string()), email.parse().ok()?))
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    #[serde(serialize_with = "as_base64")]
    pub content: Vec<u8>,
}

fn as_base64<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&STANDARD.encode(bytes))
}

impl Attachment {
    pub fn new(filename: impl Into<String>, content: Vec<u8>) -> Result<Self, Error> {
        let filename = filename.into();
        if filename.trim().is_empty() || filename.chars().any(char::is_control) {
            return Err(Error::Invalid(format!("invalid filename: {filename:?}")));
        }
        let content_type = guess_type(&filename).to_string();
        Ok(Self {
            filename,
            content_type,
            content,
        })
    }

    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref();
        let content = std::fs::read(path)
            .map_err(|e| Error::Invalid(format!("cannot read {}: {e}", path.display())))?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Error::Invalid(format!("no filename in {}", path.display())))?;
        Self::new(name, content)
    }
}

fn guess_type(filename: &str) -> &'static str {
    let extension = filename
        .rsplit_once('.')
        .map_or("", |(_, ext)| ext)
        .to_ascii_lowercase();
    match extension.as_str() {
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xml" => "application/xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        _ => "application/octet-stream",
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Email {
    pub from: Address,
    pub to: Vec<Address>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cc: Vec<Address>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bcc: Vec<Address>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<Address>,
    pub subject: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

impl Email {
    pub fn new(from: Address, subject: impl Into<String>) -> Self {
        Self {
            from,
            to: Vec::new(),
            cc: Vec::new(),
            bcc: Vec::new(),
            reply_to: None,
            subject: subject.into(),
            text: None,
            html: None,
            attachments: Vec::new(),
        }
    }

    pub fn to(mut self, address: Address) -> Self {
        self.to.push(address);
        self
    }

    pub fn cc(mut self, address: Address) -> Self {
        self.cc.push(address);
        self
    }

    pub fn bcc(mut self, address: Address) -> Self {
        self.bcc.push(address);
        self
    }

    pub fn reply_to(mut self, address: Address) -> Self {
        self.reply_to = Some(address);
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn html(mut self, html: impl Into<String>) -> Self {
        self.html = Some(html.into());
        self
    }

    pub fn attach(mut self, attachment: Attachment) -> Self {
        self.attachments.push(attachment);
        self
    }

    pub fn recipient_count(&self) -> usize {
        self.to.len() + self.cc.len() + self.bcc.len()
    }

    /// Every transport calls this before it touches the network.
    pub fn validate(&self) -> Result<(), Error> {
        if self.to.is_empty() {
            return Err(Error::Invalid("at least one recipient is required".into()));
        }
        if self.subject.trim().is_empty() {
            return Err(Error::Invalid("a subject is required".into()));
        }
        if self.subject.contains(['\r', '\n']) {
            return Err(Error::Invalid("the subject cannot contain newlines".into()));
        }
        if self.text.is_none() && self.html.is_none() {
            return Err(Error::Invalid("a text or HTML body is required".into()));
        }
        Ok(())
    }

    /// Builds the RFC 5322 message that goes over SMTP.
    pub fn to_mime(&self) -> Result<lettre::Message, Error> {
        self.validate()?;
        let mut builder = lettre::Message::builder()
            .from(self.from.mailbox()?)
            .subject(self.subject.clone())
            .message_id(None);
        for address in &self.to {
            builder = builder.to(address.mailbox()?);
        }
        for address in &self.cc {
            builder = builder.cc(address.mailbox()?);
        }
        for address in &self.bcc {
            builder = builder.bcc(address.mailbox()?);
        }
        if let Some(address) = &self.reply_to {
            builder = builder.reply_to(address.mailbox()?);
        }

        let message = if self.attachments.is_empty() {
            match (&self.text, &self.html) {
                (Some(text), Some(html)) => builder.multipart(MultiPart::alternative_plain_html(
                    text.clone(),
                    html.clone(),
                )),
                (None, Some(html)) => builder.singlepart(SinglePart::html(html.clone())),
                (text, None) => {
                    builder.singlepart(SinglePart::plain(text.clone().unwrap_or_default()))
                }
            }
        } else {
            let mut mixed = match (&self.text, &self.html) {
                (Some(text), Some(html)) => MultiPart::mixed().multipart(
                    MultiPart::alternative_plain_html(text.clone(), html.clone()),
                ),
                (None, Some(html)) => MultiPart::mixed().singlepart(SinglePart::html(html.clone())),
                (text, None) => MultiPart::mixed()
                    .singlepart(SinglePart::plain(text.clone().unwrap_or_default())),
            };
            for file in &self.attachments {
                let content_type = ContentType::parse(&file.content_type)
                    .map_err(|_| Error::Invalid(format!("bad type: {}", file.content_type)))?;
                mixed = mixed.singlepart(
                    lettre::message::Attachment::new(file.filename.clone())
                        .body(file.content.clone(), content_type),
                );
            }
            builder.multipart(mixed)
        };
        message.map_err(|e| Error::Invalid(e.to_string()))
    }
}
