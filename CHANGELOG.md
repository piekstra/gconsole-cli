# Changelog

## 0.5.0 — unreleased

Commands work with no window, so none of them takes the keyboard from whoever is typing.

**Changed**

- Chrome runs with `--headless=new`, which reads the profile's saved sign-in. The older headless
  mode did not, which is why gconsole used a window until now.
- A window opens only for a step the owner does in it: `auth login`, and `consent create` without
  `--dry-run`. macOS can still bring it forward as it opens, so ask the owner first.

**Added**

- `browser start --window`, for a step the owner does by hand. `browser start` has no window.
- `browser front`, `auth login` and `consent create` say so when Chrome runs without a window:
  `browser stop` it first.
- SIGTERM and a closed terminal stop the command's Chrome, as Ctrl-C does. A command that finds
  one already running without a window says so, and how to stop it.

## 0.4.0 — unreleased

No command takes the keyboard from whoever is typing.

**Added**

- `browser front` brings the profile's window forward, on the tab the owner has to act in. It is
  the only command that does, for an owner who has said they are ready.

**Changed**

- Chrome starts with no window and opens its first one in the background. It used to open with a
  window of its own, which Chrome shows as the active one. A profile that restores its last tabs
  has them set aside while Chrome runs, and put back when it stops: restoring them comes forward.
- `auth login` opens the sign-in behind the other windows, and names `browser front`.
- `consent create` leaves the window where it is at the policy step.

**Breaking**

- `browser start --focus` exits 2 and names `browser front`. It never did anything when Chrome was
  already running.

## 0.3.1 — unreleased

**Fixed**

- The first command after Chrome starts no longer fails with "Chrome did not answer Page.navigate
  in time". Chrome answers `Page.navigate` only once the navigation commits, which on a cold start
  can take more than 10 s; that answer now shares the page load's own deadline (45 s for the
  console, 45 s for `auth login`) instead of a quick call's 10 s.

## 0.3.0 — unreleased

Profiles are cli-common's (v0.57.0, up from v0.39.1). `branding set` of 0.2.0 takes `--profile` and the project rule like the other account commands. Every command that uses a sign-in names a
profile that has been added, with `--profile <NAME>`; no variable picks a profile, an account or a
project.

**Breaking**

- A profile is added before its first sign-in: `gconsole profiles add <NAME>`, then
  `gconsole --profile <NAME> auth login --account <EMAIL>`. `auth login` no longer makes one.
- `$GCONSOLE_PROFILE`, `$GCONSOLE_ACCOUNT` and `$GCONSOLE_PROJECT` are no longer read. The project
  comes from `--project`, else the profile's `project` setting; with neither, a command that needs
  one exits 2 before Chrome starts.
- A profile's settings take `--profile`: `gconsole --profile <NAME> config set
  account|project|dir|port <VALUE>`. The keys of 0.2 and earlier, `profiles.<name>.<key>`, are refused with
  the new form named.
- `profiles list` is cli-common's (`profile-list/v1`): names only. A profile's settings are in
  `gconsole --profile <NAME> config show` (`config-profile/v1`: `settings`, and what the folder and
  port come to under `computed`, or a `problem`). `config show` without `--profile` stays the
  whole file (`config/v1`).
- Profile names are 1 to 32 lowercase letters, digits, `-` or `_`. A profile of 0.2 or earlier whose name has
  capitals or a `.` is renamed on the first run of 0.3.0 to its lowercase form, every other
  character a `-` (`Household` to `household`, `me.work` to `me-work`), keeps its Chrome folder
  and sign-in, and the run says so, also with `--quiet`. One whose new name is taken stops with
  the way to rename it in the file. `config path` and `config show` rename nothing: they show the
  file as it is and say what the next command will rename.
- A Chrome folder under `~/.local/share/gconsole/profiles` that no profile names is no longer a
  profile. `profiles leftovers` lists it; only `profiles leftovers --remove` deletes it.
- `auth logout --forget` clears the profile's settings and keeps it listed; `profiles remove`
  drops it. `config set|unset profiles.<name>.<key>` names the command that replaced it, and
  `config unset profiles.<name>` names `profiles remove <name>`.
- `profiles`, `config path`, `info`, `completions` and `self-update` refuse `--profile`.

**New**

- `profiles add|rename|remove|leftovers`. A profile added now keeps its Chrome folder under its
  storage name (`<name>.<16 hex digits>`), so a rename moves nothing; a profile from 0.2 or earlier keeps its
  folder `<name>`. `profiles add <NAME>` takes over a folder `<NAME>` that no profile names, sign-in
  kept, and says so. `profiles remove` stops the profile's Chrome and deletes its folder.
- A per-profile `project` setting.

Profiles in a config of 0.2 or earlier read as they are, the file already having the shape cli-common reads,
but for names it does not take (above).

**Callers on the maintainer's machine**, none changed by this release (piekstra/claude-plugins):

| Caller | What changes for it |
|---|---|
| `google-cloud-console` skill | its sign-in line becomes `profiles add` then `--profile <NAME> auth login`; it no longer needs to warn about `GCONSOLE_PROFILE` |
| `social-launch` skill, `references/youtube.md` | its sign-in line, as above |
| `medical-records` skill, `app-access` | its table names `clients origins add` and `clients redirects add` without `--profile` |
| `browser-explore` skill, `browser-handoff` | none: it passes `--profile` |
| `oauth-app.mjs` | none: it reads `browser status --json` |
| cli-mcp `gconsole_cli` | passes `--profile` when the model gives one |

### Rolling back to 0.2.0

1. Copy `~/.config/gconsole/config.json`: 0.2.0's `config set|unset` and `auth login` rewrite it
   without the storage names and the `project` settings.
2. Install 0.2.0. Profiles from 0.1 and 0.2 and taken-over folders work as before. A profile added
   with 0.3.0 has its Chrome folder under its storage name, which 0.2.0 does not know: it looks in
   `<name>` and finds no sign-in there.

**Way back to 0.3.0**: put the copied config back, then install it.
