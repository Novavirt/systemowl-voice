import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { z } from "zod";
import { api, ApiError, Me } from "@/lib/api";
import { useSession } from "@/lib/session";
import { Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Field, Input, Select } from "@/components/ui";
import { ErrorState } from "@/components/states";

function AuthShell({ title, description, children, footer }: { title: string; description?: string; children: ReactNode; footer?: ReactNode }) {
  return (
    <div className="flex min-h-full items-center justify-center bg-[radial-gradient(ellipse_at_top,var(--muted),transparent_60%)] p-6">
      <div className="w-full max-w-md">
        <div className="mb-6 flex items-center justify-center gap-3">
          <img src="/owl.svg" alt="" className="h-10 w-10" />
          <div>
            <div className="text-lg font-semibold">SystemOwl Voice</div>
            <div className="text-xs text-muted-foreground">Intelligent conversations. Connected IT support.</div>
          </div>
        </div>
        <Card>
          <CardHeader>
            <CardTitle>{title}</CardTitle>
            {description && <CardDescription>{description}</CardDescription>}
          </CardHeader>
          <CardContent>{children}</CardContent>
        </Card>
        {footer && <div className="mt-4 text-center text-sm text-muted-foreground">{footer}</div>}
      </div>
    </div>
  );
}

const LoginSchema = z.object({ email: z.email("Enter a valid email."), password: z.string().min(1, "Enter your password.") });

export function LoginPage() {
  const { setMe, me } = useSession();
  const nav = useNavigate();
  const [form, setForm] = useState({ email: "", password: "" });
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => { if (me) nav("/"); }, [me, nav]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const parsed = LoginSchema.safeParse(form);
    if (!parsed.success) return setError(new ApiError(400, "validation", parsed.error.issues[0]?.message ?? "Invalid input"));
    setBusy(true);
    setError(null);
    try {
      setMe(await api.post("/auth/login", parsed.data, Me));
      nav("/");
    } catch (err) {
      setError(err);
    } finally {
      setBusy(false);
    }
  };

  return (
    <AuthShell title="Sign in" footer={<>New to SystemOwl Voice? <Link className="text-primary" to="/register">Create an organization</Link></>}>
      <form onSubmit={submit} className="flex flex-col gap-4">
        {error ? <ErrorState error={error} /> : null}
        <Field label="Email"><Input type="email" autoComplete="email" value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} required /></Field>
        <Field label="Password"><Input type="password" autoComplete="current-password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} required /></Field>
        <Button type="submit" disabled={busy}>{busy ? "Signing in…" : "Sign in"}</Button>
        <Link to="/forgot-password" className="text-center text-sm text-primary">Forgot your password?</Link>
      </form>
    </AuthShell>
  );
}

const RegisterSchema = z.object({
  display_name: z.string().trim().min(1, "Your name is required."),
  email: z.email("Enter a valid email."),
  password: z.string().min(12, "Use at least 12 characters."),
  organization_name: z.string().trim().min(2, "Organization name is required."),
  organization_kind: z.enum(["msp", "internal_it"]),
  timezone: z.string().min(1),
});

export function RegisterPage() {
  const { setMe } = useSession();
  const nav = useNavigate();
  const [form, setForm] = useState({
    display_name: "", email: "", password: "", organization_name: "", organization_kind: "msp",
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "America/New_York",
  });
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const set = (k: keyof typeof form) => (e: { target: { value: string } }) => setForm({ ...form, [k]: e.target.value });

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const parsed = RegisterSchema.safeParse(form);
    if (!parsed.success) return setError(new ApiError(400, "validation", parsed.error.issues[0]?.message ?? "Invalid input"));
    setBusy(true);
    setError(null);
    try {
      setMe(await api.post("/auth/register", parsed.data, Me));
      nav("/");
    } catch (err) {
      setError(err);
    } finally {
      setBusy(false);
    }
  };

  return (
    <AuthShell title="Create your organization" description="Set up SystemOwl Voice for your MSP or internal IT department." footer={<>Already have an account? <Link className="text-primary" to="/login">Sign in</Link></>}>
      <form onSubmit={submit} className="flex flex-col gap-4">
        {error ? <ErrorState error={error} /> : null}
        <Field label="Your name"><Input value={form.display_name} onChange={set("display_name")} autoComplete="name" /></Field>
        <Field label="Work email"><Input type="email" value={form.email} onChange={set("email")} autoComplete="email" /></Field>
        <Field label="Password" hint="At least 12 characters. A passphrase works well."><Input type="password" value={form.password} onChange={set("password")} autoComplete="new-password" /></Field>
        <Field label="Organization name"><Input value={form.organization_name} onChange={set("organization_name")} /></Field>
        <Field label="Organization type">
          <Select value={form.organization_kind} onChange={set("organization_kind")}>
            <option value="msp">Managed service provider (serves customer organizations)</option>
            <option value="internal_it">Internal IT department</option>
          </Select>
        </Field>
        <Field label="Time zone" hint="Used for default business hours."><Input value={form.timezone} onChange={set("timezone")} /></Field>
        <Button type="submit" disabled={busy}>{busy ? "Creating…" : "Create organization"}</Button>
      </form>
    </AuthShell>
  );
}

