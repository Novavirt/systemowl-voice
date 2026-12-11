import { useEffect, useState, type FormEvent } from "react";
import { z } from "zod";
import { api, ROLE_LABELS, type Role } from "@/lib/api";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { useSession } from "@/lib/session";
import { formatDate } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Checkbox, Field, Input, Select, Table, Td, Th } from "@/components/ui";
import { ErrorState, Loading, PageHeader } from "@/components/states";

const Limits = z.object({ max_concurrent_calls: z.number(), max_call_seconds: z.number(), max_calls_per_caller_per_hour: z.number(), max_daily_ai_tokens: z.number(), max_daily_estimated_spend_usd: z.number() });
const OrgResp = z.object({
  organization: z.object({ id: z.string(), name: z.string(), kind: z.string(), transcript_retention_days: z.number(), store_transcripts: z.boolean(), recording_enabled: z.boolean(), limits: Limits, is_demo: z.boolean(), transcript_notice: z.string(), store_ai_summaries: z.boolean(), attach_summaries_to_tickets: z.boolean() }).loose(),
  role: z.string(),
  permissions: z.array(z.string()),
});
const Member = z.object({ user_id: z.string(), email: z.string(), display_name: z.string(), role: z.string(), created_at: z.string() });
const Invitation = z.object({ id: z.string(), email: z.string(), role: z.string(), expires_at: z.string(), accepted_at: z.string().nullable() });

export function SettingsPage() {
  const q = useOrgQuery("", OrgResp);
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  const perms = new Set(q.data!.permissions);
  return (
    <>
      <PageHeader title="Settings" description={<>Your role: <Badge tone="primary">{ROLE_LABELS[q.data!.role as Role] ?? q.data!.role}</Badge></>} />
      <div className="grid gap-6">
        <OrgSettings data={q.data!} canEdit={perms.has("org_manage")} />
        {perms.has("members_manage") && <Members />}
        <Account />
      </div>
    </>
  );
}

function OrgSettings({ data, canEdit }: { data: z.infer<typeof OrgResp>; canEdit: boolean }) {
  const o = data.organization;
  const save = useOrgMutation("patch", "");
  const [f, setF] = useState({ name: o.name, transcript_retention_days: o.transcript_retention_days, store_transcripts: o.store_transcripts, transcript_notice: o.transcript_notice, store_ai_summaries: o.store_ai_summaries, attach_summaries_to_tickets: o.attach_summaries_to_tickets, limits: o.limits });
  const [ok, setOk] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setOk(false);
    await save.mutateAsync(f);
    setOk(true);
  };
  const lim = (k: keyof typeof f.limits) => (e: { target: { value: string } }) => setF({ ...f, limits: { ...f.limits, [k]: Number(e.target.value) } });
  return (
    <Card>
      <CardHeader><CardTitle>Organization</CardTitle><CardDescription>{o.kind === "msp" ? "Managed service provider" : "Internal IT department"}{o.is_demo && " · demonstration tenant (synthetic data)"}</CardDescription></CardHeader>
      <CardContent>
        <form onSubmit={submit} className="grid gap-4">
          <fieldset disabled={!canEdit} className="grid gap-4 sm:grid-cols-3">
            <Field label="Name"><Input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></Field>
            <Field label="Transcript retention (days)" hint="Transcripts are deleted automatically after this period."><Input type="number" min={0} max={3650} value={f.transcript_retention_days} onChange={(e) => setF({ ...f, transcript_retention_days: Number(e.target.value) })} /></Field>
            <div className="flex flex-col justify-end gap-2">
              <Checkbox label="Store call transcripts" checked={f.store_transcripts} onChange={(e) => setF({ ...f, store_transcripts: e.target.checked })} />
              <Checkbox label="Store AI call summaries (conversation-derived)" checked={f.store_ai_summaries} onChange={(e) => setF({ ...f, store_ai_summaries: e.target.checked })} />
              <Checkbox label="Add call summaries to tickets created on the call" checked={f.attach_summaries_to_tickets} onChange={(e) => setF({ ...f, attach_summaries_to_tickets: e.target.checked })} />
              <p className="text-xs text-muted-foreground">These are separate settings. If a caller opts out of transcription, that call only gets a metadata summary, with no conversation content. Audio recording isn't supported and stays disabled.</p>
            </div>
            <Field className="sm:col-span-3" label="Transcription notice" hint="Spoken right after the AI disclosure when transcripts are stored. Callers can opt out by saying &quot;don't transcribe&quot;; stored lines for that call are deleted.">
              <Input value={f.transcript_notice} onChange={(e) => setF({ ...f, transcript_notice: e.target.value })} />
            </Field>
            <Field label="Max concurrent calls"><Input type="number" min={1} value={f.limits.max_concurrent_calls} onChange={lim("max_concurrent_calls")} /></Field>
            <Field label="Calls per caller per hour"><Input type="number" min={1} value={f.limits.max_calls_per_caller_per_hour} onChange={lim("max_calls_per_caller_per_hour")} /></Field>
            <Field label="Max call length (seconds)"><Input type="number" min={60} value={f.limits.max_call_seconds} onChange={lim("max_call_seconds")} /></Field>
            <Field label="Daily AI token limit"><Input type="number" min={0} value={f.limits.max_daily_ai_tokens} onChange={lim("max_daily_ai_tokens")} /></Field>
            <Field label="Daily estimated spend limit (USD)"><Input type="number" min={0} step="0.01" value={f.limits.max_daily_estimated_spend_usd} onChange={lim("max_daily_estimated_spend_usd")} /></Field>
          </fieldset>
          {save.error && <ErrorState error={save.error} />}
          {ok && <p className="text-sm text-success">Saved.</p>}
          {canEdit && <Button type="submit" className="w-fit">Save organization settings</Button>}
        </form>
      </CardContent>
    </Card>
  );
}

