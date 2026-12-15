# Mailhook

![Rust CI](https://github.com/Arax7X/mailhook/actions/workflows/rust.yml/badge.svg)

Mailhook is an original Rust email API client for constructing and sending typed email payloads.

## Features

- Validates sender and recipient addresses
- Supports text and HTML email bodies
- Provides a provider-compatible bearer-token HTTP adapter
- Includes a dry-run mode that prints the final JSON payload
- Keeps provider credentials in environment variables or runtime arguments

## Usage

```bash
cargo run -- \
  --from sender@example.com \
  --to team@example.com \
  --subject "Deployment complete" \
  --text "All checks passed" \
  --dry-run
```

Send through an HTTP-compatible provider endpoint:

```bash
MAILHOOK_ENDPOINT="https://provider.example.com/v1/messages" \
MAILHOOK_API_KEY="your-api-key" \
cargo run -- \
  --from sender@example.com \
  --to team@example.com \
  --subject "Deployment complete"
```

## Development

```bash
cargo test
cargo fmt --check
cargo clippy -- -D warnings
```
