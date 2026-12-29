import { extractHashtags } from "./tags";

export const MAX_CONTENT = 100_000;
export const MAX_TITLE = 500;
const PREVIEW = 200;

/** A problem the caller can act on. Its message is shown to Claude. */
export class DiaryError extends Error {}

export interface Notebook {
  id: string;
  name: string;
  description: string;
  entry_count: number;
}

export interface EntrySummary {
  id: string;
  title: string;
  preview: string;
  notebook_id: string;
  notebook: string;
  tags: string[];
  created_at: string;
  updated_at: string;
  photo_count: number;
  archived: boolean;
  last_edited_by: "owner" | "claude";
}

export interface Entry extends Omit<EntrySummary, "preview"> {
  content: string;
  location: string | null;
  latitude: number | null;
  longitude: number | null;
  mood: string | null;
  pinned: boolean;
  favorite: boolean;
  rev: number;
}

export interface ListFilter {
  from?: string;
  to?: string;
  notebook_id?: string;
  tag?: string;
  include_archived?: boolean;
  limit?: number;
  cursor?: string;
}

export interface Page {
  entries: EntrySummary[];
  next_cursor: string | null;
}

export interface NewEntry {
  request_id: string;
  title: string;
  content: string;
  notebook_id?: string;
  tags?: string[];
  created_at?: string;
}

export interface Replacement {
  old_text: string;
  new_text: string;
}

interface Row {
  seq: number;
  id: string;
  title: string;
  content: string;
  notebook_id: string;
  notebook_name: string;
  tags: string;
  created_at: number;
  updated_at: number;
  location_name: string | null;
  latitude: number | null;
  longitude: number | null;
  mood_emoji: string | null;
  photo_count: number;
  is_pinned: number;
  is_favorite: number;
  is_archived: number;
  rev: number;
  last_edited_by: "owner" | "claude";
}

const SELECT = `SELECT e.*, n.name AS notebook_name FROM entries e JOIN notebooks n ON n.id = e.notebook_id`;
const NEXT_REV = `UPDATE counters SET value = value + 1 WHERE name = 'rev'`;
const REV = `(SELECT value FROM counters WHERE name = 'rev')`;

function shared(row: Row) {
  return {
    id: row.id,
    title: row.title,
    notebook_id: row.notebook_id,
    notebook: row.notebook_name,
    tags: JSON.parse(row.tags) as string[],
    created_at: new Date(row.created_at).toISOString(),
    updated_at: new Date(row.updated_at).toISOString(),
    photo_count: row.photo_count,
    archived: row.is_archived === 1,
    last_edited_by: row.last_edited_by,
  };
}

function toSummary(row: Row): EntrySummary {
  const preview = row.content.length > PREVIEW ? `${row.content.slice(0, PREVIEW)}…` : row.content;
  return { ...shared(row), preview };
}

function toEntry(row: Row): Entry {
  return {
    ...shared(row),
    content: row.content,
    location: row.location_name,
    latitude: row.latitude,
    longitude: row.longitude,
    mood: row.mood_emoji,
    pinned: row.is_pinned === 1,
    favorite: row.is_favorite === 1,
    rev: row.rev,
  };
}

function checkSize(title: string, content: string): void {
  if (!title.trim() && !content.trim()) throw new DiaryError("An entry needs a title or some text.");
  if (title.length > MAX_TITLE) throw new DiaryError(`The title is longer than ${MAX_TITLE} characters.`);
  if (content.length > MAX_CONTENT) throw new DiaryError(`The entry is longer than ${MAX_CONTENT} characters.`);
}

const tagsOf = (title: string, content: string) => extractHashtags(`${content}\n${title}`);

/** The app reads tags from the text, so tags that aren't there yet are added as hashtags. */
function withTags(title: string, content: string, tags: string[]): string {
  const present = new Set(tagsOf(title, content));
  const missing: string[] = [];
  for (const raw of tags) {
    const [tag, ...rest] = extractHashtags(`#${raw.trim().replace(/^#/, "").replace(/[\s-]+/g, "_")}`);
    if (!tag || rest.length) throw new DiaryError(`"${raw}" can't be used as a tag. Use letters, digits and underscores.`);
    if (!present.has(tag)) missing.push(tag);
    present.add(tag);
  }
  if (!missing.length) return content;
  const line = missing.map((tag) => `#${tag}`).join(" ");
  return content.trim() ? `${content.trimEnd()}\n\n${line}` : line;
}

