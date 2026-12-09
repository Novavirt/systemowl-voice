import { Navigate } from "react-router";
import { Layout } from "@/components/Layout";
import { Loading } from "@/components/states";
import { useSession } from "@/lib/session";

export function RequireAuth() {
  const { me, loading } = useSession();
  if (loading) return <Loading />;
  if (!me) return <Navigate to="/login" replace />;
  if (me.memberships.length === 0) return <NoOrganization />;
  return <Layout />;
}

function NoOrganization() {
  return (
    <div className="mx-auto max-w-md p-10 text-center">
      <h1 className="text-xl font-semibold">No organization yet</h1>
      <p className="mt-2 text-sm text-muted-foreground">Ask an administrator to invite you, then open the invitation link from your email.</p>
    </div>
  );
}

