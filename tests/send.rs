//! Real sockets: each test runs a tiny server on 127.0.0.1 and records what arrives.

use mailhook::{Address, Api, Attachment, Email, Error, Provider, Security, Smtp};
use std::process::Command;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

fn address(value: &str) -> Address {
    Address::parse(value).unwrap()
}

fn sample() -> Email {
    Email::new(address("Build Bot <bot@example.com>"), "Deploy finished")
        .to(address("team@example.com"))
        .cc(address("lead@example.com"))
        .bcc(address("audit@example.com"))
        .reply_to(address("ops@example.com"))
        .text("All checks passed")
        .html("<p>All checks passed</p>")
        .attach(Attachment::new("report.csv", b"a,b\n1,2\n".to_vec()).unwrap())
}

/// Speaks just enough SMTP to accept one message; returns the whole session.
async fn smtp_server(accept: bool) -> (u16, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        let mut seen = String::new();
        let mut in_data = false;
        write.write_all(b"220 test ready\r\n").await.unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            seen.push_str(&line);
            seen.push('\n');
            let reply: &[u8] = if in_data {
                if line != "." {
                    continue;
                }
                in_data = false;
                b"250 queued as TEST1\r\n"
            } else if line.starts_with("EHLO") {
                b"250 test\r\n"
            } else if line.starts_with("RCPT") && !accept {
                b"550 no such mailbox\r\n"
            } else if line == "DATA" {
                in_data = true;
                b"354 go ahead\r\n"
            } else if line == "QUIT" {
                write.write_all(b"221 bye\r\n").await.ok();
                break;
            } else {
                b"250 ok\r\n"
            };
            if write.write_all(reply).await.is_err() {
                break;
            }
            // The client keeps the connection open for reuse, so stop here.
            if reply.starts_with(b"250 queued") || reply.starts_with(b"550") {
                break;
            }
        }
        seen
    });
    (port, handle)
}

/// Answers one HTTP request; returns its headers and body.
async fn http_server(status: &str, reply: &str) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/send", listener.local_addr().unwrap());
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
        reply.len()
    );
    let handle = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).await.unwrap();
            request.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&request);
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .map_or(0, |(_, v)| v.trim().parse::<usize>().unwrap());
                if body.len() >= length || n == 0 {
                    break;
                }
            }
        }
        stream.write_all(response.as_bytes()).await.unwrap();
        String::from_utf8(request).unwrap()
    });
    (url, handle)
}

#[tokio::test]
async fn smtp_delivers_every_recipient_and_hides_bcc() {
    let (port, server) = smtp_server(true).await;
    let smtp = Smtp::new("127.0.0.1", Some(port), Security::None, None).unwrap();
    let receipt = smtp.send(&sample()).await.unwrap();
    assert_eq!(receipt.recipients, 3);
    assert!(receipt.detail.contains("TEST1"));

    let session = server.await.unwrap();
    for rcpt in ["team@", "lead@", "audit@"] {
        assert!(session.contains(&format!("RCPT TO:<{rcpt}example.com>")));
    }
    assert!(session.contains("Subject: Deploy finished"));
    assert!(session.contains("Reply-To: ops@example.com"));
    assert!(session.contains("multipart/mixed"));
    assert!(session.contains("multipart/alternative"));
    assert!(session.contains("report.csv"));
    assert!(!session.contains("Bcc:"));
}

#[tokio::test]
async fn smtp_reports_a_rejected_recipient() {
    let (port, _server) = smtp_server(false).await;
    let smtp = Smtp::new("127.0.0.1", Some(port), Security::None, None).unwrap();
    let error = smtp.send(&sample()).await.unwrap_err();
    assert!(matches!(&error, Error::Send(m) if m.contains("no such mailbox")));
}

#[tokio::test]
async fn a_rate_limited_send_is_tried_once_more() {
    for (second, ok) in [("200 OK", true), ("429 Too Many Requests", false)] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/send", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for status in ["429 Too Many Requests", second] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut chunk = [0u8; 16384];
                let mut request = Vec::new();
                while !String::from_utf8_lossy(&request).ends_with('}') {
                    let n = stream.read(&mut chunk).await.unwrap();
                    request.extend_from_slice(&chunk[..n]);
                }
                let response = format!(
                    "HTTP/1.1 {status}\r\nretry-after: 0\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}"
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let api = Api::new(Provider::Resend, "secret-key", Some(&url)).unwrap();
        assert_eq!(api.send(&sample()).await.is_ok(), ok, "{second}");
        server.await.unwrap();
    }
}

