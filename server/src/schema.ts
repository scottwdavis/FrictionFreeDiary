import { extractHashtags } from "./tags";

const MIGRATIONS: string[][] = [
  [
    `CREATE TABLE notebooks (
      id TEXT PRIMARY KEY,
      name TEXT NOT NULL,
      description TEXT NOT NULL DEFAULT '',
      is_default INTEGER NOT NULL DEFAULT 0
    )`,
    `CREATE TABLE entries (
      seq INTEGER PRIMARY KEY AUTOINCREMENT,
      id TEXT NOT NULL UNIQUE,
      create_request_id TEXT UNIQUE,
      title TEXT NOT NULL,
      content TEXT NOT NULL,
      notebook_id TEXT NOT NULL REFERENCES notebooks(id),
      tags TEXT NOT NULL DEFAULT '[]',
      created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL,
      location_name TEXT,
      latitude REAL,
      longitude REAL,
      mood_emoji TEXT,
      color_hex TEXT NOT NULL DEFAULT '#00000000',
      photo_count INTEGER NOT NULL DEFAULT 0,
      is_pinned INTEGER NOT NULL DEFAULT 0,
      is_favorite INTEGER NOT NULL DEFAULT 0,
      is_archived INTEGER NOT NULL DEFAULT 0,
      rev INTEGER NOT NULL,
      last_edited_by TEXT NOT NULL CHECK (last_edited_by IN ('owner', 'claude')),
      deleted_at INTEGER
    )`,
    `CREATE INDEX entries_by_date ON entries (created_at DESC, seq DESC)`,
    `CREATE INDEX entries_by_rev ON entries (rev)`,
    `CREATE TABLE entry_versions (
      seq INTEGER PRIMARY KEY AUTOINCREMENT,
      entry_id TEXT NOT NULL,
      rev INTEGER NOT NULL,
      title TEXT NOT NULL,
      content TEXT NOT NULL,
      tags TEXT NOT NULL,
      edited_by TEXT NOT NULL,
      saved_at INTEGER NOT NULL
    )`,
    `CREATE INDEX versions_by_entry ON entry_versions (entry_id, seq)`,
    `CREATE TABLE counters (name TEXT PRIMARY KEY, value INTEGER NOT NULL)`,
    `INSERT INTO counters (name, value) VALUES ('rev', 0)`,
    `CREATE VIRTUAL TABLE entries_fts USING fts5 (title, content, content='entries', content_rowid='seq')`,
    `CREATE TRIGGER entries_fts_insert AFTER INSERT ON entries BEGIN
      INSERT INTO entries_fts (rowid, title, content) VALUES (new.seq, new.title, new.content);
    END`,
    `CREATE TRIGGER entries_fts_delete AFTER DELETE ON entries BEGIN
      INSERT INTO entries_fts (entries_fts, rowid, title, content) VALUES ('delete', old.seq, old.title, old.content);
    END`,
    `CREATE TRIGGER entries_fts_update AFTER UPDATE OF title, content ON entries BEGIN
      INSERT INTO entries_fts (entries_fts, rowid, title, content) VALUES ('delete', old.seq, old.title, old.content);
      INSERT INTO entries_fts (rowid, title, content) VALUES (new.seq, new.title, new.content);
    END`,
  ],
  [
    // Version 1 only ever held made-up entries, so real sync starts from an empty diary.
    `DELETE FROM entries`,
    `DELETE FROM entry_versions`,
    `DELETE FROM notebooks`,
    `ALTER TABLE notebooks ADD COLUMN icon TEXT NOT NULL DEFAULT 'book'`,
    `ALTER TABLE notebooks ADD COLUMN color_hex TEXT NOT NULL DEFAULT '#2E7D32'`,
    `ALTER TABLE notebooks ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0`,
    `ALTER TABLE notebooks ADD COLUMN rev INTEGER NOT NULL DEFAULT 0`,
    `ALTER TABLE notebooks ADD COLUMN deleted_at INTEGER`,
    `CREATE TABLE devices (token_hash TEXT PRIMARY KEY, created_at INTEGER NOT NULL)`,
    `CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL)`,
  ],
];

