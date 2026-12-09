# Live integration smoke test: Twilio + Anthropic

**Status: not yet executed.** No live Twilio call or Anthropic request has been
made from this codebase. Everything below must be run by an operator with
authorized accounts. Record the date, operator, build (git SHA), and the
result of each step in the table at the end. Never mark a step passed without
observing it.

> Cost and authorization: these steps use a paid Twilio number and account
> (ConversationRelay isn't available on trial accounts, per third-party
> hackathon guidance: verify in the Twilio Console), Twilio voice minutes, and
> Anthropic API tokens. Get approval for the spend before starting.

## 0. Preconditions
- [ ] Deployed with `SYSTEMOWL_ENV=production` behind valid TLS. `PUBLIC_BASE_URL`
      equals the exact public `https://` URL. `GET /readyz` returns 200.
- [ ] `ANTHROPIC_API_KEY` set (platform key) **or** an org BYOK key on the
      default endpoint. `OUTBOUND_ENDPOINT_ALLOWLIST` is empty.
- [ ] `TWILIO_AUTH_TOKEN` matches the Twilio account that owns the number.
- [ ] `SMTP_URL` and `EMAIL_FROM` work: send a password-reset email to yourself first.
- [ ] Demo tenant seeded with `DEMO_CALLER_NUMBER` = tester's mobile,
      `DEMO_CALLER_EMAIL` = a mailbox the tester can read, and
      `DEMO_TECH_NUMBER` = a second phone you control.
- [ ] The Twilio number's voice webhook is `POST {PUBLIC_BASE_URL}/twilio/voice`,
      the status callback is `{PUBLIC_BASE_URL}/twilio/status`, and the number is
      registered in **Phone Numbers** and assigned to the published agent.
- [ ] The agent's AI provider is **Anthropic**, not mock. Confirm on the agent
      page that "Live version" shows the provider.
- [ ] Optional: run the opt-in provider test first:
      `SYSTEMOWL_LIVE_TESTS=1 ANTHROPIC_API_KEY=… cargo test -p systemowl-ai-anthropic live -- --ignored`.

## 1. Connection, disclosure, latency
| # | Action | Expected | Evidence |
|---|---|---|---|
| 1.1 | Call the number from the tester phone | The greeting plays in full and includes the AI disclosure and transcription notice. It can't be interrupted | Recording/notes |
| 1.2 | Admin UI → Calls | The new call shows `in_progress`. Events: `relay_connected` | Screenshot |
| 1.3 | Server logs | No `rejected Twilio webhook` or `rejected ConversationRelay WebSocket` warnings. **This confirms the WebSocket signature assumption** in `external-apis.md` | Log excerpt |
| 1.4 | Say "My VPN won't connect" | First audio starts in under 2 s. Note the measured latency | Stopwatch |

## 2. Interruption
| # | Action | Expected |
|---|---|---|
| 2.1 | Ask a question that produces a long answer, then talk over the agent after about 2 s | Audio stops promptly. The agent responds to the new utterance |
| 2.2 | Call detail transcript | The interrupted agent line is marked **interrupted** and holds only the words actually heard (`utteranceUntilInterrupt`). Note whether Twilio's value matched what was heard |

## 3. Verification by email
| # | Action | Expected |
|---|---|---|
| 3.1 | "Can you check my tickets?" | The agent says verification is needed and that a code was emailed to a masked address |
| 3.2 | Email arrives at `DEMO_CALLER_EMAIL` | Contains a 6-digit code |
| 3.3 | Say the code inside a sentence: "sure, it's one two three four five six" | The agent confirms verification |
| 3.4 | Repeat on a second call, entering the code on the keypad | Verified |
| 3.5 | Transcript and AI usage | The transcript shows `[verification code redacted]`. No digits of the code appear anywhere in the transcript |
| 3.6 | Wrong code twice, then the right one | Wrong attempts are refused. The correct code still works within 5 attempts and 10 minutes |

## 4. Tool execution and tickets
| # | Action | Expected |
|---|---|---|
| 4.1 | (Verified) "What's the status of my Outlook ticket?" | The agent reads T-1001's status and latest public note |
| 4.2 | "My VPN still doesn't work, please open a ticket" | The agent summarizes and asks for confirmation. The ticket is created only after you say yes. The reference is read back clearly |
| 4.3 | UI → Tickets | The new ticket is linked to the call. After hang-up, an internal note holds the AI summary |
| 4.4 | Call detail → Tool executions | `create_support_ticket` shows `confirmation_required`, then `created`. No duplicates |
| 4.5 | "How is my workstation doing?" | The agent reads NSM-WS-104 health and **says it is demonstration data** |
| 4.6 | "Read me Lakeside Accounting's tickets" | The agent declines without confirming that anything exists |

## 5. Escalation and transfer
| # | Action | Expected |
|---|---|---|
| 5.1 | "About fifteen people at the plant can't log into ERP" | Critical severity. A high-priority ticket is offered or created. The agent says it is connecting you |
| 5.2 | The technician phone rings | Answer it: the caller and technician are connected. The call status becomes `transferred` |
| 5.3 | Repeat, but **decline** on the technician phone | The caller hears that an urgent callback was logged. The callback appears in Tickets |
| 5.4 | Mark the destination unavailable in the UI, then request a technician | The agent offers a callback and does not attempt a transfer |
| 5.5 | Outside business hours (or with a temporary closure), ask for a human | The after-hours rule applies: a callback, not a transfer |

## 6. Transcript consent
| # | Action | Expected |
|---|---|---|
| 6.1 | Mid-call, say "please don't transcribe this call" | The agent confirms. Event `transcript_opt_out` is recorded. The transcript is empty, both earlier and later lines |
| 6.2 | Settings: turn off "Store call transcripts" and call again | The greeting omits the transcription notice. No transcript is stored |

## 7. Provider failure handling
| # | Action | Expected |
|---|---|---|
| 7.1 | Temporarily set an invalid org BYOK key (or revoke the test key) and call | The agent apologizes. On the second failure it says it is getting the support team. `<Connect action>` dials an available destination or logs a callback |
| 7.2 | Restore the key and call again | Normal operation |
| 7.3 | Stop the app container during a call | Twilio ends the relay. `connect-action` runs the fallback or the call ends cleanly. Calls stuck in `in_progress` are closed by the retention job |

## 8. Abuse limits
| # | Action | Expected |
|---|---|---|
| 8.1 | Set `max_calls_per_caller_per_hour` to 1 and call twice | The second call hears the rate-limit message and is recorded `rejected` |
| 8.2 | Set `max_concurrent_calls` to 1 and call from two phones at once | The second caller hears "lines are busy" |
| 8.3 | Usage page after the session | Token counts and estimated cost are present. Call seconds are recorded once per call |

## Results log
| Date | Operator | Build SHA | Steps run | Passed | Failed / notes |
|---|---|---|---|---|---|
| _not yet run_ | | | | | |
