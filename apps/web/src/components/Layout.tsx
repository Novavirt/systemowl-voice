import { NavLink, Outlet, useNavigate } from "react-router";
import {
  Activity, BookOpen, Bot, Building2, Clock, Cpu, FileClock, Gauge, LogOut, Moon, Phone, PhoneCall, Plug, Settings, ShieldAlert, Sun, Ticket, Users,
} from "lucide-react";
import { useState } from "react";
import { api } from "@/lib/api";
import { useSession } from "@/lib/session";
import { applyTheme } from "@/lib/theme";
import { Button, Select } from "@/components/ui";
import { cn } from "@/lib/utils";

const NAV = [
  { to: "/", label: "Dashboard", icon: Gauge, end: true },
  { to: "/agents", label: "Voice Agents", icon: Bot },
  { to: "/numbers", label: "Phone Numbers", icon: Phone },
  { to: "/calls", label: "Calls", icon: PhoneCall },
  { to: "/tickets", label: "Tickets", icon: Ticket },
  { to: "/customers", label: "Customers", icon: Building2 },
  { to: "/contacts", label: "Contacts", icon: Users },
  { to: "/devices", label: "Devices", icon: Cpu },
  { to: "/knowledge", label: "Knowledge Base", icon: BookOpen },
  { to: "/integrations", label: "Integrations", icon: Plug },
  { to: "/hours", label: "Business Hours", icon: Clock },
  { to: "/escalation", label: "Escalation Policies", icon: ShieldAlert },
  { to: "/usage", label: "Usage", icon: Activity },
  { to: "/audit", label: "Audit Logs", icon: FileClock },
  { to: "/settings", label: "Settings", icon: Settings },
];

export function Layout() {
  const { me, orgId, setOrgId, setMe } = useSession();
  const nav = useNavigate();
  const [dark, setDark] = useState(() => document.documentElement.classList.contains("dark"));
  const [open, setOpen] = useState(false);

  const logout = async () => {
    await api.post("/auth/logout").catch(() => undefined);
    setMe(null);
    nav("/login");
  };
  const toggleTheme = () => {
    const next = dark ? "light" : "dark";
    applyTheme(next);
    setDark(!dark);
  };

  return (
    <div className="flex min-h-full">
      <aside className={cn("fixed inset-y-0 left-0 z-30 flex w-64 flex-col border-r bg-card transition-transform md:static md:translate-x-0", open ? "translate-x-0" : "-translate-x-full")}>
        <div className="flex items-center gap-2 px-5 py-4">
          <img src="/owl.svg" alt="" className="h-8 w-8" />
          <div>
            <div className="text-sm font-semibold leading-tight">SystemOwl Voice</div>
            <div className="text-[11px] text-muted-foreground">Connected IT support</div>
          </div>
        </div>
        {me && me.memberships.length > 0 && (
          <div className="px-4 pb-3">
            <Select aria-label="Organization" value={orgId ?? ""} onChange={(e) => setOrgId(e.target.value)}>
              {me.memberships.map((m) => (
                <option key={m.organization_id} value={m.organization_id}>{m.organization_name}</option>
              ))}
            </Select>
          </div>
        )}
        <nav className="flex-1 overflow-y-auto px-2 pb-4">
          {NAV.map(({ to, label, icon: Icon, end }) => (
            <NavLink
              key={to}
              to={to}
              end={end}
              onClick={() => setOpen(false)}
              className={({ isActive }) => cn("mb-0.5 flex items-center gap-3 rounded-md px-3 py-2 text-sm", isActive ? "bg-primary/12 font-medium text-primary" : "text-muted-foreground hover:bg-muted hover:text-foreground")}
            >
              <Icon className="h-4 w-4" /> {label}
            </NavLink>
          ))}
        </nav>
        <div className="border-t p-3">
          <div className="mb-2 truncate px-2 text-xs text-muted-foreground">{me?.email}</div>
          <div className="flex gap-1">
            <Button variant="ghost" size="sm" onClick={toggleTheme} aria-label="Toggle theme">{dark ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}</Button>
            <Button variant="ghost" size="sm" onClick={logout}><LogOut className="h-4 w-4" /> Sign out</Button>
          </div>
        </div>
      </aside>
      {open && <button className="fixed inset-0 z-20 bg-black/30 md:hidden" aria-label="Close menu" onClick={() => setOpen(false)} />}
      <main className="min-w-0 flex-1">
        <div className="flex items-center gap-2 border-b px-4 py-3 md:hidden">
          <Button variant="outline" size="sm" onClick={() => setOpen(true)}>Menu</Button>
          <span className="text-sm font-semibold">SystemOwl Voice</span>
        </div>
        {me && !me.email_verified && (
          <div className="border-b bg-warning/15 px-6 py-2 text-sm">
            Please verify your email address. <ResendLink />
          </div>
        )}
        <div className="mx-auto max-w-7xl p-6">
          <Outlet />
        </div>
      </main>
    </div>
  );
}

function ResendLink() {
  const [sent, setSent] = useState(false);
  return sent ? <span className="text-muted-foreground">Verification email sent.</span> : (
    <button className="font-medium text-primary underline" onClick={() => api.post("/auth/resend-verification").then(() => setSent(true)).catch(() => setSent(true))}>Resend email</button>
  );
}
