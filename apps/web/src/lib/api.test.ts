import { afterEach, describe, expect, it, vi } from "vitest";
import { api, ApiError, Me, setCsrf } from "./api";

afterEach(() => vi.restoreAllMocks());

describe("api client", () => {
  it("sends the CSRF token on mutations only", async () => {
    const fetchMock = vi.spyOn(globalThis, "fetch").mockImplementation(async () => new Response("{}", { status: 200 }));
    setCsrf("tok");
    await api.post("/x", { a: 1 });
    await api.get("/y");
    const post = fetchMock.mock.calls[0]![1] as RequestInit;
    const get = fetchMock.mock.calls[1]![1] as RequestInit;
    expect((post.headers as Record<string, string>)["X-CSRF-Token"]).toBe("tok");
    expect((get.headers as Record<string, string>)["X-CSRF-Token"]).toBeUndefined();
  });

  it("raises ApiError with the server message", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(JSON.stringify({ error: "forbidden", message: "forbidden" }), { status: 403 }));
    await expect(api.get("/z")).rejects.toBeInstanceOf(ApiError);
  });

  it("validates responses with zod", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(JSON.stringify({ user_id: 1 }), { status: 200 }));
    await expect(api.get("/auth/me", Me)).rejects.toThrow();
  });
});
