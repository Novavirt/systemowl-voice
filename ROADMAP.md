# Roadmap

Version assignments are provisional.

## v0.1.0: Hackathon release (Jan 2027)
Core voice agent, local ticketing, demo RMM, knowledge, escalation, admin UI.
See [docs/implementation-checklist.md](docs/implementation-checklist.md).

### Immediately after v0.1.0
- ConversationRelay `applicationReconnect` session recovery.
- Embedding provider (OpenAI-compatible / local) for semantic search.
- SuperOps PSA/RMM once API access is verified.
- OpenAI provider.

## v0.2.0: Expanded integrations
More PSA (HaloPSA, ConnectWise, Autotask, Ticketoid, SystemOwl PSA) and RMM
(NinjaOne, SystemOwl RMM). More AI providers (Gemini, OpenAI-compatible,
Ollama). Customer self-service configuration. Improved analytics.

## v0.3.0: Unified communications
SIP, Asterisk/FreePBX, Grandstream, Telnyx. Authorized outbound callbacks.
Scheduled support notifications. Richer routing.

## v0.4.0: Hosted platform readiness
Subscriptions, quotas, onboarding, hosted deployment automation, advanced usage
reporting.

## v0.5.0: Enterprise
SAML, OIDC, advanced audit reporting, configurable retention policies,
enterprise deployment options.

## v1.0.0: General availability
Stable provider interfaces and public API, HA options, comprehensive
integration docs, SystemOwl ecosystem integrations.

## Commercial model
Open-source core (MIT) that stays genuinely usable when self-hosted. Managed
hosting, enterprise support, managed telephony, and compliance reporting may be
offered commercially, separately from this repository.
