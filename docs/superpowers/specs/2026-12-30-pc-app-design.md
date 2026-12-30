# PC app design

**Goal:** A Rust version of the diary for Windows that stays in sync with the phone.

**Approach:** The PC is one more device on the existing sync API (`/sync/*`), so neither the phone app nor the server changes. It keeps a full encrypted copy and works offline.

## Choices

| Choice | Why | Instead of |
| --- | --- | --- |
| Dioxus, with everything but a short script in Rust | Writing is the point of a diary. The system web view brings spelling, emoji, undo and input methods that Rust's own text boxes lack | egui, iced, Slint |
| Sync through the existing server | It already holds the whole diary, and the phone already uses it | Direct sync over Wi-Fi, which needs both devices on |
| SQLCipher, with the key in Windows Credential Manager | Matches the phone's encryption | A password at every start |
| Save on every key press | Nothing typed can be lost | A save button or a delay |

## Sync rules that differ from the phone's

- **The phone goes first.** While the server has no notebooks, the PC sends nothing. Otherwise its records could replace the phone's when the phone first connects.
- **An edit beats a deletion,** in both directions.
- **An entry counts as open for a minute after the last key press,** not for as long as it is on the screen. A PC can stay on one entry for days.
- **Typing over a text that sync just replaced** is sent as a conflict, so the server keeps the other text.
- **Connecting again merges.** Entries that the server no longer has are sent as new, because the PC may hold the only copy.

## Not included

Photos (the server doesn't store them), import and export, deleting notebooks, pause and erase, and an app lock.
