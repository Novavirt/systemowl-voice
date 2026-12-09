# Hackathon requirements checklist

## Verification status of the official rules (2026-12-09)
Automated access to `twilio.devpost.com`, `/rules`, and `/resources` returned
**HTTP 403**, so the official pages could not be read in full. The items below
come from a search-engine extract of the official rules page plus
community sources. Each row is labeled with its confidence:

- **Official (extract)**: text attributed to https://twilio.devpost.com/rules
  in search results. The full page was not read.
- **Secondary**: Devpost's announcement on X, or community checklists. Not
  authoritative.
- **Unverified**: no source found.

**Action required before submission:** a human must open
https://twilio.devpost.com/rules in a browser, read it in full, and correct
this table. Pay particular attention to eligibility (Novavirt Inc. entering as
an organization), pre-existing work rules, and the judge-access requirements.

| Item | What we found | Confidence |
|---|---|---|
| Submission period | Dec 1, 2026 9:00 am PT → **Jan 25, 2027 5:00 pm PT** (= 8:00 pm ET, matching the project spec) | Official (extract) |
| Eligibility | Individuals, teams, and organizations may enter. Teams name one representative to submit | Official (extract) |
| Tracks | Two: an agent that gets things done (Track 1, our track) and a character that reacts to callers | Secondary (Devpost announcement) |
| Required Twilio products | Build with ConversationRelay or Agent Connect | Secondary |
| Judging | Includes how well the project uses ConversationRelay, Agent Connect, Media Streams, or Elastic SIP, and how it handles real-time speech, **interruptions, and latency** | Official (extract) |
| Prizes | $30,000 total; $7,500 top prize per track | Secondary |
| Public repo, MIT license | Listed in a community checklist | Secondary (the spec requires both anyway) |
| Demo video under 3 minutes | Listed in a community checklist | Secondary (the spec requires it anyway) |
| Live Twilio number in the submission so judges can call | Listed in a community checklist | Secondary |
| Twilio account type | Trial accounts reportedly can't use ConversationRelay, so an upgraded (paid) account is needed. A $25 promo code reportedly goes to registered entrants, with requests closing before Jan 22, 2027 | Secondary. **Paid account requires authorization** |
| Newly created work / pre-existing code | Not found | Unverified |
| Judge testing duration (must the number stay live through judging?) | Not found | Unverified |

Sources: [Devpost rules (search extract)](https://twilio.devpost.com/rules) ·
[Devpost announcement on X](https://x.com/devpost/status/2127811211748122654) ·
[aicontest.info summary](https://aicontest.info/contest/twilio-voice-ai-hackathon/) ·
[community checklist (GitHub)](https://github.com/stephanbaumgartner-TUM/twilio-voice-ai-hackathon)

## Project status against the requirements
| Requirement | Status | Notes |
|---|---|---|
| Track 1: Voice AI Agent on ConversationRelay | ✅ Built | ConversationRelay WebSocket protocol, TwiML, signatures |
| Interruption handling and latency (judging) | ✅ Built, ⏳ live-unverified | Interruption cancels generation and records delivered text (tested with mocks). Latency must be measured on a live call (smoke test step 1.4) |
| Working Twilio phone number | ⛔ Blocked | Needs a paid Twilio account and number purchase. **Requires authorization** |
| Functioning real-time AI voice agent (live) | ⏳ Not yet run | Works end to end with the call simulator and mock AI. Live Twilio + Claude call pending (`docs/live-smoke-test-checklist.md`) |
| Public source repository | ⛔ Blocked | Publishing requires owner authorization |
| MIT license at repository root | ✅ | `LICENSE` |
| Project description | ✅ | `README.md`, `submission.md` |
| Demo instructions | ✅ | `judge-testing.md` |
| Judge testing environment and number in the Devpost submission | ⛔ Blocked | Needs deployment plus a number. Judge contacts must be added so verification works for them |
| Architecture diagram | ✅ | `architecture.md` |
| Demo video under 3 min, live call within 10–15 s | ⏳ | Script complies (`demo-script.md`, 2:45). Recording requires the live deployment |
| Reproducible local install | ✅ | README quick start. Compose smoke-tested locally |
| No mocked integration claimed as functional | ✅ | Synthetic RMM and blocked SuperOps are disclosed |
| Team registration and promo code request (before Jan 22, 2027) | ⏳ | Owner action |
