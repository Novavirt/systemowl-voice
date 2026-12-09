import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { z } from "zod";
import { api } from "@/lib/api";
import { useSession } from "@/lib/session";

/** GET an org-scoped resource. Query keys start with "org" so switching orgs clears them. */
export function useOrgQuery<T>(path: string, schema?: z.ZodType<T>, enabled = true) {
  const { orgId } = useSession();
  return useQuery({
    queryKey: ["org", orgId, path],
    queryFn: () => api.get<T>(`/orgs/${orgId}${path}`, schema),
    enabled: !!orgId && enabled,
  });
}

type Method = "post" | "put" | "patch" | "del";

/** Mutate an org-scoped resource and invalidate org queries on success. */
export function useOrgMutation<V = unknown, R = unknown>(method: Method, path: string | ((v: V) => string)) {
  const { orgId } = useSession();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (vars: V) => {
      const p = `/orgs/${orgId}${typeof path === "function" ? path(vars) : path}`;
      if (method === "del") return api.del<R>(p);
      return api[method]<R>(p, vars);
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: ["org", orgId] }),
  });
}
