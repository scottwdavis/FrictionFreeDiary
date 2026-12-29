# Diary server

A small private server that lets Claude read and write a synced copy of the diary through a custom connector. It runs on Cloudflare's free plan.

**Stage 1:** it holds made-up entries only. The app doesn't connect to it yet.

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

Anyone with the owner key can connect their own Claude account to the diary. To replace it, change the secret. Connections that already exist keep working until they are removed.

## Develop

```bash
npm ci
npm run typecheck
npm test
cp .dev.vars.example .dev.vars && npm run dev
```
