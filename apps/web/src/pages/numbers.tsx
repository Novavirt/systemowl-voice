import { useState, type FormEvent } from "react";
import { z } from "zod";
import { Trash2 } from "lucide-react";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { isE164 } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Field, Input, Select, Table, Td, Th } from "@/components/ui";
import { EmptyState, ErrorState, Loading, PageHeader } from "@/components/states";

const NumberRow = z.object({ id: z.string(), e164: z.string(), agent_id: z.string().nullable(), agent_name: z.string().nullable(), label: z.string(), active: z.boolean(), provider_config_id: z.string().nullable() });
const Caps = z.object({ twilio_webhook_url: z.string(), twilio_status_callback_url: z.string() }).loose();

export function NumbersPage() {
  const q = useOrgQuery("/numbers", z.array(NumberRow));
  const agents = useOrgQuery("/agents", z.array(z.object({ id: z.string(), name: z.string(), published_version: z.number().nullable() }).loose()));
  const caps = useOrgQuery("/capabilities", Caps);
  const create = useOrgMutation("post", "/numbers");
  const update = useOrgMutation<z.infer<typeof NumberRow>>("put", (v) => `/numbers/${v.id}`);
  const remove = useOrgMutation<string>("del", (id) => `/numbers/${id}`);
  const [form, setForm] = useState({ e164: "", label: "", agent_id: "" });
  const [err, setErr] = useState<string | null>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!isE164(form.e164)) return setErr("Use E.164 format, e.g. +15555550123.");
    setErr(null);
    await create.mutateAsync({ e164: form.e164.trim(), label: form.label, agent_id: form.agent_id || null, active: true });
    setForm({ e164: "", label: "", agent_id: "" });
  };

  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  return (
    <>
      <PageHeader title="Phone Numbers" description="Each number is mapped to one agent by server-side configuration. Callers can never choose an organization." />
      {caps.data && (
        <Card className="mb-6">
          <CardHeader>
            <CardTitle>Twilio configuration</CardTitle>
            <CardDescription>In the Twilio Console, set each number's "A call comes in" webhook (HTTP POST) and status callback to:</CardDescription>
          </CardHeader>
          <CardContent className="grid gap-2 font-mono text-xs">
            <div>Voice webhook: <span className="select-all rounded bg-muted px-2 py-1">{caps.data.twilio_webhook_url}</span></div>
            <div>Status callback: <span className="select-all rounded bg-muted px-2 py-1">{caps.data.twilio_status_callback_url}</span></div>
          </CardContent>
        </Card>
      )}
      <Card className="mb-6">
        <CardHeader><CardTitle>Add a number</CardTitle></CardHeader>
        <CardContent>
          <form onSubmit={submit} className="grid items-end gap-4 sm:grid-cols-4">
            <Field label="Number (E.164)" error={err}><Input placeholder="+15555550123" value={form.e164} onChange={(e) => setForm({ ...form, e164: e.target.value })} /></Field>
            <Field label="Label"><Input placeholder="Main support line" value={form.label} onChange={(e) => setForm({ ...form, label: e.target.value })} /></Field>
            <Field label="Agent">
              <Select value={form.agent_id} onChange={(e) => setForm({ ...form, agent_id: e.target.value })}>
                <option value="">Unassigned</option>
                {(agents.data ?? []).map((a) => <option key={a.id} value={a.id}>{a.name}{a.published_version ? "" : " (unpublished)"}</option>)}
              </Select>
            </Field>
            <Button type="submit" disabled={create.isPending}>Add number</Button>
          </form>
          {create.error && <div className="mt-3"><ErrorState error={create.error} /></div>}
        </CardContent>
      </Card>
      {q.data!.length === 0 ? <EmptyState title="No numbers yet" description="Buy a number in Twilio, then register it here." /> : (
        <Card>
          <Table>
            <thead><tr><Th>Number</Th><Th>Label</Th><Th>Agent</Th><Th>Status</Th><Th /></tr></thead>
            <tbody>
              {q.data!.map((n) => (
                <tr key={n.id}>
                  <Td className="font-mono">{n.e164}</Td>
                  <Td>{n.label || "—"}</Td>
                  <Td>
                    <Select value={n.agent_id ?? ""} onChange={(e) => update.mutate({ ...n, agent_id: e.target.value || null })}>
                      <option value="">Unassigned</option>
                      {(agents.data ?? []).map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
                    </Select>
                  </Td>
                  <Td>
                    <button onClick={() => update.mutate({ ...n, active: !n.active })}>{n.active ? <Badge tone="success">Active</Badge> : <Badge>Inactive</Badge>}</button>
                  </Td>
                  <Td className="text-right">
                    <Button variant="ghost" size="icon" aria-label="Remove number" onClick={() => confirm(`Remove ${n.e164}?`) && remove.mutate(n.id)}><Trash2 className="h-4 w-4" /></Button>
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