export class DiaryStore {
  constructor(private readonly db: D1Database) {}

  /** The owner can pause Claude's access from the app. */
  async isPaused(): Promise<boolean> {
    return (await this.db.prepare("SELECT value FROM settings WHERE name = 'paused'").first<string>("value")) === "true";
  }

  async listNotebooks(): Promise<Notebook[]> {
    const { results } = await this.db
      .prepare(
        `SELECT n.id, n.name, n.description, COUNT(e.seq) AS entry_count
         FROM notebooks n LEFT JOIN entries e ON e.notebook_id = n.id AND e.deleted_at IS NULL
         WHERE n.deleted_at IS NULL GROUP BY n.id ORDER BY n.is_default DESC, n.name`,
      )
      .all<Notebook>();
    return results;
  }

  async listEntries(filter: ListFilter = {}): Promise<Page> {
    const where = ["e.deleted_at IS NULL"];
    const args: unknown[] = [];
    if (filter.from) where.push("e.created_at >= ?"), args.push(Date.parse(filter.from));
    if (filter.to) where.push("e.created_at < ?"), args.push(Date.parse(filter.to));
    if (filter.notebook_id) where.push("e.notebook_id = ?"), args.push(filter.notebook_id);
    if (filter.tag) {
      where.push("EXISTS (SELECT 1 FROM json_each(e.tags) WHERE value = ?)");
      args.push(filter.tag.trim().replace(/^#/, "").toLowerCase());
    }
    if (!filter.include_archived) where.push("e.is_archived = 0");
    if (filter.cursor) {
      const match = /^(-?\d+)_(\d+)$/.exec(filter.cursor);
      if (!match) throw new DiaryError("That cursor isn't valid. Start again without one.");
      where.push("(e.created_at, e.seq) < (?, ?)");
      args.push(Number(match[1]), Number(match[2]));
    }
    const limit = filter.limit ?? 20;
    const { results } = await this.db
      .prepare(`${SELECT} WHERE ${where.join(" AND ")} ORDER BY e.created_at DESC, e.seq DESC LIMIT ?`)
      .bind(...args, limit + 1)
      .all<Row>();
    const rows = results.slice(0, limit);
    const last = rows.at(-1);
    return {
      entries: rows.map(toSummary),
      next_cursor: results.length > limit && last ? `${last.created_at}_${last.seq}` : null,
    };
  }

  async searchEntries(query: string, options: { include_archived?: boolean; limit?: number } = {}): Promise<EntrySummary[]> {
    // Only letters and digits reach the search engine, so its operators can't be triggered.
    const words = query.match(/[\p{L}\p{N}\p{M}]+/gu);
    if (!words) throw new DiaryError("Search for at least one word or number.");
    const { results } = await this.db
      .prepare(
        `SELECT e.*, n.name AS notebook_name, snippet(entries_fts, 1, '', '', '…', 32) AS snippet
         FROM entries_fts JOIN entries e ON e.seq = entries_fts.rowid JOIN notebooks n ON n.id = e.notebook_id
         WHERE entries_fts MATCH ? AND e.deleted_at IS NULL AND (? OR e.is_archived = 0)
         ORDER BY entries_fts.rank LIMIT ?`,
      )
      .bind(words.map((word) => `"${word}"*`).join(" "), options.include_archived ? 1 : 0, options.limit ?? 20)
      .all<Row & { snippet: string }>();
    return results.map((row) => ({ ...toSummary(row), preview: row.snippet }));
  }

  async getEntry(id: string): Promise<Entry> {
    const row = await this.db.prepare(`${SELECT} WHERE e.id = ? AND e.deleted_at IS NULL`).bind(id).first<Row>();
    if (!row) throw new DiaryError("There is no entry with that id.");
    return toEntry(row);
  }

  async createEntry(input: NewEntry): Promise<{ entry: Entry; already_existed: boolean }> {
    const existing = await this.findByRequest(input.request_id);
    if (existing) return { entry: existing, already_existed: true };

    const title = input.title.trim();
    const content = withTags(title, input.content.trim(), input.tags ?? []);
    checkSize(title, content);
    const notebookId = await this.resolveNotebook(input.notebook_id);
    const now = Date.now();
    const id = crypto.randomUUID();
    await this.db.batch([
      this.db.prepare(NEXT_REV),
      this.db
        .prepare(
          `INSERT INTO entries (id, create_request_id, title, content, notebook_id, tags, created_at, updated_at, rev, last_edited_by)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ${REV}, 'claude') ON CONFLICT (create_request_id) DO NOTHING`,
        )
        .bind(id, input.request_id, title, content, notebookId, JSON.stringify(tagsOf(title, content)), input.created_at ? Date.parse(input.created_at) : now, now),
    ]);
    const saved = await this.findByRequest(input.request_id);
    if (!saved) throw new Error("The new entry was not saved.");
    return { entry: saved, already_existed: saved.id !== id };
  }

  async appendToEntry(id: string, rev: number, text: string): Promise<Entry> {
    if (!text.trim()) throw new DiaryError("There is no text to add.");
    const entry = await this.getEntry(id);
    const content = entry.content ? `${entry.content}\n\n${text.trim()}` : text.trim();
    return this.saveChange(entry, rev, entry.title, content);
  }

  async editEntry(id: string, rev: number, change: { title?: string; replacements?: Replacement[] }): Promise<Entry> {
    const entry = await this.getEntry(id);
    // Checked before matching, so a stale read gets the useful message.
    if (entry.rev !== rev) throw this.stale();
    let content = entry.content;
    for (const { old_text, new_text } of change.replacements ?? []) {
      const at = content.indexOf(old_text);
      if (at === -1) throw new DiaryError("The text to replace isn't in the entry. Nothing was changed.");
      if (content.indexOf(old_text, at + 1) !== -1) {
        throw new DiaryError("The text to replace appears more than once. Include more of the surrounding text. Nothing was changed.");
      }
      content = content.slice(0, at) + new_text + content.slice(at + old_text.length);
    }
    const title = change.title?.trim() ?? entry.title;
    if (title === entry.title && content === entry.content) throw new DiaryError("That edit doesn't change anything.");
    return this.saveChange(entry, rev, title, content);
  }

  private stale(): DiaryError {
    return new DiaryError("The entry changed since you read it. Read it again and reapply the change. Nothing was changed.");
  }

  private async saveChange(entry: Entry, rev: number, title: string, content: string): Promise<Entry> {
    checkSize(title, content);
    const fromText = new Set(tagsOf(entry.title, entry.content));
    const kept = entry.tags.filter((tag) => !fromText.has(tag));
    const tags = [...new Set([...tagsOf(title, content), ...kept])];
    const now = Date.now();
    const results = await this.db.batch<{ rev: number }>([
      this.db
        .prepare(
          `INSERT INTO entry_versions (entry_id, rev, title, content, tags, edited_by, saved_at)
           SELECT id, rev, title, content, tags, last_edited_by, ?3 FROM entries WHERE id = ?1 AND rev = ?2 AND deleted_at IS NULL`,
        )
        .bind(entry.id, rev, now),
      this.db.prepare(NEXT_REV),
      this.db
        .prepare(
          `UPDATE entries SET title = ?3, content = ?4, tags = ?5, updated_at = ?6, last_edited_by = 'claude', rev = ${REV}
           WHERE id = ?1 AND rev = ?2 AND deleted_at IS NULL RETURNING rev`,
        )
        .bind(entry.id, rev, title, content, JSON.stringify(tags), now),
    ]);
    if (!results[2]!.results.length) throw this.stale();
    return this.getEntry(entry.id);
  }

  private async findByRequest(requestId: string): Promise<Entry | null> {
    const row = await this.db.prepare(`${SELECT} WHERE e.create_request_id = ?`).bind(requestId).first<Row>();
    return row ? toEntry(row) : null;
  }

  private async resolveNotebook(id?: string): Promise<string> {
    const row = id
      ? await this.db.prepare("SELECT id FROM notebooks WHERE id = ? AND deleted_at IS NULL").bind(id).first<{ id: string }>()
      : await this.db.prepare("SELECT id FROM notebooks WHERE deleted_at IS NULL ORDER BY is_default DESC, name LIMIT 1").first<{ id: string }>();
    if (!row) throw new DiaryError(id ? "There is no notebook with that id." : "The diary has no notebooks yet.");
    return row.id;
  }
}
