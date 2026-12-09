import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { z } from "zod";
import { Plus, Rocket } from "lucide-react";
import { Agent, type AgentSettings } from "@/lib/api";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { formatDate } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Checkbox, Field, Input, Select, Table, Td, Textarea, Th } from "@/components/ui";
import { EmptyState, ErrorState, Loading, PageHeader } from "@/components/states";

const Tool = z.object({ name: z.string(), description: z.string(), min_verification: z.string(), mutating: z.boolean(), requires_confirmation: z.boolean(), timeout_seconds: z.number() });
const Named = z.array(z.object({ id: z.string(), name: z.string() }));

export function AgentsPage() {
  const q = useOrgQuery("/agents", z.array(Agent));
  const nav = useNavigate();
  const create = useOrgMutation<{ name: string }, { id: string }>("post", "/agents");
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  return (
    <>
      <PageHeader
        title="Voice Agents"
        description="Agents answer calls using their published configuration. Draft changes never affect live calls until published."
        actions={<Button onClick={async () => { const a = await create.mutateAsync({ name: `New agent ${new Date().toLocaleTimeString()}` }); nav(`/agents/${a.id}`); }}><Plus className="h-4 w-4" /> New agent</Button>}
      />
      {q.data!.length === 0 ? <EmptyState title="No agents" /> : (
        <Card>
          <Table>
            <thead><tr><Th>Name</Th><Th>Model</Th><Th>Published</Th><Th>Status</Th></tr></thead>
            <tbody>
              {q.data!.map((a) => (
                <tr key={a.id} className="hover:bg-muted/50">
                  <Td><Link className="font-medium hover:text-primary" to={`/agents/${a.id}`}>{a.name}</Link><div className="text-xs text-muted-foreground">{a.description}</div></Td>
                  <Td className="font-mono text-xs">{a.draft_config.ai_provider} · {a.draft_config.model}</Td>
                  <Td>{a.published_version ? <>v{a.published_version} <span className="text-xs text-muted-foreground">{formatDate(a.published_at)}</span></> : <span className="text-muted-foreground">Never</span>}</Td>
                  <Td className="space-x-1">
                    {!a.enabled && <Badge>Disabled</Badge>}
                    {a.published_version ? <Badge tone="success">Live</Badge> : <Badge tone="warning">Draft only</Badge>}
                    {a.has_unpublished_changes && a.published_version && <Badge tone="primary">Unpublished changes</Badge>}
                  </Td>
                </tr>
              ))}
            </tbody>
          </Table>
        </Card>
      )}
    </>
  );
}

export function AgentEditorPage() {
  const { id } = useParams();
  const q = useOrgQuery(`/agents/${id}`, Agent);
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  return <AgentEditor key={`${id}:${q.data!.updated_at}`} id={id!} agent={q.data!} />;
}

