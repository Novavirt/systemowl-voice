import { useState, type FormEvent } from "react";
import { Link, useParams } from "react-router";
import { z } from "zod";
import { Ticket } from "@/lib/api";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { formatDate } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Checkbox, Field, Select, Table, Td, Textarea, Th } from "@/components/ui";
import { EmptyState, ErrorState, Loading, PageHeader, StatusBadgeTone } from "@/components/states";

const STATUSES = ["new", "open", "in_progress", "waiting_on_customer", "resolved", "closed"];
const Callback = z.object({ id: z.string(), customer_name: z.string().nullable(), contact_name: z.string().nullable(), phone: z.string(), reason: z.string(), priority: z.string(), status: z.string(), created_at: z.string(), call_session_id: z.string().nullable() });

export function TicketsPage() {
  const [status, setStatus] = useState("");
  const q = useOrgQuery(`/tickets${status ? `?status=${status}` : ""}`, z.array(Ticket));
  const cbs = useOrgQuery("/callbacks?status=open", z.array(Callback));
  const setCb = useOrgMutation<{ id: string; status: string }>("patch", (v) => `/callbacks/${v.id}`);
  return (
    <>
      <PageHeader title="Tickets" description="Local ticketing. Tickets created by the AI agent are linked to the originating call."
        actions={<Select value={status} onChange={(e) => setStatus(e.target.value)} aria-label="Filter by status"><option value="">All statuses</option>{STATUSES.map((s) => <option key={s} value={s}>{s.replaceAll("_", " ")}</option>)}</Select>} />
      {(cbs.data ?? []).length > 0 && (
        <Card className="mb-6 border-warning/50">
          <CardHeader><CardTitle>Open callback requests</CardTitle></CardHeader>
          <CardContent>
            <Table>
              <thead><tr><Th>Requested</Th><Th>Caller</Th><Th>Reason</Th><Th>Priority</Th><Th /></tr></thead>
              <tbody>{cbs.data!.map((c) => (
                <tr key={c.id}>
                  <Td>{formatDate(c.created_at)}</Td>
                  <Td><div className="font-mono text-xs">{c.phone}</div><div className="text-xs text-muted-foreground">{c.contact_name ?? c.customer_name ?? "Unknown"}</div></Td>
                  <Td>{c.reason}</Td>
                  <Td><Badge tone={c.priority === "high" ? "danger" : "neutral"}>{c.priority}</Badge></Td>
                  <Td className="text-right"><Button size="sm" variant="outline" onClick={() => setCb.mutate({ id: c.id, status: "completed" })}>Mark done</Button></Td>
                </tr>))}
              </tbody>
            </Table>
          </CardContent>
        </Card>
      )}
      {q.isLoading ? <Loading /> : q.error ? <ErrorState error={q.error} /> : q.data!.length === 0 ? <EmptyState title="No tickets" /> : (
        <Card>
          <Table>
            <thead><tr><Th>Ref</Th><Th>Subject</Th><Th>Requester</Th><Th>Priority</Th><Th>Status</Th><Th>Updated</Th></tr></thead>
            <tbody>
              {q.data!.map((t) => (
                <tr key={t.id} className="hover:bg-muted/50">
                  <Td className="font-mono"><Link className="hover:text-primary" to={`/tickets/${t.id}`}>{t.reference}</Link></Td>
                  <Td>{t.subject}{t.restricted_intake && <Badge className="ml-2" tone="warning">unverified intake</Badge>}</Td>
                  <Td className="text-sm">{t.contact_name ?? "—"}<div className="text-xs text-muted-foreground">{t.customer_name ?? "No customer"}</div></Td>
                  <Td><Badge tone={StatusBadgeTone(t.priority)}>{t.priority}</Badge></Td>
                  <Td><Badge tone={StatusBadgeTone(t.status)}>{t.status.replaceAll("_", " ")}</Badge></Td>
                  <Td className="text-xs text-muted-foreground">{formatDate(t.updated_at)}</Td>
                </tr>
              ))}
            </tbody>
          </Table>
        </Card>
      )}
    </>
  );
}

const TicketDetail = z.object({
  ticket: Ticket,
  notes: z.array(z.object({ id: z.string(), author_kind: z.string(), author_name: z.string().nullable(), body: z.string(), is_public: z.boolean(), created_at: z.string() })),
});

export function TicketDetailPage() {
  const { id } = useParams();
  const q = useOrgQuery(`/tickets/${id}`, TicketDetail);
  const update = useOrgMutation("patch", `/tickets/${id}`);
  const addNote = useOrgMutation("post", `/tickets/${id}/notes`);
  const [note, setNote] = useState("");
  const [pub, setPub] = useState(true);
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  const { ticket: t, notes } = q.data!;
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!note.trim()) return;
    await addNote.mutateAsync({ body: note, is_public: pub });
    setNote("");
  };
  return (
    <>
      <PageHeader title={`${t.reference} · ${t.subject}`} description={`${t.customer_name ?? "No customer"} · created ${formatDate(t.created_at)} via ${t.source}`} />
      <div className="grid gap-6 lg:grid-cols-3">
        <div className="flex flex-col gap-6 lg:col-span-2">
          <Card>
            <CardHeader><CardTitle>Description</CardTitle></CardHeader>
            <CardContent><pre className="whitespace-pre-wrap font-sans text-sm">{t.description}</pre></CardContent>
          </Card>
          <Card>
            <CardHeader><CardTitle>Notes</CardTitle></CardHeader>
            <CardContent className="flex flex-col gap-3">
              {notes.map((n) => (
                <div key={n.id} className="rounded-md border p-3 text-sm">
                  <div className="mb-1 flex gap-2 text-xs text-muted-foreground">
                    <span>{n.author_name ?? n.author_kind.replace("_", " ")}</span><span>·</span><span>{formatDate(n.created_at)}</span>
                    {!n.is_public && <Badge>internal</Badge>}
                  </div>
                  <pre className="whitespace-pre-wrap font-sans">{n.body}</pre>
                </div>
              ))}
              <form onSubmit={submit} className="flex flex-col gap-2">
                <Textarea placeholder="Add a note…" value={note} onChange={(e) => setNote(e.target.value)} />
                <div className="flex items-center justify-between">
                  <Checkbox label="Visible to caller (the voice agent can read public notes)" checked={pub} onChange={(e) => setPub(e.target.checked)} />
                  <Button type="submit" disabled={addNote.isPending}>Add note</Button>
                </div>
              </form>
            </CardContent>
          </Card>
        </div>
        <Card>
          <CardHeader><CardTitle>Properties</CardTitle></CardHeader>
          <CardContent className="grid gap-4">
            <Field label="Status">
              <Select value={t.status} onChange={(e) => update.mutate({ status: e.target.value })}>{STATUSES.map((s) => <option key={s} value={s}>{s.replaceAll("_", " ")}</option>)}</Select>
            </Field>
            <Field label="Priority">
              <Select value={t.priority} onChange={(e) => update.mutate({ priority: e.target.value })}>{["low", "medium", "high", "critical"].map((s) => <option key={s}>{s}</option>)}</Select>
            </Field>
            <div className="text-sm"><span className="text-muted-foreground">Requester: </span>{t.contact_name ?? (t.restricted_intake ? "Unverified caller (intake)" : "—")}</div>
            {t.source_call_id && <Link className="text-sm text-primary" to={`/calls/${t.source_call_id}`}>View originating call →</Link>}
          </CardContent>
        </Card>
      </div>
    </>
  );
}
