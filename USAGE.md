# Mailhook

Send email from Rust or the shell over **SMTP**, **Resend**, **Postmark** or your own webhook.

One message type, four ways to send it. Text and HTML bodies, cc, bcc, reply-to and attachments.

## Install

```bash
cargo install --git https://github.com/Arax7X/mailhook
```

## Send over SMTP

Works with any mail server or provider that gives you SMTP credentials.

```bash
export MAILHOOK_SMTP_HOST=smtp.example.com
export MAILHOOK_SMTP_USER=you@example.com
export MAILHOOK_SMTP_PASSWORD=...   # an app password, if your provider offers one

mailhook --from "Build Bot <you@example.com>" --to team@example.com \
  --subject "Deploy finished" --text "All 47 checks passed." \
  --attach report.csv
```

STARTTLS on port 587 is the default. With `--smtp-port 465`, TLS is used from the start.

## Send through an API

```bash
export MAILHOOK_API_KEY=...
mailhook --via resend   --from you@example.com --to team@example.com --subject Hi --text Hello
mailhook --via postmark --from you@example.com --to team@example.com --subject Hi --text Hello
```

`--via webhook --endpoint https://…` posts the message as JSON with a bearer token.

## Check before you send

`--dry-run` prints exactly what would go out and needs no server or key:

```console
$ mailhook --via resend --from bot@example.com --to team@example.com \
    --subject "Deploy finished" --text "All 47 checks passed." --dry-run
{
  "from": "bot@example.com",
  "subject": "Deploy finished",
  "text": "All 47 checks passed.",
  "to": [
    "team@example.com"
  ]
}
```

## As a library

```rust
use mailhook::{Address, Email, Security, Smtp};

let email = Email::new(Address::parse("Build Bot <bot@example.com>")?, "Deploy finished")
    .to(Address::parse("team@example.com")?)
    .text("All 47 checks passed.");

let smtp = Smtp::new("smtp.example.com", None, Security::StartTls,
                     Some((user, password)))?;
let receipt = smtp.send(&email).await?;
```

A receipt means the server **accepted** the message. It does not promise it reached the inbox.

## Safety

- Passwords and API keys come only from environment variables, never from command-line flags.
- Unencrypted SMTP and plain `http` endpoints are refused for anything but this machine.
- Newlines in addresses, subjects and filenames are rejected, so headers cannot be injected.
- API redirects are not followed, so a key is never carried to another host.

## Tests

```bash
cargo test
```

The tests start small SMTP and HTTP servers on `127.0.0.1` and check what actually arrives.
The Resend and Postmark formats follow their documentation; the tests do not call the live services.

## License

MIT

## Piping a body

Use `--text-file -` to send what another command prints.

## Placeholders

```sh
mailhook --from a@example.com --to b@example.com --subject 'Invoice {{number}}' --text-file body.txt --var number=1001 --dry-run
```

With `--var`, a placeholder without a value stops the send. Values are escaped in HTML bodies.

## Several recipients

`--to`, `--cc` and `--bcc` can be repeated, and each also takes a comma-separated list, so one CI variable can hold a whole team: `--to "$RECIPIENTS"`.

## Rate limits

When an email API or webhook answers HTTP 429, Mailhook waits as long as `Retry-After` says (one second if it says nothing, at most 30) and tries one more time. Other failures are not retried, so a message is never sent twice.
