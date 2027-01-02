/// `println!`, except that a reader that stops early, as `head` does, ends the
/// program quietly instead of with a panic.
macro_rules! println {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if let Err(error) = writeln!(std::io::stdout(), $($arg)*) {
            if error.kind() == std::io::ErrorKind::BrokenPipe {
                std::process::exit(141);
            }
            panic!("failed printing to stdout: {error}");
        }
    }};
}

use clap::{Parser, ValueEnum};
use mailhook::{Address, Api, Attachment, Email, Error, Provider, Security, Smtp};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Clone, Copy, ValueEnum)]
enum Via {
    Smtp,
    Resend,
    Postmark,
    Webhook,
}

#[derive(Clone, Copy, ValueEnum)]
#[allow(clippy::enum_variant_names)]
enum Tls {
    Starttls,
    Tls,
    None,
}

/// Send an email over SMTP or an email provider's API.
///
/// Passwords and API keys are read only from the environment
/// (MAILHOOK_SMTP_PASSWORD, MAILHOOK_API_KEY) so they stay out of shell history.
#[derive(Parser)]
#[command(name = "mailhook", version)]
struct Cli {
    /// How to send
    #[arg(long, value_enum, default_value = "smtp")]
    via: Via,
    /// Sender, such as "Name <you@example.com>"
    #[arg(long)]
    from: String,
    /// Recipient; repeat, or separate several with commas
    #[arg(long, required = true)]
    to: Vec<String>,
    /// Copy; repeatable
    #[arg(long)]
    cc: Vec<String>,
    /// Hidden copy; repeatable
    #[arg(long)]
    bcc: Vec<String>,
    /// Where replies should go
    #[arg(long)]
    reply_to: Option<String>,
    /// Subject line
    #[arg(long)]
    subject: String,
    /// Plain-text body
    #[arg(long)]
    text: Option<String>,
    /// Read the plain-text body from a file, or "-" for standard input
    #[arg(long, conflicts_with = "text")]
    text_file: Option<PathBuf>,
    /// Read an HTML body from a file
    #[arg(long)]
    html_file: Option<PathBuf>,
    /// File to attach; repeatable
    #[arg(long)]
    attach: Vec<PathBuf>,
    /// SMTP server name
    #[arg(long, env = "MAILHOOK_SMTP_HOST")]
    smtp_host: Option<String>,
    /// SMTP port, if not the usual one
    #[arg(long, env = "MAILHOOK_SMTP_PORT")]
    smtp_port: Option<u16>,
    /// Connection security: tls on port 465, otherwise starttls. "none" only
    /// works with this computer
    #[arg(long, env = "MAILHOOK_SMTP_TLS", value_enum)]
    smtp_tls: Option<Tls>,
    /// SMTP user name
    #[arg(long, env = "MAILHOOK_SMTP_USER")]
    smtp_user: Option<String>,
    /// Override the provider URL (required with --via webhook).
    #[arg(long, env = "MAILHOOK_ENDPOINT")]
    endpoint: Option<String>,
    /// Print what would be sent and stop. Needs no server or key.
    #[arg(long)]
    dry_run: bool,
    /// Replace {{key}} in the subject and bodies; repeat for more than one
    #[arg(long, value_name = "KEY=VALUE")]
    var: Vec<String>,
}

/// Port 465 expects TLS from the first byte; asking it for STARTTLS only times out.
fn usual_tls(port: Option<u16>) -> Tls {
    match port {
        Some(465) => Tls::Tls,
        _ => Tls::Starttls,
    }
}

/// Replaces every {{key}}, and refuses to send a message with one left over.
fn fill(text: &str, vars: &[String], html: bool) -> Result<String, Error> {
    if vars.is_empty() {
        return Ok(text.to_string());
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        let Some((key, tail)) = after.split_once("}}") else {
            break;
        };
        let value = vars
            .iter()
            .filter_map(|pair| pair.split_once('='))
            .find(|(name, _)| *name == key.trim())
            .map(|(_, value)| value)
            .ok_or_else(|| Error::Invalid(format!("no --var given for {{{{{}}}}}", key.trim())))?;
        out.push_str(before);
        if html {
            out.push_str(
                &value
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;")
                    .replace('\'', "&#39;"),
            );
        } else {
            out.push_str(value);
        }
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}

fn read(path: &PathBuf) -> Result<String, Error> {
    let text = if path.as_os_str() == "-" {
        std::io::read_to_string(std::io::stdin())
    } else {
        std::fs::read_to_string(path)
    };
    // Windows editors may start a file with a byte order mark. It is not part of the message.
    text.map(|t| t.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(t))
        .map_err(|e| Error::Invalid(format!("cannot read {}: {e}", path.display())))
}

fn secret(name: &str) -> Result<String, Error> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::Invalid(format!("set the {name} environment variable")))
}

/// A password read from a file or a CI secret often ends in a line break. Spaces are
/// kept, because they can be part of a password.
fn without_line_end(mut password: String) -> String {
    password.truncate(password.trim_end_matches(['\r', '\n']).len());
    password
}

