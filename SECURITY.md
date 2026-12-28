# Security

## What gconsole holds

- **A Chrome profile per Google account** (`~/.local/share/gconsole/profiles/<storage name>`,
  mode 0700): Chrome's own store of the account's cookies, encrypted at rest by Chrome (on macOS
  with the "Chrome Safe Storage" keychain key). gconsole never reads a cookie out of it. `auth
  logout` and `profiles remove` delete it; a folder no profile names is deleted only by
  `profiles leftovers --remove`.
- **A config file** (`~/.config/gconsole/config.json`): profile names and storage names, and per
  profile the Google account address, Cloud project, folder and port. No secret.

Which account and which project a command acts on come from its own flags and the named
profile's settings: no environment variable picks a profile, an account or a project. The setup commands
run Node and playwright-core from a dedicated `~/.local/state/gconsole-runtime` folder.
They control the signed-in browser. Install trusted copies only. The command clears the
child environment and checks ownership, permissions and symlinks before loading code.
A pending client marker encodes the project and client name in its filename and holds no content.
Project markers store only the proposed ID. Rust owns the setup tab and closes it
when the helper exits, including after a timeout.

gconsole stores no token and reads nothing from the keychain itself.

## While Chrome runs

Chrome's DevTools port (127.0.0.1, a port derived from the profile's path) has no authentication:
any process on the machine can drive the signed-in account while it is open. gconsole starts Chrome
for one command and stops it when the command ends, Ctrl-C, SIGTERM and a closed terminal
included. It has no window, so one left behind by a SIGKILL or a crash shows nothing on the screen:
the next command on the profile says it is still running, and `browser status` shows it. `browser start` and
`auth login --keep-open` leave it running on purpose; `browser stop` ends it.

## Secrets

Requests to the console's internal API are made from inside the signed-in page. The page removes
every field whose name mentions a secret, and any value shaped like a client secret, before the
answer leaves it. Client creation uses the console form. Google displays the new secret in Chrome.
The helper closes that dialog without reading its contents or requesting a download.
Do not record the window during setup.

## Reporting

Report a vulnerability privately through GitHub's private vulnerability reporting on this
repository.
