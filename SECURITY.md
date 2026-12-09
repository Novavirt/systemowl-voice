# Security Policy

## Reporting a vulnerability
Please **do not** open public issues for security problems. Email
security@novavirt.example (placeholder: replace before publishing) with:
- a description and impact,
- steps to reproduce or a proof of concept,
- affected version or commit.

We'll acknowledge within 3 business days and aim to fix critical issues within
30 days. Coordinated disclosure is appreciated.

## Scope
Tenant isolation bypasses, authentication or authorization flaws, webhook or
WebSocket signature bypasses, prompt-injection paths that cause unauthorized
tool execution or data disclosure, verification-code leakage, and secret
exposure are all in scope.

## Supported versions
Only the latest release receives security fixes during the 0.x series.

The design and open items are in [docs/security-model.md](docs/security-model.md).