function Members() {
  const members = useOrgQuery("/members", z.array(Member));
  const invites = useOrgQuery("/invitations", z.array(Invitation));
  const invite = useOrgMutation("post", "/invitations");
  const setRole = useOrgMutation<{ user_id: string; role: string }>("patch", (v) => `/members/${v.user_id}`);
  const remove = useOrgMutation<string>("del", (id) => `/members/${id}`);
  const [form, setForm] = useState({ email: "", role: "technician" });
  return (
    <Card>
      <CardHeader><CardTitle>Members</CardTitle><CardDescription>Platform administrators have no access to your data unless an audited, time-limited grant is created — it appears in your audit log.</CardDescription></CardHeader>
      <CardContent className="grid gap-4">
        <Table>
          <thead><tr><Th>Name</Th><Th>Email</Th><Th>Role</Th><Th /></tr></thead>
          <tbody>{(members.data ?? []).map((m) => (
            <tr key={m.user_id}>
              <Td>{m.display_name}</Td><Td>{m.email}</Td>
              <Td><Select value={m.role} onChange={(e) => setRole.mutate({ user_id: m.user_id, role: e.target.value })}>{Object.entries(ROLE_LABELS).filter(([k]) => k !== "platform_administrator").map(([k, v]) => <option key={k} value={k}>{v}</option>)}</Select></Td>
              <Td className="text-right"><Button variant="ghost" size="sm" onClick={() => confirm(`Remove ${m.email}?`) && remove.mutate(m.user_id)}>Remove</Button></Td>
            </tr>))}
          </tbody>
        </Table>
        {(setRole.error || remove.error) && <ErrorState error={setRole.error ?? remove.error} />}
        <form className="grid items-end gap-3 sm:grid-cols-3" onSubmit={async (e) => { e.preventDefault(); await invite.mutateAsync(form); setForm({ ...form, email: "" }); }}>
          <Field label="Invite by email"><Input type="email" value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} /></Field>
          <Field label="Role"><Select value={form.role} onChange={(e) => setForm({ ...form, role: e.target.value })}>{Object.entries(ROLE_LABELS).filter(([k]) => k !== "platform_administrator").map(([k, v]) => <option key={k} value={k}>{v}</option>)}</Select></Field>
          <Button type="submit">Send invitation</Button>
        </form>
        {invite.error && <ErrorState error={invite.error} />}
        {(invites.data ?? []).filter((i) => !i.accepted_at).length > 0 && (
          <div className="text-sm"><div className="mb-1 font-medium">Pending invitations</div>
            {invites.data!.filter((i) => !i.accepted_at).map((i) => <div key={i.id} className="text-muted-foreground">{i.email} · {ROLE_LABELS[i.role as Role] ?? i.role} · expires {formatDate(i.expires_at)}</div>)}
          </div>
        )}
      </CardContent>
    </Card>
  );
}

const SessionInfo = z.object({ id: z.string(), ip: z.string().nullable(), user_agent: z.string().nullable(), created_at: z.string(), last_seen_at: z.string() });

function Account() {
  const { me } = useSession();
  const [sessions, setSessions] = useState<z.infer<typeof SessionInfo>[]>([]);
  const [pw, setPw] = useState({ current_password: "", new_password: "" });
  const [msg, setMsg] = useState<string | null>(null);
  const [err, setErr] = useState<unknown>(null);
  const load = () => api.get("/auth/sessions", z.array(SessionInfo)).then(setSessions).catch(() => undefined);
  useEffect(() => { void load(); }, []);
  return (
    <Card>
      <CardHeader><CardTitle>Your account</CardTitle><CardDescription>{me?.email}</CardDescription></CardHeader>
      <CardContent className="grid gap-6 lg:grid-cols-2">
        <form className="grid gap-3" onSubmit={async (e) => {
          e.preventDefault(); setErr(null); setMsg(null);
          try { await api.post("/auth/change-password", pw); setMsg("Password changed. Other sessions were signed out."); setPw({ current_password: "", new_password: "" }); void load(); } catch (x) { setErr(x); }
        }}>
          <Field label="Current password"><Input type="password" autoComplete="current-password" value={pw.current_password} onChange={(e) => setPw({ ...pw, current_password: e.target.value })} /></Field>
          <Field label="New password" hint="At least 12 characters."><Input type="password" autoComplete="new-password" value={pw.new_password} onChange={(e) => setPw({ ...pw, new_password: e.target.value })} /></Field>
          {err ? <ErrorState error={err} /> : null}
          {msg && <p className="text-sm text-success">{msg}</p>}
          <Button type="submit" className="w-fit">Change password</Button>
        </form>
        <div>
          <div className="mb-2 flex items-center justify-between"><span className="text-sm font-medium">Active sessions</span>
            <Button variant="outline" size="sm" onClick={() => api.post("/auth/sessions/revoke-others").then(load)}>Sign out other sessions</Button></div>
          <ul className="flex flex-col gap-2 text-sm">
            {sessions.map((s) => (
              <li key={s.id} className="flex items-center justify-between rounded-md border p-2">
                <div><div className="text-xs">{s.ip ?? "unknown IP"} · last seen {formatDate(s.last_seen_at)}</div><div className="max-w-xs truncate text-xs text-muted-foreground">{s.user_agent ?? ""}</div></div>
                <Button variant="ghost" size="sm" onClick={() => api.del(`/auth/sessions/${s.id}`).then(load)}>Revoke</Button>
              </li>
            ))}
          </ul>
        </div>
      </CardContent>
    </Card>
  );
}