// Dropped in this order because entries refers to notebooks.
const TABLES = ["entries_fts", "entry_versions", "entries", "notebooks", "devices", "settings", "counters", "schema_versions"];
const CREATE_VERSIONS = "CREATE TABLE IF NOT EXISTS schema_versions (version INTEGER PRIMARY KEY)";

async function currentVersion(db: D1Database): Promise<number> {
  const row = await db.prepare("SELECT MAX(version) AS version FROM schema_versions").first<{ version: number | null }>();
  return row?.version ?? 0;
}

/** Creates or upgrades the tables. Safe to call from several requests at once. */
export async function ensureSchema(db: D1Database, sampleData: boolean): Promise<void> {
  await db.prepare(CREATE_VERSIONS).run();
  for (let version = (await currentVersion(db)) + 1; version <= MIGRATIONS.length; version++) {
    try {
      // The version row goes first: if another request already ran this step, the whole batch rolls back.
      await db.batch([
        db.prepare("INSERT INTO schema_versions (version) VALUES (?)").bind(version),
        ...MIGRATIONS[version - 1]!.map((sql) => db.prepare(sql)),
      ]);
    } catch (error) {
      if ((await currentVersion(db)) < version) throw error;
    }
  }
  if (sampleData) await addSampleData(db);
}

/**
 * Erases the diary, its history and every phone's access. Dropping the tables, rather than deleting
 * rows, keeps a large diary within the hosting plan's daily write limit.
 */
export async function eraseEverything(db: D1Database): Promise<void> {
  const rev = await db.prepare("SELECT value FROM counters WHERE name = 'rev'").first<number>("value");
  await db.batch(
    [
      ...TABLES.map((table) => `DROP TABLE ${table}`),
      CREATE_VERSIONS,
      ...MIGRATIONS.flatMap((statements, i) => [...statements, `INSERT INTO schema_versions (version) VALUES (${i + 1})`]),
      // Revisions never go backwards, so nothing saved elsewhere can be mistaken for current.
      `UPDATE counters SET value = ${(rev ?? 0) + 1} WHERE name = 'rev'`,
    ].map((sql) => db.prepare(sql)),
  );
}

const DAY = 86_400_000;
const SAMPLES = [
  { id: "sample-1", daysAgo: 0, title: "Slow Sunday", content: "Made pancakes and read by the window. #home #gratitude", notebook: "default_personal" },
  { id: "sample-2", daysAgo: 2, title: "Lighthouse walk", content: "Walked out to the lighthouse with Robin. Windy, and worth it. #walks", notebook: "default_personal", place: "Example Point", photos: 2 },
  { id: "sample-3", daysAgo: 5, title: "Garden planner idea", content: "An app that works out what to plant each month.\n\n- [ ] Sketch the calendar\n- [ ] List ten vegetables\n\n#ideas", notebook: "default_ideas" },
  { id: "sample-4", daysAgo: 12, title: "What went well", content: "Asked for help earlier than usual, and the week was lighter for it. #reflection #gratitude", notebook: "default_reflections" },
  { id: "sample-5", daysAgo: 40, title: "Old packing list", content: "Tent, stove, warm socks. #camping", notebook: "default_personal", archived: true },
];

async function addSampleData(db: D1Database): Promise<void> {
  if (await db.prepare("SELECT 1 FROM entries LIMIT 1").first()) return;
  const now = Date.now();
  const notebook = db.prepare("INSERT OR IGNORE INTO notebooks (id, name, description, is_default) VALUES (?, ?, ?, ?)");
  const entry = db.prepare(
    `INSERT OR IGNORE INTO entries
      (id, title, content, notebook_id, tags, created_at, updated_at, location_name, photo_count, is_archived, rev, last_edited_by)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8, ?9, 0, 'owner')`,
  );
  await db.batch([
    notebook.bind("default_personal", "Personal", "Made-up sample notebook", 1),
    notebook.bind("default_ideas", "Ideas", "Made-up sample notebook", 0),
    notebook.bind("default_reflections", "Reflections", "Made-up sample notebook", 0),
    ...SAMPLES.map((s) =>
      entry.bind(s.id, s.title, s.content, s.notebook, JSON.stringify(extractHashtags(s.content)), now - s.daysAgo * DAY, s.place ?? null, s.photos ?? 0, s.archived ? 1 : 0),
    ),
  ]);
}
