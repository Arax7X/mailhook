use clap::Parser;
use mailhook::{Address, Email, Provider};

#[derive(Parser)]
#[command(name = "mailhook")]
#[command(about = "Send and validate typed email API payloads")]
struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long)]
    api_key: Option<String>,
    #[arg(long)]
    from: String,
    #[arg(long)]
    to: Vec<String>,
    #[arg(long)]
    subject: String,
    #[arg(long)]
    text: Option<String>,
    #[arg(long)]
    dry_run: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let from = Address::new(cli.from).map_err(std::io::Error::other)?;
    let mut recipients = Vec::new();
    for recipient in cli.to {
        recipients.push(Address::new(recipient).map_err(std::io::Error::other)?);
    }

    let mut email = Email::new(from, recipients, cli.subject).map_err(std::io::Error::other)?;
    if let Some(text) = cli.text {
        email = email.text(text);
    }

    if cli.dry_run {
        println!("{}", serde_json::to_string_pretty(&email)?);
        return Ok(());
    }

    let endpoint = cli
        .endpoint
        .or_else(|| std::env::var("MAILHOOK_ENDPOINT").ok())
        .ok_or_else(|| std::io::Error::other("Missing --endpoint or MAILHOOK_ENDPOINT"))?;
    let api_key = cli
        .api_key
        .or_else(|| std::env::var("MAILHOOK_API_KEY").ok())
        .ok_or_else(|| std::io::Error::other("Missing --api-key or MAILHOOK_API_KEY"))?;

    let provider = Provider::new(endpoint, api_key).map_err(std::io::Error::other)?;
    let result = provider.send(&email).await.map_err(std::io::Error::other)?;
    println!(
        "Sent to {} recipient(s); provider status {}",
        result.recipient_count, result.provider_status
    );
    Ok(())
}
