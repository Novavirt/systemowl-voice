import { useState, type FormEvent } from "react";
import { z } from "zod";
import { Trash2 } from "lucide-react";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { formatDate, isE164 } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Checkbox, Field, Input, Select, Table, Td, Th } from "@/components/ui";
import { EmptyState, ErrorState, Loading, PageHeader } from "@/components/states";

const Customer = z.object({ id: z.string(), name: z.string(), plan: z.string().nullable(), is_internal_default: z.boolean(), schedule_id: z.string().nullable(), escalation_policy_id: z.string().nullable(), notes: z.string(), created_at: z.string() });
const Contact = z.object({ id: z.string(), customer_id: z.string(), customer_name: z.string(), first_name: z.string(), last_name: z.string(), email: z.string().nullable(), phone_e164: z.string().nullable(), mobile_e164: z.string().nullable(), title: z.string().nullable(), is_vip: z.boolean(), active: z.boolean(), site_id: z.string().nullable() });
const Device = z.object({ id: z.string(), customer_id: z.string(), hostname: z.string(), device_type: z.string(), os: z.string().nullable(), online: z.boolean(), last_seen_at: z.string().nullable(), is_synthetic: z.boolean(), assigned_contact_id: z.string().nullable() });
const Alert = z.object({ id: z.string(), customer_id: z.string(), hostname: z.string().nullable(), severity: z.string(), title: z.string(), raised_at: z.string(), is_synthetic: z.boolean() });
const Named = z.array(z.object({ id: z.string(), name: z.string() }).loose());

export function CustomersPage() {
  const q = useOrgQuery("/customers", z.array(Customer));
  const schedules = useOrgQuery("/schedules", Named);
  const create = useOrgMutation("post", "/customers");
  const update = useOrgMutation<z.infer<typeof Customer>>("put", (c) => `/customers/${c.id}`);
  const [form, setForm] = useState({ name: "", plan: "" });
  const sched = new Map((schedules.data ?? []).map((s) => [s.id, s.name]));
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!form.name.trim()) return;
    await create.mutateAsync({ name: form.name, plan: form.plan || null, notes: "" });
    setForm({ name: "", plan: "" });
  };
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  return (
    <>
      <PageHeader title="Customers" description="Customer organizations served by your service desk. Customer settings override organization defaults." />
      <Card className="mb-6"><CardContent className="pt-5">
        <form onSubmit={submit} className="grid items-end gap-4 sm:grid-cols-3">
          <Field label="Customer name"><Input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} /></Field>
          <Field label="Support plan"><Input placeholder="e.g. Standard" value={form.plan} onChange={(e) => setForm({ ...form, plan: e.target.value })} /></Field>
          <Button type="submit">Add customer</Button>
        </form>
        {create.error && <div className="mt-3"><ErrorState error={create.error} /></div>}
      </CardContent></Card>
      {q.data!.length === 0 ? <EmptyState title="No customers" /> : (
        <Card><Table>
          <thead><tr><Th>Name</Th><Th>Plan</Th><Th>Business hours override</Th><Th>Created</Th></tr></thead>
          <tbody>{q.data!.map((c) => (
            <tr key={c.id}>
              <Td className="font-medium">{c.name} {c.is_internal_default && <Badge>internal default</Badge>}</Td>
              <Td>{c.plan ?? "—"}</Td>
              <Td>
                <Select value={c.schedule_id ?? ""} onChange={(e) => update.mutate({ ...c, schedule_id: e.target.value || null })}>
                  <option value="">Organization default</option>
                  {(schedules.data ?? []).map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
                </Select>
                <span className="sr-only">{sched.get(c.schedule_id ?? "")}</span>
              </Td>
              <Td className="text-xs text-muted-foreground">{formatDate(c.created_at)}</Td>
            </tr>))}
          </tbody>
        </Table></Card>
      )}
    </>
  );
}

export function ContactsPage() {
  const q = useOrgQuery("/contacts", z.array(Contact));
  const customers = useOrgQuery("/customers", Named);
  const create = useOrgMutation("post", "/contacts");
  const remove = useOrgMutation<string>("del", (id) => `/contacts/${id}`);
  const empty = { customer_id: "", first_name: "", last_name: "", email: "", phone_e164: "", title: "" };
  const [form, setForm] = useState(empty);
  const [err, setErr] = useState<string | null>(null);
  const set = (k: keyof typeof form) => (e: { target: { value: string } }) => setForm({ ...form, [k]: e.target.value });
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!form.customer_id || !form.first_name || !form.last_name) return setErr("Customer, first name, and last name are required.");
    if (form.phone_e164 && !isE164(form.phone_e164)) return setErr("Phone must be E.164, e.g. +15555550123.");
    setErr(null);
    await create.mutateAsync({ ...form, email: form.email || null, phone_e164: form.phone_e164 || null, title: form.title || null });
    setForm(empty);
  };
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  return (
    <>
      <PageHeader title="Contacts" description="Caller ID matches contacts by phone number. The email address is the registered channel used for one-time verification codes." />
      <Card className="mb-6"><CardHeader><CardTitle>Add contact</CardTitle></CardHeader><CardContent>
        <form onSubmit={submit} className="grid items-end gap-4 sm:grid-cols-3 lg:grid-cols-6">
          <Field label="Customer"><Select value={form.customer_id} onChange={set("customer_id")}><option value="">Select…</option>{(customers.data ?? []).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</Select></Field>
          <Field label="First name"><Input value={form.first_name} onChange={set("first_name")} /></Field>
          <Field label="Last name"><Input value={form.last_name} onChange={set("last_name")} /></Field>
          <Field label="Email (verification)"><Input type="email" value={form.email} onChange={set("email")} /></Field>
          <Field label="Phone (E.164)"><Input value={form.phone_e164} onChange={set("phone_e164")} placeholder="+1…" /></Field>
          <Button type="submit">Add</Button>
        </form>
        {(err || create.error) && <div className="mt-3">{err ? <p className="text-sm text-danger">{err}</p> : <ErrorState error={create.error} />}</div>}
      </CardContent></Card>
      {q.data!.length === 0 ? <EmptyState title="No contacts" /> : (
        <Card><Table>
          <thead><tr><Th>Name</Th><Th>Customer</Th><Th>Phone</Th><Th>Email</Th><Th /></tr></thead>
          <tbody>{q.data!.map((c) => (
            <tr key={c.id}>
              <Td className="font-medium">{c.first_name} {c.last_name}{c.is_vip && <Badge className="ml-2" tone="primary">VIP</Badge>}{!c.active && <Badge className="ml-2">inactive</Badge>}<div className="text-xs text-muted-foreground">{c.title}</div></Td>
              <Td>{c.customer_name}</Td>
              <Td className="font-mono text-xs">{c.phone_e164 ?? "—"}</Td>
              <Td className="text-sm">{c.email ?? <span className="text-warning">no verification channel</span>}</Td>
              <Td className="text-right"><Button variant="ghost" size="icon" aria-label="Delete contact" onClick={() => confirm(`Delete ${c.first_name} ${c.last_name}?`) && remove.mutate(c.id)}><Trash2 className="h-4 w-4" /></Button></Td>
            </tr>))}
          </tbody>
        </Table></Card>
      )}
    </>
  );
}

