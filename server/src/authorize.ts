import { AuthorizationError, CimdFetchError, type ConsentDescription } from "@cloudflare/workers-oauth-provider";
import type { Env } from "./env";

export const CLAUDE_CALLBACK = "https://claude.ai/api/mcp/auth_callback";
const MIN_KEY_LENGTH = 32;

export const ownerKeyIsSet = (env: Env) => (env.OWNER_KEY?.length ?? 0) >= MIN_KEY_LENGTH;

const escape = (value: string) => value.replace(/[&<>"']/g, (char) => `&#${char.charCodeAt(0)};`);

export function page(title: string, body: string, status = 200, headers = new Headers()): Response {
  headers.set("Content-Type", "text/html; charset=utf-8");
  headers.set("Cache-Control", "no-store");
  headers.set("Referrer-Policy", "no-referrer");
  if (!headers.has("Content-Security-Policy")) headers.set("Content-Security-Policy", "default-src 'none'; frame-ancestors 'none'");
  return new Response(
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>${escape(title)}</title><h1>${escape(title)}</h1>${body}</html>`,
    { status, headers },
  );
}

function consentForm(details: ConsentDescription, handle: string): string {
  const publisher = details.clientDomain ? `, published by <strong>${escape(details.clientDomain)}</strong>` : "";
  return `<p><strong>${escape(details.clientName)}</strong>${publisher} will be able to read every entry, write new ones and edit existing ones. It can't delete anything.</p>
<p>Access will be sent to <strong>${escape(details.redirectHost)}</strong>. Continue only if you just started this from Claude's settings.</p>
<form method="post">
<input type="hidden" name="handle" value="${escape(handle)}">
<p><label>Owner key <input type="password" name="owner_key" autocomplete="current-password"></label></p>
<p><button name="decision" value="approve">Allow</button> <button name="decision" value="deny">Cancel</button></p>
</form>`;
}

export async function isOwnerKey(given: string, env: Env): Promise<boolean> {
  if (!ownerKeyIsSet(env)) return false;
  const digest = (text: string) => crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  const [a, b] = await Promise.all([digest(given.trim()), digest(env.OWNER_KEY!.trim())]);
  return crypto.subtle.timingSafeEqual(a, b);
}

export async function authorize(request: Request, env: Env): Promise<Response> {
  if (!ownerKeyIsSet(env)) {
    return page("Setup isn't finished", `<p>Add an OWNER_KEY secret of at least ${MIN_KEY_LENGTH} characters in the hosting settings.</p>`, 503);
  }
  const oauth = env.OAUTH_PROVIDER;
  try {
    if (request.method === "GET") {
      const authRequest = await oauth.parseAuthRequest(request);
      if (authRequest.redirectUri !== CLAUDE_CALLBACK) {
        return page("This app can't connect", "<p>Only Claude can connect to this diary.</p>", 403);
      }
      const details = await oauth.describeConsent(authRequest);
      const consent = await oauth.beginConsent(authRequest);
      return page("Connect Claude to your diary?", consentForm(details, consent.handle), 200, consent.headers);
    }
    if (request.method !== "POST") return new Response(null, { status: 405, headers: { Allow: "GET, POST" } });

    const form = await request.formData();
    const handle = String(form.get("handle") ?? "");
    if (form.get("decision") !== "approve") {
      const denied = await oauth.denyConsent(request, handle);
      return new Response(null, { status: 302, headers: denied.headers });
    }
    if (!(await isOwnerKey(String(form.get("owner_key") ?? ""), env))) {
      return page("That key isn't right", "<p>Go back and try again.</p>", 403);
    }
    const approved = await oauth.approveConsent(request, handle);
    const { redirectTo } = await oauth.completeAuthorization({
      request: approved.request,
      userId: "owner",
      metadata: {},
      scope: approved.request.scope,
      props: {},
    });
    approved.headers.set("Location", redirectTo);
    return new Response(null, { status: 302, headers: approved.headers });
  } catch (error) {
    if (error instanceof AuthorizationError && error.redirectTo?.startsWith(CLAUDE_CALLBACK)) {
      return Response.redirect(error.redirectTo, 302);
    }
    if (error instanceof AuthorizationError || error instanceof CimdFetchError) {
      return page("Couldn't connect", "<p>The request wasn't valid or has expired. Start again from Claude's settings.</p>", 400);
    }
    throw error;
  }
}
