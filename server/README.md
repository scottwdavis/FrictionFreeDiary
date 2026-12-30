# Diary server

A small private server that lets Claude read and write a synced copy of the diary through a custom connector. It runs on Cloudflare's free plan.

The connected edition of the app keeps it in sync. The server can read the entries, so they are not end-to-end encrypted, and what Claude reads goes to Anthropic. Photos stay on the phone.

## What Claude can do

List, search and read entries, write new ones, add to an entry, and edit one. The server keeps the previous version of every edit. It has no way to delete or archive entries.

## Set up

1. **Create the server.** In the [Cloudflare dashboard](https://dash.cloudflare.com/), go to **Workers & Pages**, choose to create an application from a Git repository, and pick this repository. Set:
   - Project name: `frictionfree-diary`
   - Root directory: `server`
   - Build command: leave empty
   - Deploy command: `npx wrangler deploy`

   The first deploy creates the database and the sign-in storage.
2. **Add the owner key.** Use a password manager to generate a random password of at least 40 characters and save it there. In the Worker's **Settings > Variables and Secrets**, add it as a **Secret** named `OWNER_KEY`. Don't put it in this repository or in a chat.
3. **Check it.** Open the Worker's address. It should say "Diary server is running" and show the connector address, which ends in `/mcp`.
4. **Connect Claude.** In Claude's settings, add a custom connector with that address. Leave the advanced options empty. Enter the owner key on the page that opens.

5. **Connect the phone.** Export a backup first. Then, in the connected edition of the app, open **Settings > Claude Access** and enter the Worker's address and the owner key. The whole diary is copied to the server.

6. **Connect a PC (optional).** The [PC app](../desktop/README.md) uses the same address and owner key. Connect the phone first.

Anyone with the owner key can connect their own Claude account or phone to the diary. To replace it, change the secret. Connections that already exist keep working until they are removed.

## How sync works

- The app syncs when it opens or closes, a few seconds after a change, and about once an hour in the background.
- If the phone and Claude change the same entry, the phone's version wins, and Claude's is kept under **Earlier versions**.
- An entry deleted on the phone disappears for Claude at once. Its text is erased from the server 30 days later.
- **Pause Claude's access** makes every tool refuse until it is turned off.
- **Erase the online copy** removes all entries, earlier versions and phone connections. Cloudflare can still restore the database for up to 7 days.

## Develop

```bash
npm ci
npm run typecheck
npm test
cp .dev.vars.example .dev.vars && npm run dev
```
