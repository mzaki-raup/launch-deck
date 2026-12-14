---
description: Record a mistake in docs/GOTCHAS.md under the right heading, in the file's own style
argument-hint: "<what went wrong and what fixed it>"
---

# /gotcha

Mistake: $ARGUMENTS

1. **Check for an existing entry.** Grep `docs/GOTCHAS.md` for the symptom
   first. If an entry already covers it, sharpen that entry instead of adding a
   second one, and say which you chose.
2. **Pick the matching heading.** The existing ones are:
   - Git, Merges and Releases
   - Release Pipeline and Updater
   - Patch Scripts and Text Editing
   - Windows Environment and Build
   - Build and Dependency Gotchas (Rust)
   - Clippy and Lints
   - Tray, Startup and Supervisor
   - Settings App (egui)
   - Scheduler and Jobs
   - Vault and Secrets
   - Secure Mounts and Network Shares
   - Sync Engine
   - Script Macros and Child Processes
   - Input Macros
   - Logging
   - Storage and Config
   - Testing

   Add a new heading only if none of these fits, and say why.
3. **Write it in the file's own shape.**
   - A bold lead naming the trap, then the symptom as it actually appeared,
     then the fix.
   - One or two sentences, concrete, with the real error text or the real
     numbers.
   - Someone hitting this again should recognise it from the symptom alone.
   - Never paste a real password, path to a real vault, or other secret into
     the entry.
4. **Edit the file with the Edit tool.** Append the entry at the end of its
   section, matching the surrounding bullet style. Remove that section's
   "Nothing recorded yet." line if it is there.
5. **Follow up where needed.**
   - If the mistake also changed behaviour, add the `docs/CHANGELOG.md` line.
   - If it came out of a ledger item, reference that item (`BUG-0003`) in the
     entry.
   - If the trap deserves a fix that hasn't been scheduled yet, file it with
     `/task-new bug` rather than leaving it only as prose.
