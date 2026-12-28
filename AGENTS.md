# AGENTS.md

gconsole is a piekstra-family Rust CLI (cli-common, `piekstra-cli/1`) for the Google Cloud console
settings that have no public API. Unofficial; not affiliated with Google.

## Layout

| File | What it owns |
|---|---|
| `src/setup.rs` | Setup commands, validation, confirmation and read-back |
| `src/setup.mjs` | Embedded form driver using Node 22 and playwright-core from the private setup runtime |
| `src/main.rs` | the clap tree and dispatch |
| `src/commands/*.rs` | one module per noun |
| `src/api.rs` | the console's internal requests and the records read out of their answers |
| `src/console.rs`, `src/call.js`, `src/signatures.js` | the signed-in console tab, the page script that makes one request, and the one that reads GraphQL query signatures from the console's scripts |
| `src/page.rs`, `src/cdp.rs` | a tab over the DevTools protocol, and the protocol client |
| `src/chrome.rs` | finding, starting and stopping the profile's Chrome |
| `src/profile.rs` | profile folders, their rules and their DevTools port |
| `src/config.rs` | each profile's settings (cli-common `Profiles`): account, project, dir, port; the folder of a profile (`profile_of`: `dir`, else `<root>/<storage name>`) |
| `src/host.rs` | `profiles …` over cli-common's shared command (`ProfilesWithoutAdopt`): removal deletes the folder, leftovers are folders no profile names, `add` takes over an unnamed folder of its name |
| `src/plan.rs` | what a write changes, and the checks on addresses, origins, URIs, links and domains |
| `docs/api.md` | every request, how it was observed, and the traps |

## Rules

- **Never read, print, store or pass a client secret, cookie or token.** Requests run inside the
  page (`call.js`), which removes every key matching `/secret/i` and any value shaped like a
  client secret before returning. Records in `api.rs` are built from named fields only.
- **Never poll anything that can raise a dialog.** The sign-in wait reads only the tab's address
  at the browser level (`Target.getTargetInfo`), never the page.
- **Chrome is open only while working.** A command that starts Chrome stops it on exit, Ctrl-C
  included (`chrome::Running`). Only `browser start` and `auth login --keep-open` leave it running.
- **No window** (`Show::Nothing`, `--headless=new`) for anything the CLI does itself: a window can
  take the keyboard from whoever is typing. `Show::Window` only for a step the owner does in it.
  There, Chrome starts with `--no-startup-window` and every `Target.createTarget` is
  `background: true`; no `bringToFront` in `setup.mjs`. `browser front` (`chrome::front`) is the
  only way forward.
- **`--profile <NAME>` is required** on every command that uses a sign-in
  (`require_without_adopt`, first, before Chrome); no default, no variable. `--project` or the
  profile's `project` setting names the project; no variable does.
- **Never delete a Chrome folder no profile names** but through `profiles leftovers --remove`: it
  may hold a sign-in its owner made by hand.
- **Profiles**: no temporary folders, no spaces, owner-only, never a symlink; the port is
  `9400 + cksum(path) % 500`, the same as the google-cloud-console skill's `gcc.sh`.
- **Writes**: `--dry-run` and `--force`; the confirmation gate runs before Chrome starts; every
  write is read back and fails (exit 5) when the read-back does not show it.
- **A write sends only what changes**, as the console's own page does: `branding set` names only
  the fields that differ from the read, and sends nothing when none do.
- **Publishing status is the owner's decision**: refused without `--owner-approved`.
- **Client creation** uses only the UI. Close the dialog by button role. Never inspect its contents or download anything.
- **No personal data in the repository**: fixtures are invented (`tests/fixtures/README.md`), and
  `tests/no_personal_data.rs` scans every tracked file.
- **Tests are offline**: no test starts Chrome (`GCONSOLE_CHROME=/nonexistent/chrome`) or reaches
  Google.

## Testing against the live console

Use a Cloud project made for the purpose, never a real app's. Dogfood through the installed binary
(`make install`) across every command, `--json` and the error paths, then record what changed in
`docs/api.md`.

## Shipping

`make verify` is the gate (fmt-check, clippy, tests, smoke) and CI runs the same. Run `ppr check`
before every push, review with `cr` (`cr-direct-review`), merge on `piekstra-dev`'s approval.
Release by pushing a signed annotated tag `vX.Y.Z` matching `Cargo.toml`.
