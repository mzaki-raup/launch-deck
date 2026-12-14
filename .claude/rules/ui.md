# UI rules

Launch Deck has three surfaces, all quiet by design:

- **The tray**: the icon, its state, the menu and notifications, owned by
  `launchdeck-platform-win` on the agent's UI thread. Specs:
  [DESIGN §5.5](../../docs/DESIGN.md#55-tray-notifications-and-session-events)
  and [§13.3](../../docs/DESIGN.md#133-the-daily-error-digest).
- **The settings app**: egui in its own process (`--settings`), crate
  `launchdeck-settings`. Spec:
  [DESIGN §11](../../docs/DESIGN.md#11-settings-application).
- **The macro recorder**: the "Recording" overlay and the review table
  ([DESIGN §9.2](../../docs/DESIGN.md#92-input-macros)).

## The tray

- **The icon shows state**: idle, running, error since you last looked, vault
  locked, safe mode, keep-awake active. Each state has its own icon *and*
  tooltip text. Colour is never the only signal.
- **The menu** has:
  - Open Settings
  - Run Job ▸
  - Pause All
  - Lock Vault
  - Dismount All
  - Keep Awake ▸
  - Open Logs Folder
  - Exit

  An item that can't act right now, such as Lock Vault when the vault is
  already locked, is disabled, not hidden.
- **Notifications are tray balloons** (ADR-013). Clicking one opens the
  relevant settings page, filtered to the runs it is about.
- **Notifications are rate-limited.** That means the daily digest, opt-in
  per-job failure notices, and at most one restart notice per 10 minutes.
  Launch Deck never nags.

## The settings app

- **One window**, with the pages in DESIGN §11. Every page and every control
  works in the dark and the light theme.
- **Rows line up.** Every row with more than one control lines them up on
  **one middle line**. Set the field height before the row opens, because egui
  fixes a horizontal row's height when it opens.
- **The right control for each value:**

  | Value | Control |
  |---|---|
  | on/off | a checkbox |
  | a fixed set (sync mode, runtime, conflict policy) | a dropdown |
  | a number in a range | a drag value or slider |
  | a duration | the shared duration field |
  | a schedule | the shared schedule editor |
  | a path | the file or folder picker, offering `{LD_DRIVE}` when the path is on the exe's drive |
  | a long list | a searchable list |

- **Every list and every operation has an empty, a loading and an error
  state**, and each one says something. Stale data is marked as stale.
- **Every destructive action has a confirmation** that says what will happen
  and whether it can be undone. That covers:
  - deleting a job, a vault entry or a recorded macro
  - restoring versions over current files
  - a force dismount
  - approving a plan the mass-deletion guard stopped
  - turning off "Start with Windows"
- **Sync plans are shown before they are applied.** A dry run shows the plan
  as counts by action, with a drill-down to the paths. The settings app never
  builds its own plan; it shows the agent's.
- **Secrets stay hidden** until the user clicks **Show**. They are never put
  on the clipboard automatically, and never left in a text field after the
  dialog closes.
- **Long-running work runs in the agent.** The settings app never runs a
  mount, a sync or a script itself. It asks the agent over IPC and shows
  progress.
- **Per-frame cost.** Never parse, query the DB, lay out a large list or
  compile a glob inside `ui()` without caching.

## The macro recorder

- **The overlay** is always visible while recording, says how to stop
  ("press the stop hotkey"), and shows a live step count.
- **The review table** is the user's chance to see what was captured before
  saving (DESIGN §9.2):
  - Every cell is editable: step, action, X, Y, monitor, delay before,
    repeat.
  - Steps can be added, deleted and reordered.
  - **Test** plays the macro once and **Pick** sets a coordinate.
  - Nothing is saved until the user clicks **Save**.
- **Warnings show next to the affected step**: a step over an elevated window
  (UIPI), and a monitor layout that differs from the recorded one.
- **The stop hotkey** is shown on the overlay and on the Macros page, and
  always works.

## Text

- **Casing.**
  - **Title Case** for button labels, menu and list items, setting names and
    page labels. Minor words stay lowercase.
  - **Sentence case** for tooltips, hints, placeholders, dialog bodies,
    notification text, empty states and validation messages.
- **One formatter.** Never format a date, time, duration, byte size or count
  by hand in more than one place. One formatter is shared by the tray, the
  notifications, the history and the logs page.
- **Truncation.** Paths and job names truncate in the middle with an ellipsis
  (`D:\Work\…\report.docx`). The app's own labels never truncate while there
  is room.
- **Error text names the thing and the next step**: "Couldn't mount
  work.hc: the drive letter W: is in use by another volume. Choose another
  letter in the job." Never a bare error code.

## DPI

- **Correct at 100 % to 250 % scaling.** The settings app scales through egui
  points. The tray icon comes in 16, 20, 24 and 32 px sizes.
- **The recorder and playback** work in physical pixels with the recorded
  monitor's DPI (DESIGN §5.4). The review table shows that monitor's
  coordinates, labelled with the monitor.

## Checking a screen

Tests are not enough. Run the app on a scratch data folder and look:

```bash
cargo run -p launchdeck -- --data-dir ./tmp-data
```

Every item below must hold before a page or a tray change is reported done.
Write what you actually checked in the ledger item's **App** box.

1. **Themes.** Dark and light.
2. **States.** Empty, loading, error, and the longest realistic path and job
   name.
3. **DPI.** 100 %, 150 % and 200 % at least, with nothing clipped or blurry.
4. **Guards.** Every destructive action shows its confirmation, and Cancel
   really cancels.
5. **Tray.** Each icon state seen; menu items enabled or disabled correctly; a
   notification appears and its click opens the right page.
6. **Idle cost.** With the settings app closed, Task Manager shows ~0 % CPU
   for the agent.
7. **Recorder** (when touched). Record, review, edit, test and save on a 100 %
   and a 150 % monitor, and on a second monitor if there is one. If there
   isn't, say the check was not made.
