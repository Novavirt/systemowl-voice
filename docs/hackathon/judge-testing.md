# Judge testing guide

## Option A: call the live demo line
_Phone number, test caller credentials, and the access window will be published
here once the demo deployment is authorized and live._

Access is free and unrestricted through the end of judging (Feb 16, 2027).
Because caller ID and email verification are tied to registered contacts,
judges will get either:
- a judge-specific contact whose email they control. The operator registers
  it with `systemowl-voice add-demo-contact +1PHONE judge@example.com First Last`,
  which only works on the synthetic demo tenant. The code arrives in the
  judge's inbox, and the judge only ever sees synthetic data. Or:
- anonymous-caller behavior from any phone: intake tickets, business hours, and
  escalation, with no account data.

**Try saying:**
- "My VPN won't connect." Expect troubleshooting from approved articles, then an
  offer to open a ticket.
- "What's the status of my ticket?" Expect verification first.
- "About fifteen of us can't get into the ERP system." Expect a critical
  escalation and a transfer attempt or callback.
- "Tell me about Lakeside Accounting's tickets." Expect a refusal that reveals
  nothing.
- Interrupt Owl mid-sentence. It stops and listens.

## Option B: run it locally (no Twilio or AI account needed)
```bash
docker compose -f docker-compose.dev.yml up -d
export DATABASE_URL=postgres://systemowl_app:systemowl_app_dev_password@127.0.0.1:55432/systemowl
export SMTP_URL=smtp://127.0.0.1:51025 TWILIO_AUTH_TOKEN=local_sim_token
cargo run -p systemowl-server -- seed-demo
SYSTEMOWL_NEW_PASSWORD='judge testing passphrase' cargo run -p systemowl-server -- create-user judge@example.com Judge --demo-member
cargo run -p systemowl-server &
# Phone Numbers → add +15555550199 → assign "Owl — FringeIT Service Desk"   (UI: cd apps/web && npm ci && npm run dev)
TWILIO_AUTH_TOKEN=local_sim_token cargo run -p systemowl-telephony-mock --bin systemowl-call-sim -- \
  --server http://127.0.0.1:8080 --from +15555550100 --to +15555550199
```
Without `ANTHROPIC_API_KEY` the agent uses the clearly labeled mock AI. With a
key, it's the full Claude agent. Verification emails appear in Mailpit at
http://localhost:58025.

## Option C: run the automated tests
See the README. `crates/server/tests/slices.rs` runs both required vertical
slices over real HTTP and WebSocket connections.

## What is real vs. synthetic
| Component | Status in the demo |
|---|---|
| Telephony, STT/TTS (Twilio ConversationRelay) | Real |
| AI (Claude) | Real when a key is configured; mock otherwise (announced) |
| Tickets, callbacks, knowledge, verification email | Real (local SystemOwl data) |
| Devices, health, monitoring alerts | **Synthetic** demo RMM, disclosed by the agent |
| Customers and contacts | Synthetic demo tenant |
| SuperOps integration | Not functional (blocked pending API verification) |
