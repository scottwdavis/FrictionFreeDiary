import { env, SELF } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import { ensureSchema, eraseEverything } from "../src/schema";
import { DiaryStore } from "../src/store";
import { purgeDeleted } from "../src/sync";
import { buildServer } from "../src/tools";

const store = new DiaryStore(env.DB);
let token: string;

const request = (path: string, body?: unknown, auth = token) =>
  SELF.fetch(`https://diary.example/sync/${path}`, {
    method: body === undefined ? "GET" : "POST",
    headers: { Authorization: `Bearer ${auth}` },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const json = async (response: Promise<Response>): Promise<any> => {
  const r = await response;
  const text = await r.text();
  expect(r.status, text).toBe(200);
  return JSON.parse(text);
};
const push = (entries: unknown[], notebooks: unknown[] = []) => json(request("push", { entries, notebooks }));
const pull = (since = 0) => json(request(`pull?since=${since}`));

const notebook = { id: "nb", base_rev: 0, deleted: false, name: "Personal", description: "", icon: "book", color_hex: "#2E7D32", created_at: 5, is_default: true };
const entry = (id: string, extra = {}) => ({
  id, base_rev: 0, deleted: false, title: `Title ${id}`, content: `Text ${id}`, notebook_id: "nb", tags: ["one"], created_at: 1000, updated_at: 2000,
  location_name: null, latitude: 51.5, longitude: null, mood_emoji: null, color_hex: "#00000000", photo_count: 1,
  is_pinned: true, is_favorite: false, is_archived: false, ...extra,
});

beforeEach(async () => {
  await ensureSchema(env.DB, false);
  await eraseEverything(env.DB);
  token = (await json(request("connect", { owner_key: env.OWNER_KEY }))).token;
  await push([], [notebook]);
});

describe("phone access", () => {
  it("needs the owner key, then its own token", async () => {
    expect((await request("connect", { owner_key: "wrong" })).status).toBe(403);
    for (const auth of ["", "0".repeat(64), env.OWNER_KEY!]) expect((await request("pull?since=0", undefined, auth)).status).toBe(401);
    const stored = await env.DB.prepare("SELECT token_hash FROM devices").first<string>("token_hash");
    expect(stored).not.toBe(token);
  });

  it("rejects malformed changes without saving any of them", async () => {
    expect((await request("push", { notebooks: [], entries: [entry("a"), { id: "b" }] })).status).toBe(400);
    expect((await pull()).entries).toEqual([]);
  });
});

describe("push and pull", () => {
  it("returns every field as it was sent", async () => {
    const acks = await push([entry("a")]);
    expect(acks.entries).toEqual([{ id: "a", rev: expect.any(Number), last_edited_by: "owner", has_history: false }]);
    const { base_rev, ...sent } = entry("a");
    const page = await pull();
    expect(page.entries).toEqual([{ ...sent, rev: acks.entries[0].rev, last_edited_by: "owner", has_history: false }]);
    const { base_rev: _, ...sentNotebook } = notebook;
    expect(page.notebooks).toEqual([{ ...sentNotebook, rev: expect.any(Number) }]);
    expect(await pull(page.next)).toEqual({ notebooks: [], entries: [], next: page.next, more: false, paused: false });
  });

  it("pages by count and by size without missing or repeating entries", async () => {
    await push(Array.from({ length: 100 }, (_, i) => entry(`n${i}`)));
    await push([1, 2, 3].map((i) => entry(`big${i}`, { content: "x".repeat(400_000) })));
    const ids: string[] = [];
    let since = 0;
    for (let page = { more: true, next: 0, entries: [] as { id: string }[] }; page.more; since = page.next) {
      page = await pull(since);
      ids.push(...page.entries.map((e) => e.id));
    }
    expect(ids).toHaveLength(103);
    expect(new Set(ids).size).toBe(103);
  });

  it("brings Claude's entries and edits to the phone", async () => {
    const [ack] = (await push([entry("a")])).entries;
    const { next } = await pull();
    await store.appendToEntry("a", ack.rev, "From Claude");
    const { entry: created } = await store.createEntry({ request_id: "request-1", title: "New", content: "Hi" });
    const page = await pull(next);
    expect(page.entries.map((e: { id: string; last_edited_by: string }) => [e.id, e.last_edited_by])).toEqual([["a", "claude"], [created.id, "claude"]]);
  });

  it("lets the phone win a conflict and keeps Claude's text in the history", async () => {
    const [ack] = (await push([entry("a")])).entries;
    await store.appendToEntry("a", ack.rev, "From Claude");
    await push([entry("a", { base_rev: ack.rev, content: "Phone text" })]);
    expect(await store.getEntry("a")).toMatchObject({ content: "Phone text", last_edited_by: "owner" });
    const { versions } = await json(request("versions?entry_id=a"));
    expect(versions.map((v: { content: string; edited_by: string }) => [v.content, v.edited_by])).toEqual([
      ["Text a\n\nFrom Claude", "claude"],
      ["Text a", "owner"],
    ]);
  });

  it("keeps the owner's text when they restore Claude's version", async () => {
    const [first] = (await push([entry("a")])).entries;
    await store.appendToEntry("a", first.rev, "From Claude\n");
    const [second] = (await push([entry("a", { base_rev: first.rev, content: "Phone text" })])).entries;
    expect(second.has_history).toBe(true);
    await push([entry("a", { base_rev: second.rev, content: "Text a\n\nFrom Claude" })]);
    const { versions } = await json(request("versions?entry_id=a"));
    expect(versions[0]).toMatchObject({ content: "Phone text", edited_by: "owner" });
  });

  it("keeps Claude's label, and adds no history, when only a detail changes", async () => {
    const { entry: made } = await store.createEntry({ request_id: "request-2", title: "New", content: "Hi", notebook_id: "nb" });
    await push([entry(made.id, { base_rev: made.rev, title: "New", content: "Hi", is_pinned: true })]);
    expect(await store.getEntry(made.id)).toMatchObject({ pinned: true, last_edited_by: "claude" });
    expect((await json(request(`versions?entry_id=${made.id}`))).versions).toEqual([]);
  });

  it("is safe to repeat when the phone missed the answer", async () => {
    await push([entry("a")]);
    await push([entry("a")]);
    expect((await pull()).entries).toHaveLength(1);
    expect((await json(request("versions?entry_id=a"))).versions).toEqual([]);
  });
});

describe("deleting", () => {
  it("hides the entry from Claude at once and erases its text after 30 days", async () => {
    await push([entry("a", { content: "secret words" })]);
    await push([{ id: "a", base_rev: 0, deleted: true }]);
    expect(await store.searchEntries("secret")).toEqual([]);
    expect((await pull()).entries).toEqual([{ id: "a", rev: expect.any(Number), deleted: true }]);
    const text = () => env.DB.prepare("SELECT content FROM entries WHERE id = 'a'").first<string>("content");
    await purgeDeleted(env.DB, Date.now() + 29 * 86_400_000);
    expect(await text()).toBe("secret words");
    await purgeDeleted(env.DB, Date.now() + 31 * 86_400_000);
    expect(await text()).toBe("");
  });

  it("hides deleted notebooks and won't write to them", async () => {
    await push([], [{ id: "nb", base_rev: 0, deleted: true }]);
    expect(await store.listNotebooks()).toEqual([]);
    await expect(store.createEntry({ request_id: "request-3", title: "x", content: "", notebook_id: "nb" })).rejects.toThrow("no notebook");
  });

  it("erases everything, including the phone's access, and can start again", async () => {
    await push([entry("a", { content: "secret words" })]);
    const { next } = await pull();
    await json(request("erase", {}));
    expect((await request("pull?since=0")).status).toBe(401);
    for (const table of ["entries", "entry_versions", "notebooks", "devices"]) {
      expect(await env.DB.prepare(`SELECT COUNT(*) AS n FROM ${table}`).first<number>("n"), table).toBe(0);
    }
    token = (await json(request("connect", { owner_key: env.OWNER_KEY }))).token;
    expect((await push([entry("a")], [notebook])).entries[0].rev).toBeGreaterThan(next);
    expect(await store.searchEntries("secret")).toEqual([]);
  });
});

describe("pausing", () => {
  it("stops every tool until it is turned off, while the phone keeps syncing", async () => {
    const tools = (buildServer(store) as unknown as { _registeredTools: Record<string, { handler: (...args: unknown[]) => Promise<{ isError?: boolean; content: { text: string }[] }> }> })._registeredTools;
    await json(request("pause", { paused: true }));
    expect(Object.keys(tools)).toHaveLength(7);
    for (const [name, tool] of Object.entries(tools)) {
      const result = await tool.handler({}, {});
      expect(result.content[0]!.text, name).toContain("paused");
    }
    await push([entry("a")]);
    expect((await pull()).paused).toBe(true);
    await json(request("pause", { paused: false }));
    expect((await tools.list_notebooks!.handler({}, {})).isError).toBeFalsy();
  });
});