export function ForgotPasswordPage() {
  const [email, setEmail] = useState("");
  const [sent, setSent] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    await api.post("/auth/password-reset/request", { email }).catch(() => undefined);
    setSent(true);
  };
  return (
    <AuthShell title="Reset your password" footer={<Link className="text-primary" to="/login">Back to sign in</Link>}>
      {sent ? <p className="text-sm">If an account exists for that address, we've emailed a reset link. It expires in 30 minutes.</p> : (
        <form onSubmit={submit} className="flex flex-col gap-4">
          <Field label="Email"><Input type="email" value={email} onChange={(e) => setEmail(e.target.value)} required /></Field>
          <Button type="submit">Send reset link</Button>
        </form>
      )}
    </AuthShell>
  );
}

export function ResetPasswordPage() {
  const [params] = useSearchParams();
  const [password, setPassword] = useState("");
  const [done, setDone] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    try {
      await api.post("/auth/password-reset/confirm", { token: params.get("token") ?? "", password });
      setDone(true);
    } catch (err) {
      setError(err);
    }
  };
  return (
    <AuthShell title="Choose a new password" footer={<Link className="text-primary" to="/login">Back to sign in</Link>}>
      {done ? <p className="text-sm">Your password has been changed and other sessions were signed out. You can now sign in.</p> : (
        <form onSubmit={submit} className="flex flex-col gap-4">
          {error ? <ErrorState error={error} /> : null}
          <Field label="New password" hint="At least 12 characters."><Input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" /></Field>
          <Button type="submit">Set password</Button>
        </form>
      )}
    </AuthShell>
  );
}

function useTokenAction(path: string) {
  const [params] = useSearchParams();
  const [state, setState] = useState<"pending" | "ok" | "error">("pending");
  const [error, setError] = useState<unknown>(null);
  const [data, setData] = useState<unknown>(null);
  const ran = useRef(false);
  useEffect(() => {
    if (ran.current) return;
    ran.current = true;
    api.post(path, { token: params.get("token") ?? "" })
      .then((d) => { setData(d); setState("ok"); })
      .catch((e) => { setError(e); setState("error"); });
  }, [params, path]);
  return { state, error, data };
}

export function VerifyEmailPage() {
  const { state, error } = useTokenAction("/auth/verify-email");
  return (
    <AuthShell title="Email verification" footer={<Link className="text-primary" to="/">Continue</Link>}>
      {state === "pending" && <p className="text-sm">Verifying…</p>}
      {state === "ok" && <p className="text-sm">Your email address is verified.</p>}
      {state === "error" && <ErrorState error={error} />}
    </AuthShell>
  );
}

export function AcceptInvitationPage() {
  const { me, loading, refresh } = useSession();
  const [params] = useSearchParams();
  if (loading) return null;
  if (!me) {
    return (
      <AuthShell title="Accept invitation" description="Sign in or create an account with the invited email address, then open the invitation link again.">
        <div className="flex gap-2">
          <Button asChild><Link to={`/login`}>Sign in</Link></Button>
          <Button asChild variant="outline"><Link to="/register">Create account</Link></Button>
        </div>
        <p className="mt-3 text-xs text-muted-foreground">Keep this link: {window.location.pathname}?token={params.get("token")?.slice(0, 6)}…</p>
      </AuthShell>
    );
  }
  return <AcceptInner onDone={refresh} />;
}

function AcceptInner({ onDone }: { onDone: () => Promise<void> }) {
  const { state, error } = useTokenAction("/invitations/accept");
  useEffect(() => { if (state === "ok") void onDone(); }, [state, onDone]);
  return (
    <AuthShell title="Accept invitation" footer={<Link className="text-primary" to="/">Go to dashboard</Link>}>
      {state === "pending" && <p className="text-sm">Joining organization…</p>}
      {state === "ok" && <p className="text-sm">You've joined the organization.</p>}
      {state === "error" && <ErrorState error={error} />}
    </AuthShell>
  );
}
