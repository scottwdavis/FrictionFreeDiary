# FrictionFree Diary for the PC

A Windows app, written in Rust, that stays in sync with the diary on your phone through [your own server](../server/README.md).

## Start using it

1. Connect your phone to the server first, in the connected edition of the phone app.
2. Get `frictionfree-diary.exe` from the latest **PC app** run under the repository's **Actions** tab, and put it anywhere you like. There is nothing to install. Windows may warn about it, because it isn't signed.
3. Open it, and enter the server's address and your owner key. Your diary then downloads.

It needs the WebView2 runtime, which Windows 11 includes.

## What to know

- **It works offline.** The PC has its own copy of the diary. It syncs a few seconds after a change, every minute while it is open, and when it closes.
- **If an entry changes on both devices,** the last one to sync wins, and the other text is kept under **Earlier versions**. An edit always wins over a deletion.
- **The copy is encrypted** with SQLCipher. Its key is in Windows Credential Manager, so anyone signed in to your Windows account can open the diary. The app has no lock of its own.
- **Photos stay on the phone.** The PC shows how many an entry has.
- **Only on the phone for now:** adding photos, importing, exporting, deleting notebooks, pausing Claude's access and erasing the online copy.

The diary is in `%LOCALAPPDATA%\FrictionFreeDiary`.

| Key | What it does |
| --- | --- |
| Ctrl+N | New entry |
| Ctrl+E, or double-click | Edit |
| Esc | Finish editing |
| Ctrl+F | Search |
| Ctrl+B, Ctrl+I | Bold, italic |

## Develop

The code that isn't about the window is a library, so it can be tested alone: `store.rs` is the encrypted file, `sync.rs` the sync rules, `api.rs` the server and `worker.rs` the timing. The window is in `src/ui`, and uses [Dioxus](https://dioxuslabs.com).

```bash
cargo test
cargo build --release
```

On Windows, building SQLCipher needs [Strawberry Perl](https://strawberryperl.com) and NASM. On Linux, it needs `libwebkit2gtk-4.1-dev` and `libxdo-dev`.

To test against the real server code, run it with `npm run dev` in `server/`, and set `DIARY_TEST_SERVER=http://127.0.0.1:8787` and `DIARY_TEST_KEY` to its owner key. The test erases that server's diary when it finishes, so never point it at your own.

To try the app without touching your own diary, set `FRICTIONFREE_DIARY_DIR` to another folder.
