# gconsole

Unofficial; not affiliated with or endorsed by Google.

A command line for the Google Cloud console settings that have no public API:

| Setting (Google Auth Platform) | Commands |
|---|---|
| Cloud setup | `project create`, `api enable`, `consent create` |
| Test users (Audience) | `test-users list`, `test-users add`, `test-users remove` |
| User type, publishing status, test-user cap (Audience) | `audience show`, `audience publish`, `audience unpublish` |
| Scopes (Data access) | `scopes list`, `scopes add` |
| App name, support email, links, authorized domains (Branding) | `branding show`, `branding set` |
| OAuth clients' JavaScript origins and redirect URIs (Clients) | `clients create`, `clients list`, `clients show`, `clients origins add\|remove`, `clients redirects add\|remove` |

Use `gcloud` for IAM and billing.

## How it works

Google refuses scripted sign-ins, so the owner signs in once, in a dedicated Chrome profile: real
Chrome, with a window and a DevTools port on 127.0.0.1. Each command then opens a background tab on
the console in that profile and makes the same requests the console's own pages make, from inside
the page. The session stays in Chrome: the CLI never reads a cookie or a token, and the page
removes every secret field from an answer before the CLI sees it. Every write is read back, and a
write that does not show in the read-back fails (exit 5).

Chrome is started for the command and stopped when it ends, because its DevTools port has no
authentication: while it runs, any process on the machine can drive the signed-in account.

No command takes the focus: Chrome starts with no window and opens one in the background, and its
tabs open there. `browser front` alone brings the window forward, for a step the owner has to do.

Not headless: headless Chrome on macOS cannot decrypt the profile's saved cookies, and the account
looks signed out.

## Install

```sh
git clone https://github.com/piekstra/gconsole-cli && cd gconsole-cli && make install
```

Needs Google Chrome (`/Applications/Google Chrome.app` on macOS, or `GCONSOLE_CHROME` naming the
binary). macOS and Linux.

## Sign in

```sh
gconsole profiles add work
gconsole --profile work auth login --account owner@example.com
```

Each Google account is a profile, added once with `profiles add`. A Chrome window opens on Google's sign-in. The owner signs in there (password and second step);
the CLI reads only the tab's address and reports signed in once the console loads. The window opens behind the others;
`gconsole --profile work browser front` brings it forward when the owner is ready. The profile
keeps the sign-in; Google may ask again after some days. `gconsole --profile work auth status` checks it.

Profile names are 1 to 32 lowercase letters, digits, `-` or `_`; a profile of gconsole 0.2 or earlier with
another name is renamed to its lowercase form on the first run, folder kept. A profile's Chrome
folder is `~/.local/share/gconsole/profiles/<storage name>`, owner-only: a
profile added with 0.3.0 or later is stored as `<name>.<16 hex digits>`, and a profile from 0.2 or earlier
under its name. `profiles rename` moves no folder; `profiles remove` stops the profile's Chrome
and deletes its folder. A folder there that no profile names may hold a sign-in made by hand: no
command deletes it but `profiles leftovers --remove`, and `profiles add <NAME>` takes over
`<NAME>`'s folder, sign-in kept, and says so. A profile folder made by the google-cloud-console
skill's `gcc.sh` can be used as is: `gconsole --profile <NAME> auth login --dir <folder> --account
<email>`. Both derive the same DevTools port from the folder's path. Temporary folders (`/tmp`, `/var/folders`,
`$TMPDIR`) and paths with spaces are refused.

## Use

```sh
gconsole --profile work test-users list --project demo-project-1
gconsole --profile work test-users add --project demo-project-1 someone@example.com --dry-run
gconsole --profile work test-users add --project demo-project-1 someone@example.com --force
gconsole --profile work audience show --project demo-project-1 --json
gconsole --profile work clients list --project demo-project-1
gconsole --profile work clients redirects add --project demo-project-1 1234-demo https://app.example.com/callback --force
gconsole --profile work branding set --project demo-project-1 --home-page https://app.example.com/ \
  --privacy-policy https://app.example.com/privacy --authorized-domain example.com --dry-run
