# Diary Sync, Stage 1 Implementation Plan

**Goal:** Fix two data-safety problems in the app, and run a private server with made-up entries that Claude Duet can read and write through a custom connector.

**Architecture:** One Cloudflare Worker in `server/` is both the OAuth server and the MCP server. Entries live in D1 (SQLite) and OAuth state lives in KV. The phone app is not connected to it in this stage.

**Tech Stack:** Kotlin, Room and Robolectric in the app. TypeScript, Workers, D1, `@cloudflare/workers-oauth-provider`, `@modelcontextprotocol/sdk` and Vitest on the server.

## Global Constraints

- The app stays offline: no `INTERNET` permission in this stage.
- The server holds made-up entries only.
- Claude gets no tool that deletes or archives entries, or changes notebooks.
- Every edit by Claude keeps the previous version, and is refused if the entry changed since it was read.
- A repeated create request does not create a second entry.
- Only a client that returns to `https://claude.ai/api/mcp/auth_callback` can be authorized, and only with the owner key.

## Review Focus

- Search text with quotes or operators (`"`, `AND`, `*`): treated as plain words, never an error.
- Two edits based on the same revision: one succeeds, the other is told to read the entry again.
- A replacement whose old text appears twice, or not at all: refused, entry unchanged.
- Missing or short owner key in hosting settings: sign-in refused, never open.
- Tags that are not hashtags in the text: kept when the text is edited.

## Tasks

- [x] **1. CI and app fixes.** Add the missing Gradle wrapper so CI runs. `EntryDao.getAllEntriesIncludingArchived()` feeds `getExportData()`. `NotebookDao.insertNotebook` becomes `@Upsert`. Test: `DiaryRepositoryTest` (Robolectric, in-memory Room) covers an archived entry in an export and renaming a notebook that has entries.
- [x] **2. Storage.** `server/src/schema.ts` (`ensureSchema(db, sample)`), `server/src/tags.ts` (`extractHashtags(text)`, same rules as the app) and `server/src/store.ts` (`DiaryStore`). Test: `store.test.ts`.
- [x] **3. MCP tools.** `server/src/tools.ts` (`buildServer(store)`): `list_notebooks`, `list_entries`, `search_entries`, `get_entry`, `create_entry`, `append_to_entry`, `edit_entry`.
- [x] **4. Sign-in and routing.** `server/src/authorize.ts` and `server/src/index.ts`. Test: `server.test.ts` runs the full OAuth flow and then calls the tools.
- [x] **5. Setup guide and CI job.** `server/README.md`, plus a `server` job in `build.yml`.

Later stages: the phone sync API with pause and erase controls, then the connected edition of the app.
