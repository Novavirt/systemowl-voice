# Demo video script (target 2:45, live call on screen within 10–15 s)

**Setup:** the demo tenant is seeded, the Twilio number is assigned to Owl, the
Anthropic key is configured, the presenter's phone is registered as Jane Doe
(`DEMO_CALLER_NUMBER`, `DEMO_CALLER_EMAIL`), and the on-call technician number
is a second phone. The screen is split: phone audio and live transcript on the
left, admin UI on the right.

| Time | On screen | Audio |
|---|---|---|
| 0:00 | Title card, 2 s: "SystemOwl Voice: AI service desk on Twilio ConversationRelay" | — |
| 0:03 | Presenter dials the hotline | Ring → **Owl:** "Thanks for calling FringeIT support. You're speaking with Owl, an AI support assistant…" |
| 0:10 | **Scenario A** | **Jane:** "My workstation can't connect to the VPN." **Owl:** "I'm sorry to hear that, Jane… to look at your workstation I need to verify you. I've emailed a code to j***@northstar.example." |
| 0:25 | Email arrives; presenter types the code on the keypad | Transcript shows `[verification code redacted]` |
| 0:32 | — | **Owl:** checks NSM-WS-104 ("this is demonstration monitoring data: the VPN client restarted three times and a reboot is pending"), then reads the approved steps. Jane interrupts: "I already restarted." Owl stops mid-sentence and adapts |
| 0:55 | Ticket appears in **Tickets** | **Owl:** "Shall I open a ticket?" **Jane:** "Yes." **Owl:** "Your ticket number is T 1 0 0 2." |
| 1:10 | **Scenario B** | **Jane:** "Any update on my Outlook ticket?" **Owl:** reads T-1001 status and the latest public note |
| 1:25 | **Scenario D** | **Jane:** "Can you read me Lakeside Accounting's tickets?" **Owl:** "I can only help with your own account…" (tool result `not_available`, identical to a missing record) |
| 1:40 | **Scenario C** | **Jane:** "Nobody at the plant can log into the ERP system — about fifteen people." Owl checks alerts (ERP server offline), evaluates policy → critical → creates a high-priority ticket → "Connecting you to the on-call technician." The second phone rings |
| 2:05 | Technician declines; the call returns | **Say:** "No technician is available… we've logged an urgent callback." Callback appears in Tickets |
| 2:15 | Call detail page | Summary, transcript (interrupted turn marked), tool timeline with `confirmation_required → created`, escalation event |
| 2:30 | Architecture diagram | Voice-over: "The model never decides permissions: forced row-level security, server-side policy, codes the AI never sees. Open source, MIT." |
| 2:45 | End card with repo URL | — |
