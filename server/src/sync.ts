import { z } from "zod";
import { isOwnerKey, ownerKeyIsSet } from "./authorize";
import type { Env } from "./env";
import { eraseEverything } from "./schema";
import { DiaryStore } from "./store";

const DAY = 86_400_000;
const KEEP_DELETED = 30 * DAY;
const PAGE_ENTRIES = 100;
const PAGE_CHARS = 500_000;
const MAX_BODY = 1_900_000; // The database accepts values of up to 2 MB.

const id = z.string().min(1).max(200);
const time = z.number().int();
const base_rev = z.number().int().min(0).describe("The server revision this change was based on, or 0 if there was none");

const deletion = z.object({ id, base_rev, deleted: z.literal(true) });
const notebook = z.object({
  id,
  base_rev,
  deleted: z.literal(false),
  name: z.string(),
  description: z.string(),
  icon: z.string(),
  color_hex: z.string(),
  created_at: time,
  is_default: z.boolean(),
});
const entry = z.object({
  id,
  base_rev,
  deleted: z.literal(false),
  title: z.string(),
  content: z.string(),
  notebook_id: id,
  tags: z.array(z.string()),
  created_at: time,
  updated_at: time,
  location_name: z.string().nullable(),
  latitude: z.number().nullable(),
  longitude: z.number().nullable(),
  mood_emoji: z.string().nullable(),
  color_hex: z.string(),
  photo_count: z.number().int().min(0),
  is_pinned: z.boolean(),
  is_favorite: z.boolean(),
  is_archived: z.boolean(),
});
const pushBody = z.object({
  notebooks: z.array(z.discriminatedUnion("deleted", [notebook, deletion])).max(500),
  entries: z.array(z.discriminatedUnion("deleted", [entry, deletion])).max(PAGE_ENTRIES),
});
type Push = z.infer<typeof pushBody>;

const COUNTER = `(SELECT value FROM counters WHERE name = 'rev')`;
// Each row of a push gets its own revision, so a pull can stop after any of them.
const ROW_REV = `${COUNTER} - json_array_length(?1) + j.key + 1`;
const field = (name: string) => `j.value ->> '$.${name}'`;
const IS_DELETED = `${field("deleted")} = 1`;

// The app trims text when it saves.
const trimmed = (text: string) => `trim(${text}, char(32, 9, 10, 13))`;
const HAS_HISTORY = `EXISTS (SELECT 1 FROM entry_versions v WHERE v.entry_id = entries.id) AS has_history`;

/**
 * The phone's version always wins. Text goes to the history if the phone replaces it without having seen it,
 * if Claude wrote it, or if it makes way for an earlier version that the owner restored.
 */
