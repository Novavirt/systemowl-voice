import { useState, type ChangeEvent } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { z } from "zod";
import { FileUp, Plus, Search } from "lucide-react";
import { useOrgMutation, useOrgQuery } from "@/lib/hooks";
import { formatDate } from "@/lib/utils";
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, Field, Input, Select, Table, Td, Textarea, Th } from "@/components/ui";
import { EmptyState, ErrorState, Loading, PageHeader, StatusBadgeTone } from "@/components/states";

const Kb = z.object({ id: z.string(), customer_id: z.string().nullable(), customer_name: z.string().nullable(), name: z.string(), description: z.string(), article_count: z.number() });
const Article = z.object({ id: z.string(), knowledge_base_id: z.string(), customer_id: z.string().nullable(), category: z.string(), status: z.string(), title: z.string(), latest_version: z.number(), published_version: z.number().nullable(), updated_at: z.string() });
const Hit = z.object({ id: z.string(), title: z.string(), excerpt: z.string(), customer_specific: z.boolean(), score: z.number() });

export function KnowledgePage() {
  const kbs = useOrgQuery("/knowledge-bases", z.array(Kb));
  const [kb, setKb] = useState("");
  const articles = useOrgQuery(`/articles${kb ? `?knowledge_base_id=${kb}` : ""}`, z.array(Article));
  const customers = useOrgQuery("/customers", z.array(z.object({ id: z.string(), name: z.string() }).loose()));
  const createKb = useOrgMutation("post", "/knowledge-bases");
  const createArticle = useOrgMutation<unknown, { id: string }>("post", "/articles");
  const upload = useOrgMutation<unknown, { id: string }>("post", "/articles/upload");
  const nav = useNavigate();
  const [query, setQuery] = useState("");
  const [asCustomer, setAsCustomer] = useState("");
  const search = useOrgQuery(`/articles/search?q=${encodeURIComponent(query)}${asCustomer ? `&customer_id=${asCustomer}` : ""}`, z.array(Hit), query.trim().length > 2);
  const [newKb, setNewKb] = useState({ name: "", customer_id: "" });

  const targetKb = kb || kbs.data?.[0]?.id || "";
  const onFile = async (e: ChangeEvent<HTMLInputElement>) => {
    const f = e.target.files?.[0];
    if (!f || !targetKb) return;
    const content = await f.text();
    const r = await upload.mutateAsync({ knowledge_base_id: targetKb, filename: f.name, content, publish: false });
    nav(`/knowledge/articles/${r.id}`);
  };

  if (kbs.isLoading) return <Loading />;
  if (kbs.error) return <ErrorState error={kbs.error} />;
  return (
    <>
      <PageHeader title="Knowledge Base" description="The agent only gives troubleshooting steps from published articles. Customer-specific articles are visible only to verified callers of that customer."
        actions={<>
          <label className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md border bg-card px-4 text-sm font-medium hover:bg-muted"><FileUp className="h-4 w-4" /> Upload .md / .txt<input type="file" accept=".md,.markdown,.txt" className="hidden" onChange={onFile} /></label>
          <Button disabled={!targetKb} onClick={async () => { const r = await createArticle.mutateAsync({ knowledge_base_id: targetKb, title: "Untitled article", body: "", category: "general", format: "markdown" }); nav(`/knowledge/articles/${r.id}`); }}><Plus className="h-4 w-4" /> New article</Button>
        </>} />
      {(upload.error || createArticle.error) && <div className="mb-4"><ErrorState error={upload.error ?? createArticle.error} /></div>}
      <div className="grid gap-6 lg:grid-cols-4">
        <div className="flex flex-col gap-4">
          <Card><CardHeader><CardTitle>Knowledge bases</CardTitle></CardHeader><CardContent className="flex flex-col gap-1">
            <button className={`rounded px-2 py-1.5 text-left text-sm ${kb === "" ? "bg-primary/10 text-primary" : "hover:bg-muted"}`} onClick={() => setKb("")}>All articles</button>
            {kbs.data!.map((k) => (
              <button key={k.id} className={`rounded px-2 py-1.5 text-left text-sm ${kb === k.id ? "bg-primary/10 text-primary" : "hover:bg-muted"}`} onClick={() => setKb(k.id)}>
                {k.name} <span className="text-xs text-muted-foreground">({k.article_count})</span>
                {k.customer_name && <div className="text-xs text-muted-foreground">Customer: {k.customer_name}</div>}
              </button>
            ))}
            <form className="mt-3 flex flex-col gap-2 border-t pt-3" onSubmit={async (e) => { e.preventDefault(); if (!newKb.name) return; await createKb.mutateAsync({ name: newKb.name, customer_id: newKb.customer_id || null }); setNewKb({ name: "", customer_id: "" }); }}>
              <Input placeholder="New knowledge base" value={newKb.name} onChange={(e) => setNewKb({ ...newKb, name: e.target.value })} />
              <Select value={newKb.customer_id} onChange={(e) => setNewKb({ ...newKb, customer_id: e.target.value })}><option value="">Organization-wide</option>{(customers.data ?? []).map((c) => <option key={c.id} value={c.id}>For {c.name}</option>)}</Select>
              <Button size="sm" variant="outline" type="submit">Create</Button>
            </form>
          </CardContent></Card>
        </div>
        <div className="flex flex-col gap-6 lg:col-span-3">
          <Card>
            <CardHeader><CardTitle className="flex items-center gap-2"><Search className="h-4 w-4" /> Retrieval preview</CardTitle><CardDescription>See what the agent would find for a caller's question.</CardDescription></CardHeader>
            <CardContent className="grid gap-3">
              <div className="grid gap-3 sm:grid-cols-3">
                <Input className="sm:col-span-2" placeholder="e.g. my vpn keeps disconnecting" value={query} onChange={(e) => setQuery(e.target.value)} />
                <Select value={asCustomer} onChange={(e) => setAsCustomer(e.target.value)}><option value="">As anonymous caller</option>{(customers.data ?? []).map((c) => <option key={c.id} value={c.id}>As verified {c.name} caller</option>)}</Select>
              </div>
              {(search.data ?? []).map((h) => (
                <div key={h.id} className="rounded-md border p-3 text-sm">
                  <div className="flex justify-between"><Link className="font-medium hover:text-primary" to={`/knowledge/articles/${h.id}`}>{h.title}</Link><span className="text-xs text-muted-foreground">score {h.score.toFixed(3)}</span></div>
                  {/* Excerpts are server-highlighted plain text; render safely as text. */}
                  <p className="mt-1 text-muted-foreground">{h.excerpt.replaceAll("<b>", "").replaceAll("</b>", "")}</p>
                  {h.customer_specific && <Badge tone="primary">customer-specific</Badge>}
                </div>
              ))}
              {query.trim().length > 2 && search.data?.length === 0 && <p className="text-sm text-muted-foreground">No approved article matches. The agent would collect details and escalate.</p>}
            </CardContent>
          </Card>
          {articles.isLoading ? <Loading /> : (articles.data ?? []).length === 0 ? <EmptyState title="No articles" description="Write an article or upload Markdown documents." /> : (
            <Card><Table>
              <thead><tr><Th>Title</Th><Th>Category</Th><Th>Status</Th><Th>Version</Th><Th>Updated</Th></tr></thead>
              <tbody>{articles.data!.map((a) => (
                <tr key={a.id} className="hover:bg-muted/50">
                  <Td><Link className="font-medium hover:text-primary" to={`/knowledge/articles/${a.id}`}>{a.title}</Link>{a.customer_id && <Badge className="ml-2" tone="primary">customer</Badge>}</Td>
                  <Td>{a.category}</Td>
                  <Td><Badge tone={StatusBadgeTone(a.status)}>{a.status}</Badge>{a.published_version && a.published_version < a.latest_version && <Badge className="ml-1" tone="warning">draft changes</Badge>}</Td>
                  <Td className="text-xs">v{a.latest_version}{a.published_version ? ` (live v${a.published_version})` : ""}</Td>
                  <Td className="text-xs text-muted-foreground">{formatDate(a.updated_at)}</Td>
                </tr>))}
              </tbody>
            </Table></Card>
          )}
        </div>
      </div>
    </>
  );
}

