import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, Me, setCsrf, type Me as MeT } from "@/lib/api";

interface SessionValue {
  me: MeT | null;
  loading: boolean;
  orgId: string | null;
  setOrgId: (id: string) => void;
  refresh: () => Promise<void>;
  setMe: (me: MeT | null) => void;
}

const SessionContext = createContext<SessionValue | null>(null);
const ORG_KEY = "systemowl.org";

export function SessionProvider({ children }: { children: ReactNode }) {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["me"], queryFn: () => api.get("/auth/me", Me), retry: false, staleTime: 60_000 });
  const me = q.data ?? null;
  const [orgId, setOrgIdState] = useState<string | null>(() => localStorage.getItem(ORG_KEY));

  useEffect(() => setCsrf(me?.csrf_token ?? null), [me]);

  const memberships = me?.memberships ?? [];
  const effectiveOrg = memberships.some((m) => m.organization_id === orgId) ? orgId : (memberships[0]?.organization_id ?? null);

  const value: SessionValue = {
    me,
    loading: q.isLoading,
    orgId: effectiveOrg,
    setOrgId: (id) => {
      localStorage.setItem(ORG_KEY, id);
      setOrgIdState(id);
      qc.removeQueries({ predicate: (query) => query.queryKey[0] === "org" });
    },
    refresh: async () => {
      await qc.invalidateQueries({ queryKey: ["me"] });
    },
    setMe: (m) => {
      setCsrf(m?.csrf_token ?? null);
      qc.setQueryData(["me"], m);
      if (!m) qc.clear();
    },
  };
  return <SessionContext.Provider value={value}>{children}</SessionContext.Provider>;
}

// eslint-disable-next-line react-refresh/only-export-components
export function useSession() {
  const v = useContext(SessionContext);
  if (!v) throw new Error("useSession outside SessionProvider");
  return v;
}

/** Org-scoped API path helper. */
// eslint-disable-next-line react-refresh/only-export-components
export function useOrgPath() {
  const { orgId } = useSession();
  return (p: string) => `/orgs/${orgId}${p}`;
}