export async function push(db: D1Database, changes: Push) {
  const now = Date.now();
  const revise = (rows: string) => db.prepare(`UPDATE counters SET value = value + json_array_length(?1) WHERE name = 'rev'`).bind(rows);
  const statements: D1PreparedStatement[] = [];

  const notebooks = JSON.stringify(changes.notebooks);
  statements.push(
    revise(notebooks),
    db
      .prepare(
        `INSERT INTO notebooks (id, name, description, icon, color_hex, created_at, is_default, rev)
         SELECT ${["id", "name", "description", "icon", "color_hex", "created_at", "is_default"].map(field).join(", ")}, ${ROW_REV}
         FROM json_each(?1) j WHERE NOT ${IS_DELETED}
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, description = excluded.description, icon = excluded.icon,
           color_hex = excluded.color_hex, created_at = excluded.created_at, is_default = excluded.is_default,
           rev = excluded.rev, deleted_at = NULL`,
      )
      .bind(notebooks),
    db
      .prepare(`UPDATE notebooks SET deleted_at = ?2, rev = ${ROW_REV} FROM json_each(?1) j WHERE notebooks.id = ${field("id")} AND ${IS_DELETED}`)
      .bind(notebooks, now),
  );

  const entries = JSON.stringify(changes.entries);
  const columns = [
    "id", "title", "content", "notebook_id", "tags", "created_at", "updated_at", "location_name", "latitude", "longitude",
    "mood_emoji", "color_hex", "photo_count", "is_pinned", "is_favorite", "is_archived",
  ];
  statements.push(
    db
      .prepare(
        `INSERT INTO entry_versions (entry_id, rev, title, content, tags, edited_by, saved_at)
         SELECT e.id, e.rev, e.title, e.content, e.tags, e.last_edited_by, ?2
         FROM json_each(?1) j JOIN entries e ON e.id = ${field("id")}
         WHERE NOT ${IS_DELETED} AND e.deleted_at IS NULL
           AND (e.rev <> ${field("base_rev")} OR e.last_edited_by = 'claude' OR EXISTS (
             SELECT 1 FROM entry_versions v WHERE v.entry_id = e.id
               AND ${trimmed("v.title")} = ${trimmed(field("title"))} AND ${trimmed("v.content")} = ${trimmed(field("content"))}))
           AND (e.title <> ${field("title")} OR e.content <> ${field("content")})`,
      )
      .bind(entries, now),
    revise(entries),
    db
      .prepare(
        `INSERT INTO entries (${columns.join(", ")}, rev, last_edited_by)
         SELECT ${columns.map(field).join(", ")}, ${ROW_REV}, 'owner' FROM json_each(?1) j WHERE NOT ${IS_DELETED}
         ON CONFLICT (id) DO UPDATE SET ${columns.slice(1).map((c) => `${c} = excluded.${c}`).join(", ")}, rev = excluded.rev, deleted_at = NULL,
           last_edited_by = CASE WHEN entries.title = excluded.title AND entries.content = excluded.content
             THEN entries.last_edited_by ELSE 'owner' END`,
      )
      .bind(entries),
    db
      .prepare(`UPDATE entries SET deleted_at = ?2, rev = ${ROW_REV} FROM json_each(?1) j WHERE entries.id = ${field("id")} AND ${IS_DELETED}`)
      .bind(entries, now),
    db.prepare(`SELECT id, rev FROM notebooks WHERE id IN (SELECT ${field("id")} FROM json_each(?1) j)`).bind(notebooks),
    db.prepare(`SELECT id, rev, last_edited_by, ${HAS_HISTORY} FROM entries WHERE id IN (SELECT ${field("id")} FROM json_each(?1) j)`).bind(entries),
  );
  const results = await db.batch<Raw>(statements);
  return { notebooks: results.at(-2)!.results, entries: results.at(-1)!.results.map((row) => ({ ...row, ...flags(row, ["has_history"]) })) };
}

type Raw = Record<string, unknown> & { id: string; rev: number; deleted_at: number | null };
const flags = (row: Raw, names: string[]) => Object.fromEntries(names.map((name) => [name, row[name] === 1]));

export async function pull(db: D1Database, since: number) {
  const [notebooks, entries] = await db.batch<Raw>([
    db.prepare("SELECT id, name, description, icon, color_hex, created_at, is_default, rev, deleted_at FROM notebooks WHERE rev > ? ORDER BY rev").bind(since),
    // Stops at a number of characters as well as a number of entries. The first entry is always included.
    db
      .prepare(
        `SELECT * FROM (
           SELECT *, SUM(length(content)) OVER (ORDER BY rev) - length(content) AS chars_before
           FROM (SELECT *, ${HAS_HISTORY} FROM entries WHERE rev > ? ORDER BY rev LIMIT ${PAGE_ENTRIES})
         ) WHERE chars_before < ${PAGE_CHARS} ORDER BY rev`,
      )
      .bind(since),
  ]);
  const last = entries!.results.at(-1)?.rev;
  const more = last !== undefined && (await db.prepare("SELECT 1 FROM entries WHERE rev > ? LIMIT 1").bind(last).first()) !== null;
  return {
    notebooks: notebooks!.results.map((row) =>
      row.deleted_at === null
        ? {
            id: row.id, rev: row.rev, deleted: false, name: row.name, description: row.description, icon: row.icon,
            color_hex: row.color_hex, created_at: row.created_at, ...flags(row, ["is_default"]),
          }
        : { id: row.id, rev: row.rev, deleted: true },
    ),
    entries: entries!.results.map((row) =>
      row.deleted_at === null
        ? {
            id: row.id, rev: row.rev, deleted: false, title: row.title, content: row.content, notebook_id: row.notebook_id,
            tags: JSON.parse(row.tags as string), created_at: row.created_at, updated_at: row.updated_at,
            location_name: row.location_name, latitude: row.latitude, longitude: row.longitude, mood_emoji: row.mood_emoji,
            color_hex: row.color_hex, photo_count: row.photo_count, last_edited_by: row.last_edited_by,
            ...flags(row, ["is_pinned", "is_favorite", "is_archived", "has_history"]),
          }
        : { id: row.id, rev: row.rev, deleted: true },
    ),
    // While there are more entries, the next page starts right after the last one sent.
    next: more ? last : Math.max(since, last ?? 0, notebooks!.results.at(-1)?.rev ?? 0),
    more,
    paused: await new DiaryStore(db).isPaused(),
  };
}

