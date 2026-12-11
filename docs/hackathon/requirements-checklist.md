# Hackathon requirements checklist

## Official requirements
Source: https://twilio.devpost.com/rules, confirmed by the project owner on
2026-12-10. My automated fetches of Devpost were refused (HTTP 403), so this
table reflects the owner's confirmed reading of the official rules.

| # | Official requirement | Our status | Action / evidence |
|---|---|---|---|
| R1 | **Submission deadline: January 25, 2027, 8:00 PM Eastern** | ⏳ | Plan: freeze features by Jan 18 (spec phase 6), submit by Jan 24 |
| R2 | **Judging period: February 4–16, 2027** | ⏳ | The demo deployment, phone number, AI key, and Twilio balance must stay live **through Feb 16, 2027** (see R10) |
| R3 | Organizations may enter **through an authorized representative** | ⏳ Owner action | Novavirt Inc. must designate the representative who submits |
| R4 | **MIT is an acceptable open-source license** | ✅ | `LICENSE` (MIT, © Novavirt Inc.) at the repository root |
| R5 | Public repository on **GitHub, GitLab, or Bitbucket** | ✅ | https://github.com/Novavirt/systemowl-voice (public) |
| R6 | **Existing projects must be substantially modified during the competition** | ⚠️ Owner to confirm | The repository's first commit was made during the submission period, which opened Dec 1, 2026. Git history documents the work. Any pre-existing Novavirt code must not be relied on (none is included) |
| R7 | Demo video **publicly available on YouTube**, **under three minutes** | ⏳ | Script: `demo-script.md` (2:45, live call within 10–15 s). Recording needs the live deployment. Upload as Public or Unlisted per the rules' wording. Owner to verify |
| R8 | Architecture diagram is **optional** | ✅ (provided) | `architecture.md` |
| R9 | **The telephone number must be included in the submission** | ⛔ Needs authorization | Paid Twilio account and number purchase. ConversationRelay isn't available on trial accounts according to community sources; check in the Twilio Console |
| R10 | Judges get **free, unrestricted testing access through the end of judging** | ⏳ Design ready | Judges call the number with no account needed. Anonymous callers get the full non-account flow. For verified flows, add judges as demo contacts (`systemowl-voice add-demo-contact`); they only see synthetic data. Set platform limits high enough not to block judges, and fund Twilio and Anthropic through Feb 16 |
| R11 | Prizes are **payable to the organization** when it enters as one | ℹ️ | No action |
| R12 | **Five equally weighted judging criteria**: technological implementation, design, potential impact, innovation, presentation | ✅ Mapped below | |

### Judging criteria mapping
| Criterion (equal weight) | What demonstrates it |
|---|---|
| Technological implementation | Real-time ConversationRelay streaming, interruption and cancellation, policy-enforced tools, forced row-level security, signed webhooks and WebSockets, 150+ automated tests |
| Design | Natural turn-taking, AI disclosure plus transcription notice, keypad or spoken verification, polished admin console |
| Potential impact | Real MSP and IT service desk workload (FringeIT design partner), self-hostable, MIT license |
| Innovation | The model never decides permissions, verification codes never reach the model, deterministic escalation with live transfer and callback fallback |
| Presentation | `demo-script.md`: live call in the first seconds, four scenarios, architecture close |

## Remaining items from the project spec
| Requirement | Status |
|---|---|
| Functioning real-time AI voice agent on a live call | ⏳ Not yet run. See `../live-smoke-test-checklist.md` |
| Accessible demo instructions | ✅ `judge-testing.md` |
| Reproducible local install | ✅ README, Compose smoke-tested locally |
| No mocked integration presented as live | ✅ Synthetic RMM and blocked SuperOps are disclosed |

## Before submitting (owner checklist)
- [ ] Authorized representative designated (R3)
- [ ] Twilio account upgraded, number purchased, and ConversationRelay enabled (R9). **Requires spend authorization**
- [ ] Deployed with TLS; live smoke test completed and results recorded
- [ ] Judge access plan: number in the submission, demo contacts for judges, budget and limits sized through Feb 16 (R2, R10)
- [ ] Video recorded, under 3 minutes, on YouTube (R7)
- [ ] Re-read the rules page once more on submission day for last-minute changes