fn build(cli: &Cli) -> Result<Email, Error> {
    if let Some(bad) = cli.var.iter().find(|pair| !pair.contains('=')) {
        return Err(Error::Invalid(format!("--var needs KEY=VALUE, got {bad}")));
    }
    let stdin = |path: &Option<PathBuf>| path.as_ref().is_some_and(|p| p.as_os_str() == "-");
    if stdin(&cli.text_file) && stdin(&cli.html_file) {
        return Err(Error::Invalid(
            "standard input can feed --text-file or --html-file, not both".into(),
        ));
    }
    let subject = fill(&cli.subject, &cli.var, false)?;
    let mut email = Email::new(Address::parse(&cli.from)?, subject);
    for list in &cli.to {
        for address in Address::parse_list(list)? {
            email = email.to(address);
        }
    }
    for list in &cli.cc {
        for address in Address::parse_list(list)? {
            email = email.cc(address);
        }
    }
    for list in &cli.bcc {
        for address in Address::parse_list(list)? {
            email = email.bcc(address);
        }
    }
    if let Some(reply_to) = &cli.reply_to {
        email = email.reply_to(Address::parse(reply_to)?);
    }
    if let Some(text) = &cli.text {
        email = email.text(fill(text, &cli.var, false)?);
    }
    if let Some(path) = &cli.text_file {
        email = email.text(fill(&read(path)?, &cli.var, false)?);
    }
    if let Some(path) = &cli.html_file {
        email = email.html(fill(&read(path)?, &cli.var, true)?);
    }
    for path in &cli.attach {
        email = email.attach(Attachment::from_path(path)?);
    }
    email.validate()?;
    Ok(email)
}

async fn run(cli: Cli) -> Result<(), Error> {
    let email = build(&cli)?;
    let provider = match cli.via {
        Via::Smtp => None,
        Via::Resend => Some(Provider::Resend),
        Via::Postmark => Some(Provider::Postmark),
        Via::Webhook => Some(Provider::Webhook),
    };

    if cli.dry_run {
        match provider {
            Some(provider) => println!("{:#}", provider.payload(&email)?),
            None => println!("{}", String::from_utf8_lossy(&email.to_mime()?.formatted())),
        }
        return Ok(());
    }

    let receipt = match provider {
        Some(provider) => {
            // A key read from a file or a CI secret often ends in a line break.
            let key = secret("MAILHOOK_API_KEY")?.trim().to_string();
            Api::new(provider, key, cli.endpoint.as_deref())?
                .send(&email)
                .await?
        }
        None => {
            let host = cli
                .smtp_host
                .as_deref()
                .ok_or_else(|| Error::Invalid("set --smtp-host or MAILHOOK_SMTP_HOST".into()))?;
            let security = match cli.smtp_tls.unwrap_or_else(|| usual_tls(cli.smtp_port)) {
                Tls::Starttls => Security::StartTls,
                Tls::Tls => Security::Tls,
                Tls::None => Security::None,
            };
            let credentials = match &cli.smtp_user {
                Some(user) => {
                    let password = without_line_end(secret("MAILHOOK_SMTP_PASSWORD")?);
                    Some((user.clone(), password))
                }
                None => None,
            };
            Smtp::new(host, cli.smtp_port, security, credentials)?
                .send(&email)
                .await?
        }
    };
    let id = receipt
        .id
        .map(|id| format!(", id {id}"))
        .unwrap_or_default();
    println!(
        "Accepted for {} recipient(s): {}{id}",
        receipt.recipients, receipt.detail
    );
    Ok(())
}

/// CI systems set a variable to "" when its value is missing. Treat that as not set.
fn drop_empty_settings() {
    for (name, value) in std::env::vars_os() {
        if value.is_empty() && name.to_string_lossy().starts_with("MAILHOOK_") {
            std::env::remove_var(name);
        }
    }
}

fn main() -> ExitCode {
    // Changing the environment is only safe before the runtime starts its threads.
    drop_empty_settings();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("cannot start the async runtime")
        .block_on(start())
}

async fn start() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mailhook: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_cannot_leave_a_single_quoted_attribute() {
        let vars = ["n=O'Brien".to_string()];
        let filled = fill("<p title='{{n}}'>", &vars, true).unwrap();
        assert_eq!(filled, "<p title='O&#39;Brien'>");
    }

    #[test]
    fn a_byte_order_mark_is_not_sent() {
        let path = std::env::temp_dir().join(format!("mailhook-bom-{}.txt", std::process::id()));
        std::fs::write(&path, "\u{feff}Hello").unwrap();
        let body = read(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(body.unwrap(), "Hello");
    }

    #[test]
    fn a_password_loses_its_line_break_but_not_its_spaces() {
        assert_eq!(without_line_end("p w \r\n".into()), "p w ");
        assert_eq!(without_line_end("secret".into()), "secret");
    }

    #[test]
    fn port_465_starts_with_tls() {
        assert!(matches!(usual_tls(Some(465)), Tls::Tls));
        assert!(matches!(usual_tls(Some(587)), Tls::Starttls));
        assert!(matches!(usual_tls(None), Tls::Starttls));
    }
}