export function DevicesPage() {
  const q = useOrgQuery("/devices", z.array(Device));
  const alerts = useOrgQuery("/alerts", z.array(Alert));
  const customers = useOrgQuery("/customers", Named);
  const contacts = useOrgQuery("/contacts", z.array(Contact));
  const create = useOrgMutation("post", "/devices");
  const [form, setForm] = useState({ customer_id: "", hostname: "", os: "", assigned_contact_id: "", synthetic: true });
  const names = new Map((customers.data ?? []).map((c) => [c.id, c.name]));
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!form.customer_id || !form.hostname) return;
    await create.mutateAsync({ customer_id: form.customer_id, hostname: form.hostname, os: form.os || null, assigned_contact_id: form.assigned_contact_id || null, online: true, is_synthetic: form.synthetic, health: {} });
    setForm({ ...form, hostname: "", os: "" });
  };
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  return (
    <>
      <PageHeader title="Devices" description="Managed endpoints. In v0.1.0, device data comes from the demonstration RMM provider (synthetic) — external RMM integrations are read-only and pending verification." />
      {(alerts.data ?? []).length > 0 && (
        <Card className="mb-6"><CardHeader><CardTitle>Active monitoring alerts</CardTitle></CardHeader><CardContent>
          <ul className="flex flex-col gap-2 text-sm">{alerts.data!.map((a) => (
            <li key={a.id} className="flex items-center gap-2"><Badge tone={a.severity === "critical" ? "danger" : a.severity === "warning" ? "warning" : "neutral"}>{a.severity}</Badge>{a.title}<span className="text-xs text-muted-foreground">{names.get(a.customer_id)} · {formatDate(a.raised_at)}</span>{a.is_synthetic && <Badge>synthetic</Badge>}</li>))}
          </ul>
        </CardContent></Card>
      )}
      <Card className="mb-6"><CardHeader><CardTitle>Add device</CardTitle></CardHeader><CardContent>
        <form onSubmit={submit} className="grid items-end gap-4 sm:grid-cols-3 lg:grid-cols-6">
          <Field label="Customer"><Select value={form.customer_id} onChange={(e) => setForm({ ...form, customer_id: e.target.value })}><option value="">Select…</option>{(customers.data ?? []).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</Select></Field>
          <Field label="Hostname"><Input value={form.hostname} onChange={(e) => setForm({ ...form, hostname: e.target.value })} /></Field>
          <Field label="OS"><Input value={form.os} onChange={(e) => setForm({ ...form, os: e.target.value })} /></Field>
          <Field label="Assigned to"><Select value={form.assigned_contact_id} onChange={(e) => setForm({ ...form, assigned_contact_id: e.target.value })}><option value="">Shared</option>{(contacts.data ?? []).filter((c) => c.customer_id === form.customer_id).map((c) => <option key={c.id} value={c.id}>{c.first_name} {c.last_name}</option>)}</Select></Field>
          <Checkbox label="Synthetic (demo)" checked={form.synthetic} onChange={(e) => setForm({ ...form, synthetic: e.target.checked })} />
          <Button type="submit">Add</Button>
        </form>
      </CardContent></Card>
      {q.data!.length === 0 ? <EmptyState title="No devices" /> : (
        <Card><Table>
          <thead><tr><Th>Hostname</Th><Th>Customer</Th><Th>Type</Th><Th>OS</Th><Th>Status</Th><Th>Last seen</Th></tr></thead>
          <tbody>{q.data!.map((d) => (
            <tr key={d.id}>
              <Td className="font-mono">{d.hostname}{d.is_synthetic && <Badge className="ml-2">synthetic</Badge>}</Td>
              <Td>{names.get(d.customer_id) ?? "—"}</Td>
              <Td>{d.device_type}</Td>
              <Td className="text-sm">{d.os ?? "—"}</Td>
              <Td>{d.online ? <Badge tone="success">online</Badge> : <Badge tone="danger">offline</Badge>}</Td>
              <Td className="text-xs text-muted-foreground">{formatDate(d.last_seen_at)}</Td>
            </tr>))}
          </tbody>
        </Table></Card>
      )}
    </>
  );
}
