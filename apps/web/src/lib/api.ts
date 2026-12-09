import { z } from "zod";

/** Error returned by the API ({error, message}). */
export class ApiError extends Error {
  constructor(public status: number, public code: string, message: string) {
    super(message);
  }
}

let csrfToken: string | null = null;
export const setCsrf = (t: string | null) => { csrfToken = t; };

async function request<T>(method: string, path: string, body?: unknown, schema?: z.ZodType<T>): Promise<T> {
  const headers: Record<string, string> = { Accept: "application/json" };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (method !== "GET" && csrfToken) headers["X-CSRF-Token"] = csrfToken;
  const res = await fetch(`/api${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: "same-origin",
  });
  const text = await res.text();
  const data: unknown = text ? JSON.parse(text) : null;
  if (!res.ok) {
    const d = (data ?? {}) as { error?: string; message?: string };
    throw new ApiError(res.status, d.error ?? "error", d.message ?? res.statusText);
  }
  return schema ? schema.parse(data) : (data as T);
}

export const api = {
  get: <T>(path: string, schema?: z.ZodType<T>) => request<T>("GET", path, undefined, schema),
  post: <T>(path: string, body?: unknown, schema?: z.ZodType<T>) => request<T>("POST", path, body ?? {}, schema),
  put: <T>(path: string, body: unknown, schema?: z.ZodType<T>) => request<T>("PUT", path, body, schema),
  patch: <T>(path: string, body: unknown, schema?: z.ZodType<T>) => request<T>("PATCH", path, body, schema),
  del: <T>(path: string) => request<T>("DELETE", path),
};

// ---- Schemas for core responses (validated at runtime) ----

export const Membership = z.object({
  organization_id: z.string(),
  organization_name: z.string(),
  organization_kind: z.string(),
  role: z.string(),
});
export type Membership = z.infer<typeof Membership>;

export const Me = z.object({
  user_id: z.string(),
  email: z.string(),
  display_name: z.string(),
  email_verified: z.boolean(),
  is_platform_admin: z.boolean(),
  csrf_token: z.string(),
  memberships: z.array(Membership),
});
export type Me = z.infer<typeof Me>;

export const Dashboard = z.object({
  calls_today: z.number(),
  average_duration_seconds: z.number().nullable(),
  tickets_created_today: z.number(),
  calls_escalated_today: z.number(),
  calls_completed_without_transfer_today: z.number(),
  failed_calls_today: z.number(),
  active_calls: z.number(),
  open_callbacks: z.number(),
  estimated_cost_today_usd: z.number(),
  estimated_cost_30d_usd: z.number(),
  recent_activity: z.array(z.object({ kind: z.string(), title: z.string(), ref_id: z.string().nullable(), at: z.string() })),
});
export type Dashboard = z.infer<typeof Dashboard>;

export const AgentSettings = z.object({
  greeting: z.string(),
  persona: z.string(),
  instructions: z.string(),
  language: z.string(),
  voice: z.string().nullable(),
  tts_provider: z.string().nullable(),
  ai_provider: z.string(),
  model: z.string(),
  allowed_tools: z.array(z.string()),
  max_call_seconds: z.number(),
  max_conversation_tokens: z.number(),
  max_output_tokens_per_turn: z.number(),
  auto_create_intake_tickets: z.boolean(),
  verification_required: z.string(),
  effort: z.string().nullable(),
  schedule_id: z.string().nullable(),
  escalation_policy_id: z.string().nullable(),
  knowledge_base_ids: z.array(z.string()),
});
export type AgentSettings = z.infer<typeof AgentSettings>;

export const Agent = z.object({
  id: z.string(),
  name: z.string(),
  description: z.string(),
  enabled: z.boolean(),
  draft_config: AgentSettings,
  published_version_id: z.string().nullable(),
  published_version: z.number().nullable(),
  published_at: z.string().nullable(),
  has_unpublished_changes: z.boolean(),
  updated_at: z.string(),
});
export type Agent = z.infer<typeof Agent>;

export const CallRow = z.object({
  id: z.string(),
  provider_call_id: z.string(),
  from_number: z.string(),
  to_number: z.string(),
  agent_name: z.string().nullable(),
  customer_name: z.string().nullable(),
  contact_name: z.string().nullable(),
  status: z.string(),
  outcome: z.string().nullable(),
  verification_level: z.string(),
  started_at: z.string(),
  ended_at: z.string().nullable(),
  duration_seconds: z.number().nullable(),
  tickets: z.number(),
});
export type CallRow = z.infer<typeof CallRow>;

export const Ticket = z.object({
  id: z.string(),
  reference: z.string(),
  customer_id: z.string().nullable(),
  customer_name: z.string().nullable(),
  contact_id: z.string().nullable(),
  contact_name: z.string().nullable(),
  subject: z.string(),
  description: z.string(),
  status: z.string(),
  priority: z.string(),
  category: z.string().nullable(),
  source: z.string(),
  source_call_id: z.string().nullable(),
  restricted_intake: z.boolean(),
  created_at: z.string(),
  updated_at: z.string(),
  last_public_note: z.string().nullable(),
});
export type Ticket = z.infer<typeof Ticket>;

/** Permissions granted per role (mirrors the server's matrix for UI hints only;
 * the server always enforces authorization). */
export type Role =
  | "platform_administrator" | "organization_owner" | "organization_administrator"
  | "service_desk_manager" | "technician" | "read_only_auditor";

export const ROLE_LABELS: Record<Role, string> = {
  platform_administrator: "Platform Administrator",
  organization_owner: "Organization Owner",
  organization_administrator: "Organization Administrator",
  service_desk_manager: "Service Desk Manager",
  technician: "Technician",
  read_only_auditor: "Read-Only Auditor",
};
