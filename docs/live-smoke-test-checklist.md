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

## Latency measurement method
Each caller turn records a `turn_metrics` call event:
- `first_token_ms`: utterance accepted → first token sent to Twilio.
- `ai_first_token_ms`: time to first token for each AI request.
- `total_ms`, `tool_ms`.

The call detail page shows the median and p95 under "Response latency".
Aggregate across calls with:
```sql
SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY (data->>'first_token_ms')::int) AS p50_ms,
       percentile_cont(0.95) WITHIN GROUP (ORDER BY (data->>'first_token_ms')::int) AS p95_ms, count(*)
FROM call_events WHERE kind = 'turn_metrics' AND data->>'first_token_ms' IS NOT NULL;
```
End-to-end latency as the caller hears it, from when they stop talking to
when audio starts, adds Twilio's end-of-speech detection and TTS. Measure it
on a phone recording of the call: the gap between the end of the caller's
speech and the start of the agent's audio, over at least 10 turns.

**Local baseline (2026-12-10, debug build, mock AI, real HTTP/WebSocket +
PostgreSQL, call simulator):** `first_token_ms` 2–3 ms and `total_ms` 2–4 ms
over 3 turns. This is server overhead only, including the per-turn usage
check, and is **not** representative of Claude or Twilio latency.

## 1. Connection, disclosure, latency
| # | Action | Expected | Evidence |
|---|---|---|---|
| 1.1 | Call the number from the tester phone | The greeting plays in full and includes the AI disclosure and transcription notice. It can't be interrupted | Recording/notes |
| 1.2 | Admin UI → Calls | The new call shows `in_progress`. Events: `relay_connected` | Screenshot |
| 1.3 | Server logs | No `rejected Twilio webhook` or `rejected ConversationRelay WebSocket` warnings. **This confirms the WebSocket signature assumption** in `external-apis.md` | Log excerpt |
| 1.4 | Say "My VPN won't connect" | Record `first_token_ms` from the call detail page, and the gap the caller hears from the recording. Target: audio within about 2 s | `turn_metrics` event + recording |
| 1.5 | After 10+ turns across test calls, run the SQL above | Record p50 and p95 | Query output |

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

## 5b. Usage limits mid-call
| # | Action | Expected |
|---|---|---|
| 5b.1 | During a call, lower the org's daily token limit below today's usage (Settings), then keep talking | On the next turn the agent says it's getting the support team, and the transfer or callback fallback runs. No limit details are spoken |

## 6. Transcript consent
| # | Action | Expected |
|---|---|---|
| 6.1 | Mid-call, say "please don't transcribe this call" | The agent confirms. Event `transcript_opt_out` is recorded. The transcript is empty, both earlier and later lines |
| 6.2 | Settings: turn off "Store call transcripts" and call again | The greeting omits the transcription notice. No transcript is stored |
| 6.3 | After 6.1, open the call's summary and any ticket it created | The summary is **metadata-only** (`generated_by: metadata_only`, no conversation content). Any ticket note says "Metadata-only call summary" |
| 6.4 | Turn off "Store AI call summaries" and call again | Metadata-only summary even without an opt-out. The transcript still follows its own setting |

## 6b. Judge access (synthetic data only)
| # | Action | Expected |
|---|---|---|
| 6b.1 | `systemowl-voice add-demo-contact +1JUDGEPHONE judge@example.com Judge One` | The contact is created under the synthetic "Northstar Manufacturing" in the **demo** tenant only |
| 6b.2 | Judge calls from that phone and verifies by email | Sees only synthetic tickets and devices, with the "demonstration data" disclosure |
| 6b.3 | Call from an unregistered phone | Anonymous flow: intake ticket, hours, escalation. No account data |

## 7. Provider failure handling
| # | Action | Expected |
|---|---|---|
| 7.1 | Temporarily set an invalid org BYOK key (or revoke the test key) and call | The agent apologizes with a generic phrase. **No error text, status code, URL, or key fragment is spoken.** On the second failure it says it is getting the support team. `<Connect action>` dials an available destination or logs a callback |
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
