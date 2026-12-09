# External APIs and credentials

| Service | Used for | Credentials | Where configured | Verification status |
|---|---|---|---|---|
| Twilio Programmable Voice + ConversationRelay | Inbound calls, STT/TTS, transfer | Account SID + Auth Token (per account/subaccount) | `TWILIO_AUTH_TOKEN` (platform) or per-org **Integrations → Telephony** | Protocol implemented from official docs (below). **No live call made yet.** |
| Anthropic Messages API | Conversation, tool use, summaries | API key | `ANTHROPIC_API_KEY` (platform) or per-org BYOK | Wire format per Anthropic docs (`anthropic-version: 2026-10-21`). **Live test opt-in, not yet run.** |
| SMTP (any provider) | Verification codes, account email | SMTP URL | `SMTP_URL`, `EMAIL_FROM` | Tested against Mailpit locally |
| SuperOps (GraphQL) | PSA tickets, RMM data | API token, subdomain, regional endpoint | **Integrations → PSA/RMM** | **Blocked.** See below |

## Twilio ConversationRelay: what we rely on
Sources (fetched 2026-12-09):
`/docs/voice/conversationrelay/websocket-messages`, `/docs/voice/twiml/connect/conversationrelay`,
`/docs/voice/conversationrelay/onboarding`, and `/docs/voice/conversationrelay/best-practices`.

- Inbound: `setup`, `prompt` (`voicePrompt`, `lang`, `last`), `interrupt`
  (`utteranceUntilInterrupt`, `durationUntilInterruptMs`), `dtmf` (`digit`),
  `info`, `error` (`description`). Unknown types are ignored.
- Outbound: `text` (`token`, `last`, optional `lang`, `interruptible`,
  `preemptible`), `play`, `sendDigits`, and `end` (`handoffData`, a JSON string).
- TwiML: `<Connect action>` wrapping `<ConversationRelay url welcomeGreeting …>`.
  We set `dtmfDetection="true"`, `interruptible="any"`, and
  `welcomeGreetingInterruptible="none"` so the AI disclosure is always heard.
- Signatures: the WebSocket handshake carries `X-Twilio-Signature` and uses the
  standard webhook algorithm.

**Assumptions to confirm on the first live call**, all of them logged in call
events:
1. The signed URL for the WebSocket handshake is the exact `wss://…` URL from
   TwiML, query string included. Port variants are accepted.
2. The `<Connect action>` callback is a form POST with `CallSid`,
   `SessionStatus`, `SessionDuration`, `HandoffData`, and
   `ErrorCode`/`ErrorMessage`.
3. `utteranceUntilInterrupt` reflects the words actually heard. We store it as
   the delivered text.

## SuperOps: verification checklist (blocked)
The spec requires that we not invent GraphQL operations. Before any operation is
implemented:
- [ ] Obtain an API token and a sandbox tenant.
- [ ] Confirm the regional endpoint URL(s) and required headers (API token,
      customer subdomain).
- [ ] Confirm the queries and mutations for clients, sites, users/contacts,
      tickets (create/get/list/notes), priorities, assets, and alerts, plus
      their required permission scopes.
- [ ] Record the schema shapes in `providers/integrations/superops/README.md`.
- [ ] Add contract tests against recorded responses.

Until then, an organization set to external ticketing gets honest "that system
isn't connected" responses. The agent offers a callback instead.
