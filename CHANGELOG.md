# Changelog

## Unreleased

- A line break at the end of `MAILHOOK_SMTP_PASSWORD`, as secrets read from files have, is dropped.
- Addresses at domains with accented or non-Latin letters, such as `info@müller.de`, are sent in their ASCII form, so servers without SMTPUTF8 accept them
- Cutting the output short, as with `| head`, no longer ends in a panic.
- A line break or space around `MAILHOOK_API_KEY` is ignored; a trailing line break used to stop the send with "builder error"
- A send that cannot get through says why, and names only the server, so a secret in a webhook address stays out of logs
- An email API that answers "too many requests" (HTTP 429) is asked once more after the wait it names\n- `--to`, `--cc` and `--bcc` accept several addresses separated by commas\n- A byte order mark at the start of a body file is no longer sent as part of the message
- Port 465 uses TLS from the start without `--smtp-tls tls`; it used to hang and fail
- `--var` values with an apostrophe are escaped in HTML bodies, so they stay inside quoted attributes
- Reading both bodies from standard input is refused; it used to send an empty HTML part
- An empty `MAILHOOK_…` variable is treated as not set instead of stopping the send
- A name such as `Acme, Inc. <billing@acme.com>` no longer needs quotes

## 0.2.1

- Every option in `--help` now has a description

## 0.2.0

- SMTP sending with STARTTLS, implicit TLS and authentication
- Resend and Postmark support using each provider's own request format
- cc, bcc, reply-to, HTML bodies and attachments
- Tests that run real local SMTP and HTTP servers

### Breaking

- The generic `Provider` client is replaced by `Smtp` and `Api`
- `--api-key` is removed; set `MAILHOOK_API_KEY`
- Sending now needs a text or HTML body