#[tokio::test]
async fn resend_gets_its_own_field_names_and_returns_the_id() {
    let (url, server) = http_server("200 OK", r#"{"id":"abc-123"}"#).await;
    let api = Api::new(Provider::Resend, "secret-key", Some(&url)).unwrap();
    let receipt = api.send(&sample()).await.unwrap();
    assert_eq!(receipt.id.as_deref(), Some("abc-123"));

    let request = server.await.unwrap();
    assert!(request.contains("authorization: Bearer secret-key"));
    assert!(request.contains(r#""reply_to":"ops@example.com""#));
    assert!(
        request.contains(r#""from":"\"Build Bot\" <bot@example.com>""#)
            || request.contains(r#""from":"Build Bot <bot@example.com>""#)
    );
    assert!(request.contains(r#""filename":"report.csv""#));
}

#[tokio::test]
async fn postmark_gets_its_own_header_and_field_names() {
    let (url, server) = http_server("200 OK", r#"{"MessageID":"pm-1","ErrorCode":0}"#).await;
    let api = Api::new(Provider::Postmark, "server-token", Some(&url)).unwrap();
    assert_eq!(
        api.send(&sample()).await.unwrap().id.as_deref(),
        Some("pm-1")
    );

    let request = server.await.unwrap();
    assert!(request.contains("x-postmark-server-token: server-token"));
    assert!(request.contains(r#""TextBody":"All checks passed""#));
    assert!(request.contains(r#""ContentType":"text/csv""#));
}

#[tokio::test]
async fn a_provider_error_keeps_its_reason_and_not_the_key() {
    let (url, _server) =
        http_server("422 Unprocessable", r#"{"message":"domain not verified"}"#).await;
    let api = Api::new(Provider::Resend, "secret-key", Some(&url)).unwrap();
    let error = api.send(&sample()).await.unwrap_err().to_string();
    assert!(error.contains("422") && error.contains("domain not verified"));
    assert!(!error.contains("secret-key"));
}

#[test]
fn unsafe_transport_settings_are_refused() {
    assert!(Smtp::new("smtp.example.com", None, Security::None, None).is_err());
    assert!(Api::new(Provider::Webhook, "k", Some("http://example.com/x")).is_err());
    assert!(Api::new(Provider::Webhook, "k", None).is_err());
    assert!(Api::new(Provider::Resend, "k", None).is_ok());
}

#[test]
fn header_injection_and_incomplete_messages_are_refused() {
    assert!(Address::parse("a@example.com\r\nBcc: x@example.com").is_err());
    assert!(Address::parse("not-an-address").is_err());
    let base = || Email::new(address("a@example.com"), "Hi").to(address("b@example.com"));
    assert!(base().validate().is_err(), "no body");
    assert!(base().text("x").validate().is_ok());
    let mut injected = base().text("x");
    injected.subject = "Hi\nBcc: x@example.com".into();
    assert!(injected.validate().is_err());
    assert!(Attachment::new("a\r\n.txt", vec![]).is_err());
}

#[test]
fn cli_dry_run_needs_no_server_and_missing_settings_fail_cleanly() {
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mailhook"))
            .args(["--from", "a@example.com", "--to", "b@example.com"])
            .args(["--subject", "Hi", "--text", "Hello"])
            .args(extra)
            .env_remove("MAILHOOK_SMTP_HOST")
            .env_remove("MAILHOOK_API_KEY")
            .output()
            .unwrap()
    };
    let dry = run(&["--dry-run"]);
    assert!(dry.status.success());
    assert!(String::from_utf8_lossy(&dry.stdout).contains("Subject: Hi"));

    let smtp = run(&[]);
    assert!(!smtp.status.success());
    assert!(String::from_utf8_lossy(&smtp.stderr).contains("MAILHOOK_SMTP_HOST"));

    let api = run(&["--via", "resend"]);
    assert!(String::from_utf8_lossy(&api.stderr).contains("MAILHOOK_API_KEY"));
}

#[test]
fn a_file_without_an_extension_is_unknown() {
    let file = Attachment::new("log", Vec::new()).unwrap();
    assert_eq!(file.content_type, "application/octet-stream");
}

#[test]
fn office_and_xml_files_have_a_type() {
    for name in ["a.docx", "b.XLSX", "c.xml"] {
        let file = Attachment::new(name, Vec::new()).unwrap();
        assert_ne!(file.content_type, "application/octet-stream", "{name}");
    }
}

#[test]
fn the_body_can_be_piped_in() {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_mailhook"))
        .args(["--from", "a@example.com", "--to", "b@example.com"])
        .args(["--subject", "Log", "--text-file", "-", "--dry-run"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let input = b"piped body";
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("piped body"));
}

#[test]
fn placeholders_are_filled_or_refused() {
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mailhook"))
            .args([
                "--from",
                "a@example.com",
                "--to",
                "b@example.com",
                "--dry-run",
            ])
            .args(["--subject", "Hi {{name}}", "--text", "Total {{total}}"])
            .args(extra)
            .output()
            .unwrap()
    };
    let filled = run(&["--var", "name=Sam", "--var", "total=5"]);
    let text = String::from_utf8_lossy(&filled.stdout);
    assert!(
        text.contains("Hi Sam") && text.contains("Total 5"),
        "{text}"
    );
    assert!(!run(&["--var", "name=Sam"]).status.success());
}

#[test]
fn a_display_name_with_a_comma_needs_no_quotes() {
    let parsed = address("Acme, Inc. <billing@acme.com>");
    assert_eq!(parsed.name.as_deref(), Some("Acme, Inc."));
    assert_eq!(parsed.email, "billing@acme.com");
    // Two addresses in one value must not turn into one recipient with an odd name.
    assert!(Address::parse("a@x.com, Bea <b@x.com>").is_err());
    assert!(Address::parse("a@x.com, b@x.com").is_err());
}

#[test]
fn an_empty_setting_counts_as_not_set() {
    let output = Command::new(env!("CARGO_BIN_EXE_mailhook"))
        .args(["--from", "a@example.com", "--to", "b@example.com"])
        .args(["--subject", "s", "--text", "hi", "--dry-run"])
        .env("MAILHOOK_SMTP_PORT", "")
        .env("MAILHOOK_SMTP_TLS", "")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn standard_input_cannot_feed_both_bodies() {
    let output = Command::new(env!("CARGO_BIN_EXE_mailhook"))
        .args(["--from", "a@example.com", "--to", "b@example.com"])
        .args(["--subject", "s", "--dry-run"])
        .args(["--text-file", "-", "--html-file", "-"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not both"));
}

#[test]
fn a_comma_separated_list_is_several_recipients() {
    let out = Command::new(env!("CARGO_BIN_EXE_mailhook"))
        .args(["--via", "resend", "--from", "bot@example.com", "--dry-run"])
        .args(["--to", "a@example.com, Bo <b@example.com>,"])
        .args(["--cc", "Acme, Inc. <billing@example.com>"])
        .args(["--subject", "Hi", "--text", "Hello"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["to"].as_array().unwrap().len(), 2);
    assert_eq!(body["cc"].as_array().unwrap().len(), 1);
    assert!(Address::parse_list("a@example.com, nonsense").is_err());
}

#[tokio::test]
async fn an_unreachable_endpoint_gives_the_reason_and_keeps_its_secret() {
    // A port that was free a moment ago, with nothing listening on it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}/hooks/s3cr3t?token=t0ps3cret");
    let api = Api::new(Provider::Webhook, "key", Some(&url)).unwrap();
    let error = api.send(&sample()).await.unwrap_err().to_string();
    assert!(
        error.contains(&format!("could not reach http://127.0.0.1:{port}: ")),
        "{error}"
    );
    assert!(error.to_lowercase().contains("refused"), "{error}");
    assert!(
        !error.contains("s3cr3t") && !error.contains("t0ps3cret"),
        "{error}"
    );
}

#[tokio::test]
async fn a_line_break_after_the_api_key_is_not_sent() {
    let (url, server) = http_server("200 OK", r#"{"id":"1"}"#).await;
    let output = tokio::task::spawn_blocking(move || {
        Command::new(env!("CARGO_BIN_EXE_mailhook"))
            .env("MAILHOOK_API_KEY", "re_key\r\n")
            .args(["--via", "webhook", "--endpoint", &url])
            .args(["--from", "a@example.com", "--to", "b@example.com"])
            .args(["--subject", "s", "--text", "x"])
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(server.await.unwrap().contains("Bearer re_key\r\n"));
}

#[tokio::test]
async fn an_international_domain_is_sent_in_ascii() {
    // The test server offers no SMTPUTF8, like many real ones.
    let (port, server) = smtp_server(true).await;
    let email = Email::new(address("bot@example.com"), "s")
        .to(address("Jörg <info@müller.de>"))
        .text("x");
    let smtp = Smtp::new("127.0.0.1", Some(port), Security::None, None).unwrap();
    smtp.send(&email).await.unwrap();
    let seen = server.await.unwrap();
    assert!(seen.contains("RCPT TO:<info@xn--mller-kva.de>"), "{seen}");
}
