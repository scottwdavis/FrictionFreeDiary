import { env, SELF } from "cloudflare:test";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ensureSchema } from "../src/schema";

const ORIGIN = "https://diary.example";
const CALLBACK = "https://claude.ai/api/mcp/auth_callback";
const CLIENT_ID = "https://claude.ai/oauth/test-client";
const VERIFIER = "a-test-verifier-that-is-long-enough-to-be-valid-0123456789";

let redirectUris: string[];

beforeEach(() => {
  redirectUris = [CALLBACK];
  const realFetch = globalThis.fetch;
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = input instanceof Request ? input.url : String(input);
    if (!url.startsWith("https://claude.ai/")) return realFetch(input, init);
    const response = Response.json({
      client_id: url,
      client_name: "Claude <b>",
      redirect_uris: redirectUris,
      token_endpoint_auth_method: "none",
      grant_types: ["authorization_code", "refresh_token"],
      response_types: ["code"],
    });
    Object.defineProperty(response, "url", { value: url });
    return response;
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

async function authorizeUrl(clientId = CLIENT_ID, redirectUri = CALLBACK): Promise<string> {
  const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(VERIFIER));
  const challenge = btoa(String.fromCharCode(...new Uint8Array(hash))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  return `${ORIGIN}/authorize?${new URLSearchParams({
    response_type: "code",
    client_id: clientId,
    redirect_uri: redirectUri,
    code_challenge: challenge,
    code_challenge_method: "S256",
    scope: "diary offline_access",
    resource: `${ORIGIN}/mcp`,
    state: "state-1",
  })}`;
}

async function submitConsent(ownerKey: string, decision = "approve"): Promise<Response> {
  const url = await authorizeUrl();
  const form = await SELF.fetch(url);
  const html = await form.text();
  expect(form.status, html).toBe(200);
  expect(html).not.toContain("Claude <b>");
  const handle = /name="handle" value="([^"]+)"/.exec(html)![1]!;
  const cookie = form.headers.get("Set-Cookie")!.split(";")[0]!;
  return SELF.fetch(url, {
    method: "POST",
    redirect: "manual",
    headers: { Cookie: cookie, Origin: ORIGIN },
    body: new URLSearchParams({ handle, owner_key: ownerKey, decision }),
  });
}

async function signIn(): Promise<string> {
  const response = await submitConsent(env.OWNER_KEY!);
  expect(response.status).toBe(302);
  const location = new URL(response.headers.get("Location")!);
  expect(location.origin + location.pathname).toBe(CALLBACK);
  expect(location.searchParams.get("state")).toBe("state-1");
  const token = await SELF.fetch(`${ORIGIN}/oauth/token`, {
    method: "POST",
    body: new URLSearchParams({
      grant_type: "authorization_code",
      code: location.searchParams.get("code")!,
      redirect_uri: CALLBACK,
      client_id: CLIENT_ID,
      code_verifier: VERIFIER,
      resource: `${ORIGIN}/mcp`,
    }),
  });
  const body = await token.json<{ access_token: string; refresh_token?: string }>();
  expect(token.status, JSON.stringify(body)).toBe(200);
  expect(body.refresh_token).toBeTruthy();
  return body.access_token;
}

async function rpc(token: string | undefined, method: string, params: object = {}): Promise<Response> {
  return SELF.fetch(`${ORIGIN}/mcp`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
}

interface ToolResult {
  isError?: boolean;
  content: { text: string }[];
}

async function call(token: string, name: string, args: object = {}): Promise<ToolResult> {
  const response = await rpc(token, "tools/call", { name, arguments: args });
  return (await response.json<{ result: ToolResult }>()).result;
}

describe("access", () => {
  it("refuses requests without a valid token and says where to sign in", async () => {
    for (const token of [undefined, "made-up"]) {
      const response = await rpc(token, "tools/list");
      expect(response.status).toBe(401);
      expect(response.headers.get("WWW-Authenticate")).toContain("resource_metadata=");
    }
    const metadata = await (await SELF.fetch(`${ORIGIN}/.well-known/oauth-protected-resource/mcp`)).json();
    expect(metadata).toMatchObject({ resource: `${ORIGIN}/mcp`, authorization_servers: [ORIGIN] });
    const server = await (await SELF.fetch(`${ORIGIN}/.well-known/oauth-authorization-server`)).json<Record<string, unknown>>();
    expect(server).toMatchObject({ client_id_metadata_document_supported: true, code_challenge_methods_supported: ["S256"] });
    expect(server.token_endpoint_auth_methods_supported).toContain("none");
  });

  it("refuses a wrong owner key", async () => {
    const response = await submitConsent("wrong");
    expect(response.status).toBe(403);
    expect(response.headers.get("Location")).toBeNull();
  });

  it("sends Claude a refusal when the owner cancels", async () => {
    const response = await submitConsent("", "deny");
    expect(response.headers.get("Location")).toContain("error=access_denied");
  });

  it("refuses apps that don't return to Claude", async () => {
    redirectUris = ["https://elsewhere.example/callback"];
    const response = await SELF.fetch(await authorizeUrl("https://claude.ai/oauth/other-client", redirectUris[0]));
    expect(response.status).toBe(403);
    expect(await response.text()).not.toContain("<form");
  });

  it("stays closed when the owner key is missing or short", async () => {
    const { authorize } = await import("../src/authorize");
    for (const OWNER_KEY of [undefined, "short"]) {
      const response = await authorize(new Request(await authorizeUrl()), { ...env, OWNER_KEY });
      expect(response.status).toBe(503);
    }
  });
});

describe("tools", () => {
  it("lets Claude read, write and edit, but not delete", async () => {
    await ensureSchema(env.DB, true);
    const token = await signIn();

    const init = await rpc(token, "initialize", { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "test", version: "1" } });
    expect(await init.json()).toMatchObject({ result: { serverInfo: { name: "FrictionFree Diary" } } });

    const { result } = await (await rpc(token, "tools/list")).json<{ result: { tools: { name: string }[] } }>();
    expect(result.tools.map((tool) => tool.name).sort()).toEqual([
      "append_to_entry", "create_entry", "edit_entry", "get_entry", "list_entries", "list_notebooks", "search_entries",
    ]);

    const created = JSON.parse((await call(token, "create_entry", { request_id: "from-test-1", title: "Kite day", content: "Flew a kite." })).content[0]!.text);
    const { id, rev } = created.entry;
    const appended = JSON.parse((await call(token, "append_to_entry", { id, rev, text: "It got stuck in a tree." })).content[0]!.text);
    expect(appended.content).toBe("Flew a kite.\n\nIt got stuck in a tree.");
    const found = JSON.parse((await call(token, "search_entries", { query: "tree" })).content[0]!.text);
    expect(found.map((e: { id: string }) => e.id)).toEqual([id]);

    const stale = await call(token, "edit_entry", { id, rev, title: "Lost kite" });
    expect(stale).toMatchObject({ isError: true, content: [{ text: expect.stringContaining("Read it again") }] });
    expect((await call(token, "list_entries", { from: "yesterday" })).isError).toBe(true);
  });
});
