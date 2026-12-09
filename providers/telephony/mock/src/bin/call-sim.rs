//! Interactive call simulator: places a simulated Twilio call against a running
//! SystemOwl Voice server and lets you type as the caller.
//!
//! ```text
//! TWILIO_AUTH_TOKEN=... cargo run -p systemowl-telephony-mock --bin systemowl-call-sim -- \
//!     --server http://127.0.0.1:8080 --public https://voice.example.com --from +15555550100 --to +15555550199
//! ```
//! `--public` must equal the server's PUBLIC_BASE_URL (it is what Twilio signs).
//! Type `/dtmf 123456` to send keypad digits, `/quit` to hang up.

use anyhow::{Context, Result, bail};
use std::io::{BufRead, Write};
use std::time::Duration;
use systemowl_telephony_mock::RelayClient;
use systemowl_telephony_twilio::signature::sign;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let server = arg(&args, "--server").unwrap_or_else(|| "http://127.0.0.1:8080".into());
    let public = arg(&args, "--public").unwrap_or_else(|| server.clone());
    let from = arg(&args, "--from").context("--from +1... (caller number) is required")?;
    let to = arg(&args, "--to").context("--to +1... (your configured SystemOwl number) is required")?;
    let token = std::env::var("TWILIO_AUTH_TOKEN").context("set TWILIO_AUTH_TOKEN to the token the server validates with")?;
    let call_sid = format!("CAsim{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis());

    let params: Vec<(String, String)> = [
        ("AccountSid", "ACsimulator"),
        ("CallSid", call_sid.as_str()),
        ("From", from.as_str()),
        ("To", to.as_str()),
        ("CallStatus", "ringing"),
        ("Direction", "inbound"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    let sig = sign(&token, &format!("{}/twilio/voice", public.trim_end_matches('/')), &params);
    let twiml = reqwest::Client::new()
        .post(format!("{}/twilio/voice", server.trim_end_matches('/')))
        .header("x-twilio-signature", sig)
        .form(&params)
        .send()
        .await?
        .text()
        .await?;
    let Some(call) = twiml.split("relay?call=").nth(1).and_then(|r| r.get(..36)) else {
        bail!("server did not connect the call:\n{twiml}");
    };
    if let Some(g) = twiml.split("welcomeGreeting=\"").nth(1).and_then(|r| r.split('"').next()) {
        println!("AGENT: {}", g.replace("&apos;", "'").replace("&quot;", "\"").replace("&amp;", "&"));
    }
    let ws_public = public.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    let ws_server = server.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    let mut relay = RelayClient::connect(
        &format!("{}/twilio/relay?call={call}", ws_server.trim_end_matches('/')),
        &format!("{}/twilio/relay?call={call}", ws_public.trim_end_matches('/')),
        &token,
    )
    .await?;
    relay.setup(&call_sid, &from, &to).await?;

    let stdin = std::io::stdin();
    loop {
        print!("YOU: ");
        std::io::stdout().flush()?;
        let mut line = String::new();
        if stdin.lock().read_line(&mut line)? == 0 {
            break;
        }
        let line = line.trim();
        if line == "/quit" {
            break;
        }
        let reply = if let Some(d) = line.strip_prefix("/dtmf ") {
            for c in d.chars() {
                relay.dtmf(&c.to_string()).await?;
            }
            relay.read_reply(Duration::from_secs(60)).await?
        } else {
            relay.say(line).await?
        };
        println!("AGENT: {}", reply.text.trim());
        if let Some(h) = reply.end {
            println!("[session ended: {}]", h.unwrap_or_default());
            break;
        }
    }
    relay.hangup().await?;
    Ok(())
}
