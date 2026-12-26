use mailhook::{Address, Email, Security, Smtp};

#[tokio::main]
async fn main() -> Result<(), mailhook::Error> {
    let (user, password) = (String::new(), String::new());

    let email = Email::new(
        Address::parse("Build Bot <bot@example.com>")?,
        "Deploy finished",
    )
    .to(Address::parse("team@example.com")?)
    .text("All 47 checks passed.");

    let smtp = Smtp::new(
        "smtp.example.com",
        None,
        Security::StartTls,
        Some((user, password)),
    )?;
    let receipt = smtp.send(&email).await?;
    println!("{}", receipt.detail);
    Ok(())
}
