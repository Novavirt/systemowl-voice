import { useState, type FormEvent } from "react";
import { z } from "zod";
import { Trash2 } from "lucide-react";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { formatDate } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Checkbox, Field, Input, Select, Table, Td, Th } from "@/components/ui";
import { ErrorState, Loading, PageHeader } from "@/components/states";

const Provider = z.object({ id: z.string(), kind: z.string(), provider: z.string(), display_name: z.string(), settings: z.record(z.string(), z.unknown()), has_credential: z.boolean(), credential_hint: z.string().nullable(), is_default: z.boolean(), enabled: z.boolean(), updated_at: z.string() });

const KINDS: Record<string, { label: string; providers: { value: string; label: string; secret: string; settings: { key: string; label: string; placeholder?: string }[] }[] }> = {
  telephony: { label: "Telephony", providers: [{ value: "twilio", label: "Twilio", secret: "Auth token", settings: [{ key: "account_sid", label: "Account SID", placeholder: "AC…" }] }] },
  ai: { label: "AI provider", providers: [
    { value: "anthropic", label: "Anthropic Claude (bring your own key)", secret: "API key", settings: [] },
  ] },
  psa: { label: "PSA (ticketing)", providers: [{ value: "superops", label: "SuperOps (pending verification)", secret: "API token", settings: [{ key: "api_endpoint", label: "GraphQL endpoint", placeholder: "https://…superops.ai/…" }, { key: "customer_subdomain", label: "Subdomain" }] }] },
  rmm: { label: "RMM", providers: [{ value: "superops", label: "SuperOps RMM (pending verification)", secret: "API token", settings: [{ key: "api_endpoint", label: "GraphQL endpoint" }, { key: "customer_subdomain", label: "Subdomain" }] }] },
};

export function IntegrationsPage() {
  const q = useOrgQuery("/integrations", z.array(Provider));
  const org = useOrgQuery("", z.object({ organization: z.object({ ticketing_mode: z.string(), rmm_mode: z.string() }).loose() }).loose());
  const updateOrg = useOrgMutation("patch", "");
  const create = useOrgMutation("post", "/integrations");
  const remove = useOrgMutation<string>("del", (id) => `/integrations/${id}`);
  const [kind, setKind] = useState("ai");
  const [provider, setProvider] = useState("anthropic");
  const [displayName, setDisplayName] = useState("");
  const [secret, setSecret] = useState("");
  const [settings, setSettings] = useState<Record<string, string>>({});
  const [isDefault, setIsDefault] = useState(true);

  const p = KINDS[kind]?.providers.find((x) => x.value === provider) ?? KINDS[kind]?.providers[0];
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!p) return;
    await create.mutateAsync({ kind, provider: p.value, display_name: displayName || p.label, settings, secret: secret || null, is_default: isDefault, enabled: true });
    setSecret("");
    setSettings({});
    setDisplayName("");
  };

  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  const o = org.data?.organization;
  return (
    <>
      <PageHeader title="Integrations" description="Credentials are encrypted at rest (AES-256-GCM) and are never shown again after saving." />
      {o && (
        <Card className="mb-6">
          <CardHeader><CardTitle>Systems of record</CardTitle><CardDescription>Which systems the agent uses for tickets and device data.</CardDescription></CardHeader>
          <CardContent className="grid gap-4 sm:grid-cols-2">
            <Field label="Ticketing" hint="External PSA operations report 'not connected' until the integration is verified — they never fake success.">
              <Select value={o.ticketing_mode} onChange={(e) => updateOrg.mutate({ ticketing_mode: e.target.value })}>
                <option value="local">SystemOwl local ticketing</option><option value="external">External PSA</option>
              </Select>
            </Field>
            <Field label="Device data (RMM)">
              <Select value={o.rmm_mode} onChange={(e) => updateOrg.mutate({ rmm_mode: e.target.value })}>
                <option value="none">None</option><option value="demo">Demonstration RMM (synthetic data)</option><option value="external">External RMM</option>
              </Select>
            </Field>
          </CardContent>
        </Card>
      )}
      <Card className="mb-6">
        <CardHeader><CardTitle>Add provider</CardTitle></CardHeader>
        <CardContent>
          <form onSubmit={submit} className="grid items-end gap-4 sm:grid-cols-2 lg:grid-cols-3">
            <Field label="Type"><Select value={kind} onChange={(e) => { setKind(e.target.value); setProvider(KINDS[e.target.value]?.providers[0]?.value ?? ""); setSettings({}); }}>{Object.entries(KINDS).map(([k, v]) => <option key={k} value={k}>{v.label}</option>)}</Select></Field>
            <Field label="Provider"><Select value={provider} onChange={(e) => setProvider(e.target.value)}>{KINDS[kind]?.providers.map((x) => <option key={x.value} value={x.value}>{x.label}</option>)}</Select></Field>
            <Field label="Display name"><Input value={displayName} onChange={(e) => setDisplayName(e.target.value)} placeholder={p?.label} /></Field>
            {p?.settings.map((s) => (
              <Field key={s.key} label={s.label}><Input value={settings[s.key] ?? ""} placeholder={s.placeholder} onChange={(e) => setSettings({ ...settings, [s.key]: e.target.value })} /></Field>
            ))}
            <Field label={p?.secret ?? "Secret"} hint="Write-only."><Input type="password" autoComplete="off" value={secret} onChange={(e) => setSecret(e.target.value)} /></Field>
            <Checkbox label="Default for this type" checked={isDefault} onChange={(e) => setIsDefault(e.target.checked)} />
            <Button type="submit" disabled={create.isPending}>Save</Button>
          </form>
          {create.error && <div className="mt-3"><ErrorState error={create.error} /></div>}
        </CardContent>
      </Card>
      <Card>
        <Table>
          <thead><tr><Th>Name</Th><Th>Type</Th><Th>Credential</Th><Th>Status</Th><Th>Updated</Th><Th /></tr></thead>
          <tbody>
            {q.data!.length === 0 && <tr><Td colSpan={6} className="text-center text-muted-foreground">No providers configured. The platform defaults apply.</Td></tr>}
            {q.data!.map((x) => (
              <tr key={x.id}>
                <Td className="font-medium">{x.display_name}<div className="font-mono text-xs text-muted-foreground">{x.provider}</div></Td>
                <Td>{KINDS[x.kind]?.label ?? x.kind}</Td>
                <Td className="font-mono text-xs">{x.has_credential ? x.credential_hint : "—"}</Td>
                <Td className="space-x-1">{x.enabled ? <Badge tone="success">enabled</Badge> : <Badge>disabled</Badge>}{x.is_default && <Badge tone="primary">default</Badge>}{x.provider === "superops" && <Badge tone="warning">pending verification</Badge>}</Td>
                <Td className="text-xs text-muted-foreground">{formatDate(x.updated_at)}</Td>
                <Td className="text-right"><Button variant="ghost" size="icon" aria-label="Delete" onClick={() => confirm("Delete this provider and its credential?") && remove.mutate(x.id)}><Trash2 className="h-4 w-4" /></Button></Td>
              </tr>
            ))}
          </tbody>
        </Table>
      </Card>
    </>
  );
}
