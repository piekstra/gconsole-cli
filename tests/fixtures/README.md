# Fixtures

Answers of the Cloud console's internal requests, in the shapes observed on
2026-11-28 (`docs/api.md` names each request). Every value is invented:

- projects are number `123456` and ids are absent;
- addresses are at `example.com`, `example.net` or `example.org`;
- client ids are `123456-demo…apps.googleusercontent.com`;
- names, times, operation ids and `eti` tokens are made up.

Keys, nesting, types, and null against absent follow the real answers. No
fixture holds a client secret, a cookie or a key: the page script removes
every key matching `/secret/i` before an answer leaves the page, and the
fixtures leave those keys out.

`tests/fixture_shapes.rs` reads each one through the same functions the
commands use. `tests/no_personal_data.rs` scans every tracked file,
these included.
