# Contributing

1. `make verify` must pass: formatting, clippy with warnings as errors, the offline tests, and the
   smoke test.
2. Tests stay offline. A new console request gets an invented fixture in `tests/fixtures/` with the
   shape the console answered with (see `tests/fixtures/README.md`), and a test over it.
3. A new or changed console request is recorded in `docs/api.md`: the request, how it was observed,
   and anything that surprised.
4. No personal data and no credential in any tracked file, commit message or pull request.

Unofficial; not affiliated with or endorsed by Google.
