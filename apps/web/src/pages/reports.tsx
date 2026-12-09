import { useState } from "react";
import { z } from "zod";
import { useOrgQuery } from "@/lib/hooks";
import { formatDate, formatUsd } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Input, Table, Td, Th } from "@/components/ui";
import { ErrorState, Loading, PageHeader } from "@/components/states";

const Summary = z.object({
  rows: z.array(z.object({ metric: z.string(), provider: z.string(), model: z.string(), quantity: z.number(), estimated_cost_usd: z.number().nullable() })),
  estimated_total_usd: z.number(),
  note: z.string(),
});
const Daily = z.array(z.object({ day: z.string(), calls: z.number(), ai_tokens: z.number(), estimated_cost_usd: z.number() }));

export function UsagePage() {
  const s = useOrgQuery("/usage", Summary);
  const d = useOrgQuery("/usage/daily?days=30", Daily);
  if (s.isLoading || d.isLoading) return <Loading />;
  if (s.error) return <ErrorState error={s.error} />;
  const max = Math.max(1, ...(d.data ?? []).map((x) => x.calls));
  return (
    <>
      <PageHeader title="Usage" description={s.data!.note} />
      <div className="grid gap-6 lg:grid-cols-3">
        <Card className="lg:col-span-2">
          <CardHeader><CardTitle>Calls per day (30 days)</CardTitle></CardHeader>
          <CardContent>
            <div className="flex h-40 items-end gap-1" role="img" aria-label="Calls per day bar chart">
              {(d.data ?? []).map((x) => (
                <div key={x.day} className="group relative flex-1">
                  <div className="rounded-t bg-primary/70 hover:bg-primary" style={{ height: `${(x.calls / max) * 100}%`, minHeight: x.calls ? 4 : 1 }} />
                  <div className="pointer-events-none absolute bottom-full left-1/2 mb-1 hidden -translate-x-1/2 whitespace-nowrap rounded bg-foreground px-2 py-1 text-xs text-background group-hover:block">{x.day}: {x.calls} calls · {formatUsd(x.estimated_cost_usd)}</div>
                </div>
              ))}
            </div>
          </CardContent>
        </Card>
        <Card>
          <CardHeader><CardTitle>Estimated cost (30 days)</CardTitle><CardDescription>Based on configured pricing; not an invoice.</CardDescription></CardHeader>
          <CardContent><div className="text-3xl font-semibold tabular-nums">{formatUsd(s.data!.estimated_total_usd)}</div></CardContent>
        </Card>
      </div>
      <Card className="mt-6">
        <Table>
          <thead><tr><Th>Metric</Th><Th>Provider</Th><Th>Model</Th><Th className="text-right">Quantity</Th><Th className="text-right">Estimated cost</Th></tr></thead>
          <tbody>{s.data!.rows.map((r, i) => (
            <tr key={i}><Td>{r.metric.replaceAll("_", " ")}</Td><Td>{r.provider}</Td><Td className="font-mono text-xs">{r.model || "—"}</Td><Td className="text-right tabular-nums">{r.quantity.toLocaleString()}</Td><Td className="text-right tabular-nums">{formatUsd(r.estimated_cost_usd)}</Td></tr>))}
            {s.data!.rows.length === 0 && <tr><Td colSpan={5} className="text-center text-muted-foreground">No usage recorded yet.</Td></tr>}
          </tbody>
        </Table>
      </Card>
    </>
  );
}

const AuditRow = z.object({ id: z.string(), actor_kind: z.string(), actor_email: z.string().nullable(), action: z.string(), target_type: z.string().nullable(), target_id: z.string().nullable(), metadata: z.unknown(), ip: z.string().nullable(), created_at: z.string() });

export function AuditPage() {
  const [action, setAction] = useState("");
  const [before, setBefore] = useState<string | null>(null);
  const q = useOrgQuery(`/audit-logs?limit=100${action ? `&action=${encodeURIComponent(action)}` : ""}${before ? `&before=${encodeURIComponent(before)}` : ""}`, z.array(AuditRow));
  return (
    <>
      <PageHeader title="Audit Logs" description="Administrative actions, transcript access, and platform administrator access are recorded here."
        actions={<Input placeholder="Filter by action prefix (e.g. agent.)" value={action} onChange={(e) => { setAction(e.target.value); setBefore(null); }} className="w-72" />} />
      {q.isLoading ? <Loading /> : q.error ? <ErrorState error={q.error} /> : (
        <Card>
          <Table>
            <thead><tr><Th>When</Th><Th>Actor</Th><Th>Action</Th><Th>Target</Th><Th>IP</Th></tr></thead>
            <tbody>{q.data!.map((a) => (
              <tr key={a.id}>
                <Td className="whitespace-nowrap text-xs">{formatDate(a.created_at)}</Td>
                <Td className="text-sm">{a.actor_email ?? a.actor_kind}{a.actor_kind === "platform_admin" && <Badge className="ml-2" tone="danger">platform</Badge>}</Td>
                <Td className="font-mono text-xs">{a.action}</Td>
                <Td className="text-xs text-muted-foreground">{a.target_type} {a.target_id?.slice(0, 13)}</Td>
                <Td className="font-mono text-xs">{a.ip ?? "—"}</Td>
              </tr>))}
            </tbody>
          </Table>
          {q.data!.length === 100 && <div className="p-3 text-center"><Button variant="outline" size="sm" onClick={() => setBefore(q.data![q.data!.length - 1]!.created_at)}>Older entries</Button></div>}
        </Card>
      )}
    </>
  );
}
