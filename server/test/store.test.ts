import { env } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import { ensureSchema } from "../src/schema";
import { DiaryStore } from "../src/store";
import { extractHashtags } from "../src/tags";

const store = new DiaryStore(env.DB);

beforeEach(async () => {
  // Tables may exist from an earlier test, so only the rows are reset.
  await ensureSchema(env.DB, false);
  await env.DB.batch(["entries", "entry_versions", "notebooks"].map((table) => env.DB.prepare(`DELETE FROM ${table}`)));
  await ensureSchema(env.DB, true);
});

const create = (request_id: string, content: string, extra = {}) => store.createEntry({ request_id, title: "Test", content, ...extra });

describe("hashtags", () => {
  it("follows the app's rules", () => {
    expect(extractHashtags("# Heading #no\n#Home and #café, not a#b or #123. #home #q3_plan")).toEqual(["home", "café", "q3_plan"]);
  });
});

describe("schema", () => {
  it("can be prepared by several requests at once", async () => {
    await Promise.all([1, 2, 3].map(() => ensureSchema(env.DB, true)));
    expect((await store.listEntries({ include_archived: true })).entries).toHaveLength(5);
  });
});

describe("reading", () => {
  it("lists newest first and leaves archived entries out unless asked", async () => {
    const ids = (await store.listEntries()).entries.map((e) => e.id);
    expect(ids).toEqual(["sample-1", "sample-2", "sample-3", "sample-4"]);
    const all = (await store.listEntries({ include_archived: true })).entries;
    expect(all.at(-1)).toMatchObject({ id: "sample-5", archived: true });
  });

  it("pages through every entry once", async () => {
    const seen: string[] = [];
    let cursor: string | undefined;
    do {
      const page = await store.listEntries({ limit: 2, include_archived: true, cursor });
      seen.push(...page.entries.map((e) => e.id));
      cursor = page.next_cursor ?? undefined;
    } while (cursor);
    expect(seen).toEqual(["sample-1", "sample-2", "sample-3", "sample-4", "sample-5"]);
  });

  it("filters by notebook, tag and date", async () => {
    expect((await store.listEntries({ notebook_id: "default_ideas" })).entries.map((e) => e.id)).toEqual(["sample-3"]);
    expect((await store.listEntries({ tag: "#Gratitude" })).entries.map((e) => e.id)).toEqual(["sample-1", "sample-4"]);
    const from = new Date(Date.now() - 3 * 86_400_000).toISOString();
    expect((await store.listEntries({ from })).entries.map((e) => e.id)).toEqual(["sample-1", "sample-2"]);
  });

  it("searches plain words, whatever punctuation surrounds them", async () => {
    for (const query of ["lighthouse", '"lightho', "LIGHTHOUSE*", "robin (windy) - ^walked"]) {
      expect((await store.searchEntries(query)).map((e) => e.id), query).toEqual(["sample-2"]);
    }
    expect(await store.searchEntries("lighthouse AND robin")).toHaveLength(1);
    expect(await store.searchEntries("NOT lighthouse")).toEqual([]);
    expect(await store.searchEntries("tent")).toEqual([]);
    expect(await store.searchEntries("tent", { include_archived: true })).toHaveLength(1);
    await expect(store.searchEntries('"*"')).rejects.toThrow("at least one word");
  });

  it("hides deleted entries everywhere", async () => {
    await env.DB.prepare("UPDATE entries SET deleted_at = 1 WHERE id = 'sample-2'").run();
    await expect(store.getEntry("sample-2")).rejects.toThrow("no entry");
    expect(await store.searchEntries("lighthouse")).toEqual([]);
    expect((await store.listEntries()).entries.map((e) => e.id)).not.toContain("sample-2");
    await expect(store.appendToEntry("sample-2", 0, "More")).rejects.toThrow("no entry");
  });
});

describe("writing", () => {
  it("creates one entry when a request is repeated", async () => {
    const [a, b] = await Promise.all([create("request-1", "Hello"), create("request-1", "Hello")]);
    const c = await create("request-1", "Hello");
    expect(new Set([a.entry.id, b.entry.id, c.entry.id]).size).toBe(1);
    expect(c.already_existed).toBe(true);
    expect(c.entry).toMatchObject({ last_edited_by: "claude", notebook_id: "default_personal" });
  });

  it("writes tags into the text so the app keeps them", async () => {
    const { entry } = await create("request-2", "Rain all day #weather", { tags: ["Weather", "cosy evening"] });
    expect(entry.content).toBe("Rain all day #weather\n\n#cosy_evening");
    expect(entry.tags).toEqual(["weather", "cosy_evening"]);
    await expect(create("request-3", "Hi", { tags: ["!!"] })).rejects.toThrow("can't be used as a tag");
  });

  it("refuses empty entries and unknown notebooks", async () => {
    await expect(store.createEntry({ request_id: "request-4", title: " ", content: "\n" })).rejects.toThrow("needs a title");
    await expect(create("request-5", "Hi", { notebook_id: "nope" })).rejects.toThrow("no notebook");
  });

  it("keeps the previous version of an edit and updates search", async () => {
    const before = await store.getEntry("sample-2");
    const after = await store.editEntry("sample-2", before.rev, { title: "Coast walk", replacements: [{ old_text: "Robin", new_text: "Sam $& $1" }] });
    expect(after.content).toContain("with Sam $& $1.");
    expect(after.rev).toBeGreaterThan(before.rev);
    const versions = await env.DB.prepare("SELECT title, content, edited_by FROM entry_versions").all();
    expect(versions.results).toEqual([{ title: "Lighthouse walk", content: before.content, edited_by: "owner" }]);
    expect(await store.searchEntries("robin")).toEqual([]);
    expect(await store.searchEntries("coast")).toHaveLength(1);
  });

  it("lets only one of two edits based on the same version through", async () => {
    const { rev } = await store.getEntry("sample-1");
    const results = await Promise.allSettled([store.appendToEntry("sample-1", rev, "One"), store.appendToEntry("sample-1", rev, "Two")]);
    expect(results.map((r) => r.status).sort()).toEqual(["fulfilled", "rejected"]);
    const count = await env.DB.prepare("SELECT COUNT(*) AS n FROM entry_versions").first<{ n: number }>();
    expect(count?.n).toBe(1);
    await expect(store.editEntry("sample-1", rev, { title: "New" })).rejects.toThrow("changed since you read it");
  });

  it("refuses unclear replacements and leaves the entry alone", async () => {
    const before = await store.getEntry("sample-3");
    const edit = (old_text: string) => store.editEntry("sample-3", before.rev, { replacements: [{ old_text, new_text: "x" }] });
    await expect(edit("- [ ]")).rejects.toThrow("more than once");
    await expect(edit("missing words")).rejects.toThrow("isn't in the entry");
    await expect(store.editEntry("sample-3", before.rev, {})).rejects.toThrow("doesn't change anything");
    expect(await store.getEntry("sample-3")).toEqual(before);
  });

  it("keeps tags that aren't in the text, and drops ones removed from it", async () => {
    await env.DB.prepare(`UPDATE entries SET tags = '["home","gratitude","imported"]' WHERE id = 'sample-1'`).run();
    const { rev } = await store.getEntry("sample-1");
    const after = await store.editEntry("sample-1", rev, { replacements: [{ old_text: " #home", new_text: "" }] });
    expect(after.tags).toEqual(["gratitude", "imported"]);
  });
});
