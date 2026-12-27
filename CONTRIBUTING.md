# Contributing

Thanks for helping. Tilework moves real windows, so changes are checked carefully.

## Ground rules

- Read [docs/DESIGN.md](docs/DESIGN.md): it is the specification the code and the tests are measured against. If you change behaviour, change the document in the same pull request.
- Keep it simple: no new dependencies without a strong reason, no unrelated refactoring.
- Code, comments, commit messages and docs are in English. Use Conventional Commits (`feat:`, `fix:`, `docs:`, `test:`, `refactor:`).
- Every bug fix needs a regression test where feasible. The layout logic lives in `src/tree.rs` (pure, no Windows calls). Event handling in `src/app.rs` is tested against a simulated platform (the `Win` trait).

## Before you open a pull request

```
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

CI runs the same on Windows for every pull request.

There are also end-to-end tests (`src/app/e2e_tests.rs`): the real program tiles real windows of other processes on a hidden desktop, so nothing appears on yours and a running Tilework is not touched. They take about a minute, are not part of the normal test run or CI, and need a signed-in Windows session:

```
cargo test --locked e2e -- --ignored --test-threads=1
```

A hidden desktop has no foreground window, cursor or virtual desktops, so `src/seam.rs` (test builds only) stands in for those, for global shortcuts, Windows Snap and autostart. Check anything that depends on them by hand.
The [release runbook](docs/RELEASE.md) covers the native smoke test and installer verification.

## Testing safely

Do not test an experimental build on your real windows. Use `--dump` (read-only) or `--filter TEXT` with disposable test windows, and `--restore-snap` if Windows Snap stays off after a crash.

## Reporting bugs

Use the bug report template. Please attach the output of `tilework.exe --dump` and the relevant part of the log. Window titles are left out of the log by default; still check the files for private data before attaching them.