function AgentEditor({ id, agent }: { id: string; agent: Agent }) {
  const tools = useOrgQuery("/agent-tools", z.array(Tool));
  const schedules = useOrgQuery("/schedules", z.array(z.object({ id: z.string(), name: z.string() })));
  const policies = useOrgQuery("/escalation-policies", Named);
  const versions = useOrgQuery(`/agents/${id}/versions`, z.array(z.object({ id: z.string(), version: z.number(), published_at: z.string() })));
  const save = useOrgMutation("put", `/agents/${id}`);
  const publish = useOrgMutation("post", `/agents/${id}/publish`);
  const [name, setName] = useState(agent.name);
  const [description, setDescription] = useState(agent.description);
  const [enabled, setEnabled] = useState(agent.enabled);
  const [s, setS] = useState<AgentSettings>(agent.draft_config);
  const [msg, setMsg] = useState<string | null>(null);
  const up = <K extends keyof AgentSettings>(k: K, v: AgentSettings[K]) => setS({ ...s, [k]: v });
  const doSave = async () => {
    setMsg(null);
    await save.mutateAsync({ name, description, enabled, settings: s });
    setMsg("Draft saved.");
  };

  return (
    <>
      <PageHeader
        title={name || "Agent"}
        description={agent.published_version ? `Live version: v${agent.published_version}` : "Not yet published — calls cannot use this agent."}
        actions={<>
          <Button variant="outline" onClick={doSave} disabled={save.isPending}>Save draft</Button>
          <Button onClick={async () => { await doSave(); await publish.mutateAsync({}); setMsg("Published. New calls use this version."); }} disabled={publish.isPending}><Rocket className="h-4 w-4" /> Save & publish</Button>
        </>}
      />
      {(save.error || publish.error) && <div className="mb-4"><ErrorState error={save.error ?? publish.error} /></div>}
      {msg && <div className="mb-4 rounded-md border border-success/40 bg-success/10 p-3 text-sm">{msg}</div>}
      <div className="grid gap-6 lg:grid-cols-3">
        <div className="flex flex-col gap-6 lg:col-span-2">
          <Card>
            <CardHeader><CardTitle>Identity & conversation</CardTitle></CardHeader>
            <CardContent className="grid gap-4">
              <div className="grid gap-4 sm:grid-cols-2">
                <Field label="Name"><Input value={name} onChange={(e) => setName(e.target.value)} /></Field>
                <Field label="Description"><Input value={description} onChange={(e) => setDescription(e.target.value)} /></Field>
              </div>
              <Field label="Greeting" hint="Spoken when the call connects. If it doesn't say the caller is talking to an AI, a disclosure is added automatically.">
                <Textarea value={s.greeting} onChange={(e) => up("greeting", e.target.value)} rows={2} />
              </Field>
              <Field label="Persona"><Textarea value={s.persona} onChange={(e) => up("persona", e.target.value)} rows={2} /></Field>
              <Field label="Instructions" hint="Organization-specific guidance. Safety rules (no passwords, no impersonating humans, verification) always apply and can't be overridden.">
                <Textarea value={s.instructions} onChange={(e) => up("instructions", e.target.value)} rows={6} />
              </Field>
              <Checkbox label="Agent enabled" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>Allowed tools</CardTitle>
              <CardDescription>The server enforces verification, confirmation, and tenant scope for every tool regardless of what the model asks for.</CardDescription>
            </CardHeader>
            <CardContent className="grid gap-3 sm:grid-cols-2">
              {(tools.data ?? []).map((t) => (
                <Checkbox
                  key={t.name}
                  checked={s.allowed_tools.includes(t.name)}
                  onChange={(e) => up("allowed_tools", e.target.checked ? [...s.allowed_tools, t.name] : s.allowed_tools.filter((x) => x !== t.name))}
                  label={<><span className="font-mono text-xs">{t.name}</span>{" "}
                    {t.min_verification !== "anonymous" && <Badge tone="primary">{t.min_verification}</Badge>}{" "}
                    {t.requires_confirmation && <Badge tone="warning">confirm</Badge>}
                    <div className="text-xs text-muted-foreground">{t.description}</div></>}
                />
              ))}
            </CardContent>
          </Card>
        </div>
        <div className="flex flex-col gap-6">
          <Card>
            <CardHeader><CardTitle>AI model</CardTitle></CardHeader>
            <CardContent className="grid gap-4">
              <Field label="Provider">
                <Select value={s.ai_provider} onChange={(e) => up("ai_provider", e.target.value)}>
                  <option value="anthropic">Anthropic Claude</option>
                  <option value="mock">Mock (development only)</option>
                </Select>
              </Field>
              <Field label="Model"><Input value={s.model} onChange={(e) => up("model", e.target.value)} className="font-mono" /></Field>
              <Field label="Effort" hint="Lower effort responds faster on the phone.">
                <Select value={s.effort ?? ""} onChange={(e) => up("effort", e.target.value || null)}>
                  <option value="low">Low (fastest)</option><option value="medium">Medium</option><option value="high">High</option>
                </Select>
              </Field>
            </CardContent>
          </Card>
          <Card>
            <CardHeader><CardTitle>Voice</CardTitle></CardHeader>
            <CardContent className="grid gap-4">
              <Field label="Language"><Input value={s.language} onChange={(e) => up("language", e.target.value)} /></Field>
              <Field label="TTS provider">
                <Select value={s.tts_provider ?? ""} onChange={(e) => up("tts_provider", e.target.value || null)}>
                  <option value="">Twilio default</option><option value="ElevenLabs">ElevenLabs</option><option value="Google">Google</option><option value="Amazon">Amazon</option>
                </Select>
              </Field>
              <Field label="Voice" hint="Provider-specific voice ID. Leave blank for the default."><Input value={s.voice ?? ""} onChange={(e) => up("voice", e.target.value || null)} /></Field>
            </CardContent>
          </Card>
          <Card>
            <CardHeader><CardTitle>Policies & limits</CardTitle></CardHeader>
            <CardContent className="grid gap-4">
              <Field label="Business hours" hint="Overrides customer and organization defaults.">
                <Select value={s.schedule_id ?? ""} onChange={(e) => up("schedule_id", e.target.value || null)}>
                  <option value="">Use customer/organization default</option>
                  {(schedules.data ?? []).map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
                </Select>
              </Field>
              <Field label="Escalation policy">
                <Select value={s.escalation_policy_id ?? ""} onChange={(e) => up("escalation_policy_id", e.target.value || null)}>
                  <option value="">Organization default</option>
                  {(policies.data ?? []).map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
                </Select>
              </Field>
              <Field label="Max call duration (seconds)"><Input type="number" min={30} max={7200} value={s.max_call_seconds} onChange={(e) => up("max_call_seconds", Number(e.target.value))} /></Field>
              <Field label="Conversation token budget"><Input type="number" min={0} value={s.max_conversation_tokens} onChange={(e) => up("max_conversation_tokens", Number(e.target.value))} /></Field>
              <Field label="Max output tokens per turn"><Input type="number" min={256} max={32000} value={s.max_output_tokens_per_turn} onChange={(e) => up("max_output_tokens_per_turn", Number(e.target.value))} /></Field>
              <Checkbox label="Create intake tickets without asking the caller to confirm" checked={s.auto_create_intake_tickets} onChange={(e) => up("auto_create_intake_tickets", e.target.checked)} />
            </CardContent>
          </Card>
          <Card>
            <CardHeader><CardTitle>Published versions</CardTitle></CardHeader>
            <CardContent>
              {(versions.data ?? []).length === 0 ? <p className="text-sm text-muted-foreground">None yet.</p> : (
                <ul className="text-sm">{versions.data!.map((v) => <li key={v.id} className="flex justify-between py-1"><span>v{v.version}</span><span className="text-muted-foreground">{formatDate(v.published_at)}</span></li>)}</ul>
              )}
            </CardContent>
          </Card>
        </div>
      </div>
    </>
  );
}
