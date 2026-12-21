# Contributing

Thanks for looking. barnowl is small on purpose; the rules below keep it
that way.

## Build and test

The pure core runs on any host with stable Rust:

```bash
cargo +stable fmt --all --check
cargo +stable clippy -p barnowl-core --target x86_64-unknown-linux-gnu --all-targets -- -D warnings
cargo +stable test -p barnowl-core --target x86_64-unknown-linux-gnu
cargo +stable run -p barnowl-core --example replay --target x86_64-unknown-linux-gnu
python3 -m unittest discover -s tools -p "test_*.py"
```

(On Windows use `--target x86_64-pc-windows-msvc`.) Set `PROPTEST_CASES=5000`
to make the property tests search harder.

The firmware needs the Xtensa toolchain (`espup install --targets esp32`) and
builds with `cargo build --release`. CI runs all of the above, plus the
firmware build, on every push.

## Ground rules

- **Decisions go in `core/`.** A threshold, a window, a format or a parser is
  host-testable code in `barnowl-core`, with a test. The firmware moves bytes.
- **`core/` stays `no_std`, dependency-free and without `unsafe`.**
  Dev-dependencies for tests are fine.
- **Flash is written only before the radio starts.** See
  [docs/design.md](docs/design.md#3-decisions).
- **The persisted formats are a contract.** Never renumber a flag bit or
  move a field. A new layout gets a new magic, and the old one is still read
  (see `Stats::decode`).
- **No number without data.** A current, an autonomy or an accuracy goes in
  the README only if the repository holds the measurement behind it;
  otherwise it says "estimated" or "not yet measured".
- **Battery behaviour changes are flagged.** Anything that changes how the
  station sleeps, measures the cell or picks its mode says so in the pull
  request and stays marked as not tested on a board until it has been.
- Code, documentation and API identifiers are in English; text on the screen
  and in the API messages is Spanish.

## Pull requests

One topic per branch, named `<type>/<ID>-<summary>` (`fix/`, `feat/`, `docs/`,
`test/`, `ci/`, `hw/`, `chore/`, `release/`). Describe the change as before
and after, and say how it was verified: host tests, firmware build, or on a
board. Add a line under "Unreleased" in the CHANGELOG.
