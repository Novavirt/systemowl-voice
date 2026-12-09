import { Link } from "react-router";
import { PhoneCall, PhoneForwarded, PhoneOff, Timer, Ticket, CheckCircle2, DollarSign, PhoneIncoming } from "lucide-react";
import { Dashboard } from "@/lib/api";
import { useOrgQuery } from "@/lib/hooks";
import { formatDate, formatDuration, formatUsd } from "@/lib/utils";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui";
import { EmptyState, ErrorState, Loading, PageHeader } from "@/components/states";

function Metric({ label, value, icon: Icon, hint }: { label: string; value: string | number; icon: typeof PhoneCall; hint?: string }) {
  return (
    <Card>
      <CardContent className="flex items-start justify-between p-5">
        <div>
          <div className="text-xs font-medium uppercase tracking-wide text-muted-foreground">{label}</div>
          <div className="mt-2 text-2xl font-semibold tabular-nums">{value}</div>
          {hint && <div className="mt-1 text-xs text-muted-foreground">{hint}</div>}
        </div>
        <Icon className="h-5 w-5 text-primary" />
      </CardContent>
    </Card>
  );
}

export function DashboardPage() {
  const q = useOrgQuery("/dashboard", Dashboard);
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  const d = q.data!;
  return (
    <>
      <PageHeader title="Dashboard" description="Today's activity across your voice agents." />
      <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
        <Metric label="Calls today" value={d.calls_today} icon={PhoneCall} />
        <Metric label="Average duration" value={formatDuration(d.average_duration_seconds)} icon={Timer} />
        <Metric label="Tickets created" value={d.tickets_created_today} icon={Ticket} />
        <Metric label="Calls escalated" value={d.calls_escalated_today} icon={PhoneForwarded} />
        <Metric label="Completed without transfer" value={d.calls_completed_without_transfer_today} icon={CheckCircle2} hint="Not the same as resolved" />
        <Metric label="Failed or rejected" value={d.failed_calls_today} icon={PhoneOff} />
        <Metric label="Active calls" value={d.active_calls} icon={PhoneIncoming} hint={`${d.open_callbacks} open callback requests`} />
        <Metric label="Estimated cost today" value={formatUsd(d.estimated_cost_today_usd)} icon={DollarSign} hint={`${formatUsd(d.estimated_cost_30d_usd)} over 30 days (estimate)`} />
      </div>
      <Card className="mt-6">
        <CardHeader><CardTitle>Recent activity</CardTitle></CardHeader>
        <CardContent>
          {d.recent_activity.length === 0 ? (
            <EmptyState title="No activity yet" description={<>Assign a published agent to a <Link className="text-primary" to="/numbers">phone number</Link> and place a test call.</>} />
          ) : (
            <ul className="divide-y">
              {d.recent_activity.map((a, i) => (
                <li key={i} className="flex items-center justify-between gap-4 py-2.5 text-sm">
                  <Link className="hover:text-primary" to={a.kind === "call" ? `/calls/${a.ref_id}` : a.kind === "ticket" ? `/tickets/${a.ref_id}` : "/tickets"}>{a.title}</Link>
                  <span className="shrink-0 text-xs text-muted-foreground">{formatDate(a.at)}</span>
                </li>
              ))}
            </ul>
          )}
        </CardContent>
      </Card>
    </>
  );
}
