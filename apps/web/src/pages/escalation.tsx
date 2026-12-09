import { useState, type FormEvent } from "react";
import { z } from "zod";
import { Trash2 } from "lucide-react";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { isE164 } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Field, Input, Select, Table, Td, Textarea, Th } from "@/components/ui";
import { ErrorState, Loading, PageHeader } from "@/components/states";

const Destination = z.object({ id: z.string(), label: z.string(), kind: z.string(), target: z.string(), available: z.boolean() });
const Condition = z.object({ type: z.string(), value: z.unknown().optional() });
const Action = z.object({ type: z.enum(["transfer", "callback", "ticket_only"]), destination_ids: z.array(z.string()).optional(), fallback: z.enum(["callback", "ticket_only"]).optional() });
const Rule = z.object({ name: z.string().min(1), conditions: z.array(Condition), action: Action });
const Policy = z.object({ name: z.string().min(1), rules: z.array(Rule), critical_affected_users: z.number().int().min(1) });
const PolicyRow = z.object({ id: z.string(), name: z.string(), policy: Policy, updated_at: z.string() });

export function EscalationPage() {
  const dests = useOrgQuery("/escalation-destinations", z.array(Destination));
  const policies = useOrgQuery("/escalation-policies", z.array(PolicyRow));
  const createDest = useOrgMutation("post", "/escalation-destinations");
  const updateDest = useOrgMutation<z.infer<typeof Destination>>("put", (d) => `/escalation-destinations/${d.id}`);
  const removeDest = useOrgMutation<string>("del", (id) => `/escalation-destinations/${id}`);
  const [form, setForm] = useState({ label: "", kind: "phone", target: "" });
  const [err, setErr] = useState<string | null>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (form.kind === "phone" && !isE164(form.target)) return setErr("Phone destinations must be E.164.");
    if (form.kind === "sip" && !form.target.startsWith("sip:")) return setErr("SIP destinations must start with sip:");
    setErr(null);
    await createDest.mutateAsync({ ...form, available: true });
    setForm({ label: "", kind: "phone", target: "" });
  };

  if (dests.isLoading || policies.isLoading) return <Loading />;
  const names = new Map((dests.data ?? []).map((d) => [d.id, d.label]));
  return (
    <>
      <PageHeader title="Escalation Policies" description="Deterministic rules decide when and where to escalate. The AI can only report facts; it can never choose a destination." />
      <Card className="mb-6">
        <CardHeader><CardTitle>Destinations</CardTitle><CardDescription>Mark a destination unavailable to skip it; the agent falls back to callbacks.</CardDescription></CardHeader>
        <CardContent className="grid gap-4">
          <Table>
            <thead><tr><Th>Label</Th><Th>Type</Th><Th>Target</Th><Th>Available</Th><Th /></tr></thead>
            <tbody>{(dests.data ?? []).map((d) => (
              <tr key={d.id}>
                <Td className="font-medium">{d.label}</Td><Td>{d.kind}</Td><Td className="font-mono text-xs">{d.target}</Td>
                <Td><button onClick={() => updateDest.mutate({ ...d, available: !d.available })}>{d.available ? <Badge tone="success">available</Badge> : <Badge>unavailable</Badge>}</button></Td>
                <Td className="text-right"><Button variant="ghost" size="icon" aria-label="Delete" onClick={() => confirm("Delete destination?") && removeDest.mutate(d.id)}><Trash2 className="h-4 w-4" /></Button></Td>
              </tr>))}
            </tbody>
          </Table>
          <form onSubmit={submit} className="grid items-end gap-3 sm:grid-cols-4">
            <Field label="Label"><Input value={form.label} onChange={(e) => setForm({ ...form, label: e.target.value })} /></Field>
            <Field label="Type"><Select value={form.kind} onChange={(e) => setForm({ ...form, kind: e.target.value })}><option value="phone">Phone</option><option value="sip">SIP</option><option value="queue">Technician queue</option></Select></Field>
            <Field label="Target" error={err}><Input value={form.target} onChange={(e) => setForm({ ...form, target: e.target.value })} placeholder="+15555550123" /></Field>
            <Button type="submit">Add destination</Button>
          </form>
          {createDest.error && <ErrorState error={createDest.error} />}
        </CardContent>
      </Card>
      {policies.error ? <ErrorState error={policies.error} /> : (policies.data ?? []).map((p) => <PolicyCard key={p.id} row={p} names={names} destinations={dests.data ?? []} />)}
    </>
  );
}

function describeCondition(c: z.infer<typeof Condition>) {
  const v = c.value === undefined ? "" : ` ${String(c.value)}`;
  return `${c.type.replaceAll("_", " ")}${v}`;
}

function PolicyCard({ row, names, destinations }: { row: z.infer<typeof PolicyRow>; names: Map<string, string>; destinations: z.infer<typeof Destination>[] }) {
  const save = useOrgMutation("put", `/escalation-policies/${row.id}`);
  const [json, setJson] = useState(() => JSON.stringify(row.policy, null, 2));
  const [err, setErr] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const submit = async () => {
    try {
      const parsed = Policy.safeParse(JSON.parse(json));
      if (!parsed.success) return setErr(parsed.error.issues.map((i) => `${i.path.join(".")}: ${i.message}`).join("; "));
      setErr(null);
      await save.mutateAsync(parsed.data);
      setEditing(false);
    } catch {
      setErr("Invalid JSON.");
    }
  };
  return (
    <Card className="mb-6">
      <CardHeader className="flex-row items-start justify-between">
        <div><CardTitle>{row.name}</CardTitle><CardDescription>Rules are evaluated top to bottom; the first match wins. Incidents affecting {row.policy.critical_affected_users}+ users are critical.</CardDescription></div>
        <Button variant="outline" size="sm" onClick={() => setEditing(!editing)}>{editing ? "Cancel" : "Edit rules (JSON)"}</Button>
      </CardHeader>
      <CardContent>
        {editing ? (
          <div className="grid gap-3">
            <p className="text-xs text-muted-foreground">Destination IDs: {destinations.map((d) => `${d.label} = ${d.id}`).join(" · ") || "none"}</p>
            <Textarea className="min-h-96 font-mono text-xs" value={json} onChange={(e) => setJson(e.target.value)} />
            {err && <p className="text-sm text-danger">{err}</p>}
            {save.error && <ErrorState error={save.error} />}
            <Button onClick={submit} className="w-fit">Save policy</Button>
          </div>
        ) : (
          <ol className="flex flex-col gap-2">
            {row.policy.rules.map((r, i) => (
              <li key={i} className="rounded-md border p-3 text-sm">
                <div className="font-medium">{i + 1}. {r.name}</div>
                <div className="mt-1 flex flex-wrap gap-1">{r.conditions.length === 0 ? <Badge>always</Badge> : r.conditions.map((c, j) => <Badge key={j} tone="primary">{describeCondition(c)}</Badge>)}</div>
                <div className="mt-1 text-muted-foreground">→ {r.action.type === "transfer" ? `Transfer to ${(r.action.destination_ids ?? []).map((d) => names.get(d) ?? "unknown").join(", ") || "(no destinations configured)"}, else ${r.action.fallback}` : r.action.type.replace("_", " ")}</div>
              </li>
            ))}
          </ol>
        )}
      </CardContent>
    </Card>
  );
}
