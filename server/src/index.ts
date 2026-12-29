import { OAuthProvider } from "@cloudflare/workers-oauth-provider";
import { WebStandardStreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/webStandardStreamableHttp.js";
import { authorize, ownerKeyIsSet, page } from "./authorize";
import type { Env } from "./env";
import { ensureSchema } from "./schema";
import { DiaryStore } from "./store";
import { handleSync, purgeDeleted } from "./sync";
import { buildServer } from "./tools";

let schemaReady: Promise<void> | undefined;

function prepareDatabase(env: Env): Promise<void> {
  schemaReady ??= ensureSchema(env.DB, env.SAMPLE_DATA === "true").catch((error) => {
    schemaReady = undefined;
    throw error;
  });
  return schemaReady;
}

const mcp = {
  async fetch(request: Request, env: Env): Promise<Response> {
    await prepareDatabase(env);
    // Stateless: each request gets its own server, so nothing is held between calls.
    const transport = new WebStandardStreamableHTTPServerTransport({ enableJsonResponse: true });
    await buildServer(new DiaryStore(env.DB)).connect(transport);
    return transport.handleRequest(request);
  },
};

const site = {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    if (url.pathname === "/authorize") return authorize(request, env);
    if (url.pathname.startsWith("/sync/")) {
      await prepareDatabase(env);
      return handleSync(request, env, url);
    }
    if (url.pathname === "/") {
      return ownerKeyIsSet(env)
        ? page("Diary server is running", `<p>Connector address: <code>${url.origin}/mcp</code></p>`)
        : page("Setup isn't finished", "<p>Add the OWNER_KEY secret in the hosting settings.</p>", 503);
    }
    return new Response("Not found", { status: 404 });
  },
};

// The provider needs the server's own address, which is only known once a request arrives.
const providers = new Map<string, OAuthProvider<Env>>();

function providerFor(origin: string): OAuthProvider<Env> {
  let provider = providers.get(origin);
  if (!provider) {
    provider = new OAuthProvider<Env>({
      apiRoute: "/mcp",
      apiHandler: mcp,
      defaultHandler: site,
      authorizeEndpoint: "/authorize",
      tokenEndpoint: "/oauth/token",
      scopesSupported: ["diary", "offline_access"],
      requiredScopes: ["diary"],
      resourceMetadata: { resource: `${origin}/mcp`, authorization_servers: [origin] },
      clientIdMetadataDocumentEnabled: true,
      refreshTokenIdleTTL: 90 * 24 * 60 * 60,
    });
    providers.set(origin, provider);
  }
  return provider;
}

export default {
  fetch(request, env, ctx) {
    return providerFor(new URL(request.url).origin).fetch(request, env, ctx);
  },
  async scheduled(_controller, env) {
    await prepareDatabase(env);
    await purgeDeleted(env.DB);
  },
} satisfies ExportedHandler<Env>;