```

- `--json` on every command: one JSON document on stdout, tagged `"schema": "<name>/v1"`.
- Writes take `--dry-run` (show the change, send nothing) and `--force` (skip the prompt;
  required without a terminal, otherwise exit 6).
- Publishing status is the project owner's decision: `audience publish` and `unpublish` exit 6
  unless `--owner-approved` is given.
- A test user must be a Google Account, Google Workspace or Cloud Identity account; other
  addresses are refused before anything is written (exit 2). In production Google keeps no test
  users, and the list returns unchanged on going back to Testing.
- `branding set` changes only the fields it is given: `--app-name`, `--support-email`, `--home-page`,
  `--privacy-policy`, `--terms` (an empty value clears a link), `--authorized-domain` (adds; the
  others stay) and `--remove-authorized-domain`. It shows each field's old and new value, sends
  only what differs, and reads the branding back. A link off the authorized domains is a warning.
- Google accepts publishing only once Branding is complete (home page and privacy policy on an
  authorized domain).
- Use `consent create` before changing branding, scopes or the audience.
- A client change can take 5 minutes to a few hours to apply at Google.
- `--profile <NAME>` is required by every command that uses a sign-in, and the profile must have
  been added (`profiles add`). There is no default profile, a lone profile is never picked, and
  no variable names one: without it the command exits 2 and lists the profiles there are.
  `profiles …`, `config path`, `config show` (the whole file), `info`, `completions` and
  `self-update` need none, and refuse one where they act on none.
- Commands on an existing project use `--project <ID>` or the profile's project setting and exit
  2 if both are missing. `project create` takes no project ID and returns the assigned ID. `--account` (default: the account recorded at sign-in) names the Google
  account. No variable sets either.
- A profile's settings: `gconsole --profile <NAME> config set account|project|dir|port <VALUE>`.

## Set up an app

These commands use the English console on Unix. Put a trusted standalone Node 22+
executable at `~/.local/state/gconsole-runtime/bin/node` and install the form driver with
`npm install --prefix ~/.local/state/gconsole-runtime --ignore-scripts --no-bin-links playwright-core`. Tested with version 1.66.0.
Use a private directory. Symlinks, paths writable by other users and macOS ACL allow entries are refused.

Project names can contain up to 100 UTF-8 bytes. The initial duplicate check needs one
page of Resource Manager results. Verification of a reserved ID searches up to 20 pages.
If the initial list spans multiple pages and no submission is pending, check for duplicates
before creating a project manually. For a pending submission, use reconciliation below.
Choose a support address offered in Chrome's User support email list, such as the
signed-in account or an eligible group it manages. This also sets the developer contact.

Run one command at a time. Preview each step, then replace `--dry-run` with `--force` to
apply it. Use the project ID returned after creation for the remaining steps.

```sh
gconsole --profile demo project create --name "Example app" --dry-run
gconsole --profile demo api enable --project demo-project drive.googleapis.com --dry-run
gconsole --profile demo consent create --project demo-project --app-name Demo --support-email owner@example.com --dry-run
gconsole --profile demo scopes add --project demo-project https://www.googleapis.com/auth/drive.file --dry-run
gconsole --profile demo clients create --project demo-project --type web --name Demo --origin https://app.example.org --redirect https://app.example.org/auth --dry-run
```

Consent defaults to External. Use `--internal` for an organization. The owner has 15 minutes
to review the policy and press Create in Chrome. Use `branding set` for links and domains.
Client names are limited to 100 UTF-8 bytes. For `--type desktop`, omit origins and redirects. **The dialog closes without saving the secret.**
Use the console manually if you need the one-time secret. On exit 5 check the console before
retrying, especially after creating a project or client. A pending client or project marker in the
profile prevents a second submission while the list catches up. Repeat the preview to check the client or
project ID. A preview leaves the marker in place. Repeat with `--reconcile --force`
instead of `--dry-run` to confirm a match and clear the marker without submitting
another creation. Only remove a marker manually after checking in Chrome that the
original creation failed.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | done |
| 2 | usage: no `--profile`, a bad address, origin, URI, link or domain, an unknown flag or missing setup runtime |
| 3 | not signed in: run `gconsole --profile <NAME> auth login` |
| 4 | not found: the project, or no client matches |
| 5 | the form changed, the console refused, or a write did not read back |
| 6 | confirmation required: `--force`, or `--owner-approved` for publishing |

## License

Copyright (C) 2026 Caleb Piekstra. Licensed under the GNU Affero General Public License, version 3
only (AGPL-3.0-only); see LICENSE.