const Detail = Article.extend({ versions: z.array(z.object({ version: z.number(), title: z.string(), body: z.string(), format: z.string(), created_at: z.string() })) });

export function ArticleEditorPage() {
  const { id } = useParams();
  const q = useOrgQuery(`/articles/${id}`, Detail);
  if (q.isLoading) return <Loading />;
  if (q.error) return <ErrorState error={q.error} />;
  return <ArticleEditor key={`${id}:${q.data!.latest_version}`} id={id!} a={q.data!} />;
}

function ArticleEditor({ id, a }: { id: string; a: z.infer<typeof Detail> }) {
  const latest = a.versions[0];
  const save = useOrgMutation("put", `/articles/${id}`);
  const publish = useOrgMutation("post", `/articles/${id}/publish`);
  const archive = useOrgMutation("post", `/articles/${id}/archive`);
  const remove = useOrgMutation("del", `/articles/${id}`);
  const nav = useNavigate();
  const [form, setForm] = useState({ title: latest?.title ?? "", body: latest?.body ?? "", category: a.category, format: latest?.format ?? "markdown" });
  const [msg, setMsg] = useState<string | null>(null);
  const doSave = (pub: boolean) => save.mutateAsync({ ...form, knowledge_base_id: a.knowledge_base_id, publish: pub }).then(() => setMsg(pub ? "Saved and published." : "Draft saved (not yet visible to the agent)."));
  return (
    <>
      <PageHeader title={form.title || "Article"} description={<><Badge tone={StatusBadgeTone(a.status)}>{a.status}</Badge> {a.published_version ? `Live version v${a.published_version}` : "Not published"}</>}
        actions={<>
          <Button variant="outline" onClick={() => doSave(false)}>Save draft</Button>
          <Button onClick={() => doSave(true)}>Save & publish</Button>
        </>} />
      {(save.error || publish.error) && <div className="mb-4"><ErrorState error={save.error ?? publish.error} /></div>}
      {msg && <div className="mb-4 rounded-md border border-success/40 bg-success/10 p-3 text-sm">{msg}</div>}
      <div className="grid gap-6 lg:grid-cols-3">
        <Card className="lg:col-span-2"><CardContent className="grid gap-4 pt-5">
          <div className="grid gap-4 sm:grid-cols-3">
            <Field label="Title" className="sm:col-span-2"><Input value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} /></Field>
            <Field label="Category"><Input value={form.category} onChange={(e) => setForm({ ...form, category: e.target.value })} /></Field>
          </div>
          <Field label="Content (Markdown)" hint="Write steps a non-technical caller can follow. Never include passwords or secrets."><Textarea className="min-h-96 font-mono text-xs" value={form.body} onChange={(e) => setForm({ ...form, body: e.target.value })} /></Field>
        </CardContent></Card>
        <div className="flex flex-col gap-6">
          <Card><CardHeader><CardTitle>Versions</CardTitle></CardHeader><CardContent>
            <ul className="text-sm">{a.versions.map((v) => <li key={v.version} className="flex justify-between py-1"><span>v{v.version}{v.version === a.published_version && <Badge className="ml-2" tone="success">live</Badge>}</span><span className="text-xs text-muted-foreground">{formatDate(v.created_at)}</span></li>)}</ul>
          </CardContent></Card>
          <Card><CardHeader><CardTitle>Lifecycle</CardTitle></CardHeader><CardContent className="flex flex-col gap-2">
            <Button variant="outline" onClick={() => archive.mutate({})}>Archive (remove from agent)</Button>
            <Button variant="danger" onClick={async () => { if (confirm("Delete this article and all versions?")) { await remove.mutateAsync({}); nav("/knowledge"); } }}>Delete</Button>
          </CardContent></Card>
        </div>
      </div>
    </>
  );
}