/** Permanently erases the text of entries deleted more than 30 days ago. The bare id stays, so phones still learn of the deletion. */
export async function purgeDeleted(db: D1Database, now = Date.now()): Promise<void> {
  const before = now - KEEP_DELETED;
  await db.batch([
    db.prepare("DELETE FROM entry_versions WHERE entry_id IN (SELECT id FROM entries WHERE deleted_at < ?)").bind(before),
    db
      .prepare(
        `UPDATE entries SET title = '', content = '', tags = '[]', location_name = NULL, latitude = NULL, longitude = NULL, mood_emoji = NULL
         WHERE deleted_at < ? AND (title <> '' OR content <> '')`,
      )
      .bind(before),
  ]);
}

const hex = (bytes: ArrayBuffer | Uint8Array) => [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, "0")).join("");
const hashToken = async (token: string) => hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token)));

const reply = (body: unknown, status = 200) => Response.json(body, { status, headers: { "Cache-Control": "no-store" } });
const problem = (message: string, status: number) => reply({ error: message }, status);

async function body<T>(request: Request, schema: z.ZodType<T>): Promise<T | null> {
  if (Number(request.headers.get("Content-Length") ?? 0) > MAX_BODY) return null;
  const text = await request.text();
  if (new TextEncoder().encode(text).length > MAX_BODY) return null;
  try {
    return schema.parse(JSON.parse(text));
  } catch {
    return null;
  }
}

export async function handleSync(request: Request, env: Env, url: URL): Promise<Response> {
  const route = `${request.method} ${url.pathname.slice("/sync/".length)}`;
  const db = env.DB;

  if (route === "POST connect") {
    if (!ownerKeyIsSet(env)) return problem("The server has no owner key yet. Add it in the hosting settings.", 503);
    const input = await body(request, z.object({ owner_key: z.string().max(1000) }));
    if (!input || !(await isOwnerKey(input.owner_key, env))) return problem("That owner key isn't right.", 403);
    const token = hex(crypto.getRandomValues(new Uint8Array(32)));
    await db.prepare("INSERT INTO devices (token_hash, created_at) VALUES (?, ?)").bind(await hashToken(token), Date.now()).run();
    return reply({ token });
  }

  const token = /^Bearer ([0-9a-f]{64})$/.exec(request.headers.get("Authorization") ?? "")?.[1];
  const known = token && (await db.prepare("SELECT 1 FROM devices WHERE token_hash = ?").bind(await hashToken(token)).first());
  if (!known) return problem("This phone isn't connected.", 401);

  switch (route) {
    case "POST push": {
      const changes = await body(request, pushBody);
      return changes ? reply(await push(db, changes)) : problem("The changes weren't in the expected form.", 400);
    }
    case "GET pull": {
      const since = Number(url.searchParams.get("since"));
      return Number.isSafeInteger(since) && since >= 0 ? reply(await pull(db, since)) : problem("Invalid position.", 400);
    }
    case "GET versions": {
      const { results } = await db
        .prepare("SELECT title, content, edited_by, saved_at FROM entry_versions WHERE entry_id = ? ORDER BY seq DESC LIMIT 20")
        .bind(url.searchParams.get("entry_id") ?? "")
        .all();
      return reply({ versions: results });
    }
    case "POST pause": {
      const input = await body(request, z.object({ paused: z.boolean() }));
      if (!input) return problem("Say whether access is paused.", 400);
      await db
        .prepare("INSERT INTO settings (name, value) VALUES ('paused', ?) ON CONFLICT (name) DO UPDATE SET value = excluded.value")
        .bind(String(input.paused))
        .run();
      return reply({ paused: input.paused });
    }
    case "POST erase":
      await eraseEverything(db);
      return reply({ erased: true });
    default:
      return problem("Not found.", 404);
  }
}
