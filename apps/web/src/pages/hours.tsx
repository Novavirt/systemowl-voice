import { useState } from "react";
import { z } from "zod";
import { Plus, Trash2 } from "lucide-react";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { minutesToTime, timeToMinutes } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Field, Input } from "@/components/ui";
import { ErrorState, Loading, PageHeader } from "@/components/states";

const DAYS = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"] as const;
const Window = z.object({ day: z.enum(DAYS), start_minute: z.number(), end_minute: z.number() });
const Schedule = z.object({
  id: z.string(), name: z.string(), timezone: z.string(), windows: z.array(Window),
  holidays: z.array(z.object({ date: z.string(), name: z.string() })), closures: z.array(z.object({ starts_at: z.string(), ends_at: z.string(), reason: z.string() })),
});
type Schedule = z.infer<typeof Schedule>;
const Status = z.object({ open: z.boolean(), description: z.string() }).loose();

export function HoursPage() {
  const q = useOrgQuery("/schedules", z.array(Schedule));
  const create = useOrgMutation("post", "/schedules");
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  return (
    <>
      <PageHeader title="Business Hours" description="Schedules use IANA time zones and handle daylight saving time. Precedence: agent override → customer override → organization default."
        actions={<Button onClick={() => create.mutate({ name: `Schedule ${q.data!.length + 1}`, timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "America/New_York", windows: [], holidays: [], closures: [] })}><Plus className="h-4 w-4" /> New schedule</Button>} />
      <div className="grid gap-6">{q.data!.map((s) => <ScheduleCard key={s.id} schedule={s} />)}</div>
    </>
  );
}

function ScheduleCard({ schedule }: { schedule: Schedule }) {
  const [s, setS] = useState(schedule);
  const [err, setErr] = useState<string | null>(null);
  const status = useOrgQuery(`/schedules/${schedule.id}/status`, Status);
  const save = useOrgMutation("put", `/schedules/${schedule.id}`);
  const remove = useOrgMutation("del", `/schedules/${schedule.id}`);
  const [holiday, setHoliday] = useState({ date: "", name: "" });

  const setWindow = (i: number, key: "start_minute" | "end_minute", v: string) => {
    const m = timeToMinutes(v);
    if (m == null) return;
    setS({ ...s, windows: s.windows.map((w, j) => (j === i ? { ...w, [key]: m } : w)) });
  };
  const submit = async () => {
    setErr(null);
    if (s.windows.some((w) => w.end_minute <= w.start_minute)) return setErr("Each window must end after it starts.");
    try { await save.mutateAsync({ name: s.name, timezone: s.timezone, windows: s.windows, holidays: s.holidays, closures: s.closures }); } catch (e) { setErr(e instanceof Error ? e.message : "Save failed"); }
  };

  return (
    <Card>
      <CardHeader className="flex-row flex-wrap items-start justify-between gap-3">
        <div>
          <CardTitle>{s.name}</CardTitle>
          <CardDescription>{status.data?.description}</CardDescription>
        </div>
        {status.data && (status.data.open ? <Badge tone="success">Open now</Badge> : <Badge>Closed now</Badge>)}
      </CardHeader>
      <CardContent className="grid gap-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Name"><Input value={s.name} onChange={(e) => setS({ ...s, name: e.target.value })} /></Field>
          <Field label="Time zone (IANA)"><Input value={s.timezone} onChange={(e) => setS({ ...s, timezone: e.target.value })} /></Field>
        </div>
        <div className="grid gap-2">
          {DAYS.map((d) => {
            const items = s.windows.map((w, i) => ({ w, i })).filter((x) => x.w.day === d);
            return (
              <div key={d} className="flex flex-wrap items-center gap-2 text-sm">
                <span className="w-24 capitalize">{d}</span>
                {items.length === 0 && <span className="text-muted-foreground">Closed</span>}
                {items.map(({ w, i }) => (
                  <span key={i} className="flex items-center gap-1 rounded-md border px-2 py-1">
                    <input aria-label={`${d} start`} className="w-14 bg-transparent" defaultValue={minutesToTime(w.start_minute)} onBlur={(e) => setWindow(i, "start_minute", e.target.value)} />–
                    <input aria-label={`${d} end`} className="w-14 bg-transparent" defaultValue={w.end_minute === 1440 ? "24:00" : minutesToTime(w.end_minute)} onBlur={(e) => setWindow(i, "end_minute", e.target.value)} />
                    <button aria-label="Remove window" onClick={() => setS({ ...s, windows: s.windows.filter((_, j) => j !== i) })}><Trash2 className="h-3 w-3" /></button>
                  </span>
                ))}
                <Button size="sm" variant="ghost" onClick={() => setS({ ...s, windows: [...s.windows, { day: d, start_minute: 480, end_minute: 1020 }] })}>+ window</Button>
              </div>
            );
          })}
        </div>
        <div>
          <div className="mb-2 text-sm font-medium">Holidays</div>
          <div className="flex flex-wrap gap-2">
            {s.holidays.map((h, i) => <Badge key={i}>{h.date} · {h.name} <button className="ml-1" aria-label="Remove holiday" onClick={() => setS({ ...s, holidays: s.holidays.filter((_, j) => j !== i) })}>×</button></Badge>)}
          </div>
          <div className="mt-2 flex gap-2">
            <Input type="date" className="w-44" value={holiday.date} onChange={(e) => setHoliday({ ...holiday, date: e.target.value })} />
            <Input placeholder="Holiday name" className="w-56" value={holiday.name} onChange={(e) => setHoliday({ ...holiday, name: e.target.value })} />
            <Button size="sm" variant="outline" onClick={() => { if (holiday.date && holiday.name) { setS({ ...s, holidays: [...s.holidays, holiday] }); setHoliday({ date: "", name: "" }); } }}>Add</Button>
          </div>
        </div>
        {err && <p className="text-sm text-danger">{err}</p>}
        {(save.error || remove.error) && <ErrorState error={save.error ?? remove.error} />}
        <div className="flex gap-2">
          <Button onClick={submit} disabled={save.isPending}>Save schedule</Button>
          <Button variant="ghost" onClick={() => confirm("Delete this schedule?") && remove.mutate({})}>Delete</Button>
        </div>
      </CardContent>
    </Card>
  );
}
