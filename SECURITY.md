# Security

## What gconsole holds

- **A Chrome profile per Google account** (`~/.local/share/gconsole/profiles/<name>`, mode 0700):
  Chrome's own store of the account's cookies, encrypted at rest by Chrome (on macOS with the
  "Chrome Safe Storage" keychain key). gconsole never reads a cookie out of it. `auth logout`
  removes it.
- **A config file** (`~/.config/gconsole/config.json`): profile names, the Google account address
  of each, folders and ports. No secret.

gconsole stores no token and reads nothing from the keychain itself.

## While Chrome runs

Chrome's DevTools port (127.0.0.1, a port derived from the profile's path) has no authentication:
any process on the machine can drive the signed-in account while it is open. gconsole starts Chrome
for one command and stops it when the command ends, Ctrl-C included. `browser start` and
`auth login --keep-open` leave it running on purpose; `browser stop` ends it.

## Secrets

Requests to the console's internal API are made from inside the signed-in page. The page removes
every field whose name mentions a secret, and any value shaped like a client secret, before the
answer leaves it. Creating an OAuth client, whose answer carries its new secret, is not supported.

## Reporting

Report a vulnerability privately through GitHub's private vulnerability reporting on this
repository.
