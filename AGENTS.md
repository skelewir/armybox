# armybox (Windows fork): rules for agents

## Status: complete rewrite

This repository is a complete rewrite. It started as a fork of
quinnjr/armybox, but all code here is now owned by this project.

- Do not keep upstream behavior, layout or code style for its own sake.
  Upstream is not a reference for correct behavior.
- Fix, refactor or delete code when the task needs it. Remove dead code;
  do not only report it.
- Correct behavior comes from: 1) POSIX.1-2017, 2) BusyBox, 3) GNU tools
  (to break ties). Record each intentional difference from BusyBox in
  `tests/busybox_compat.rs` (see below).
- Keep the binary small (`opt-level = "z"`, LTO, `panic = "abort"`,
  `#![no_std]`). Add no dependencies. Measure the size of
  `target/release/armybox.exe` before and after a change.

## Build and test (Windows, branch win32-native)

- Build: `cargo build-windows` (cargo alias).
- Unit and POSIX tests:
  `cargo test --release --no-default-features --features windows --lib --test posix_tests`
- All tests (the property tests take about 6 minutes): add `--tests`.
- BusyBox comparison: set `BUSYBOX` to a busybox-w32 binary, then run
  `cargo test --release --no-default-features --features windows --test busybox_compat`.
  Without `BUSYBOX` the test does nothing.
  - A case that starts with `? ` is a known difference. It prints but does
    not fail. When it starts to match BusyBox, the test fails: remove the mark.
  - Put a comment above each `? ` case that says why it differs.
- Linux must still compile:
  `cargo check --release --tests --target x86_64-unknown-linux-gnu`.
- `cargo fmt` and `cargo clippy --release --no-default-features --features windows`
  must give no warnings.

## Facts about the code

- `crates/wlibc` is a POSIX layer over UCRT and kernel32. On Windows it is
  the `libc` crate. It emulates SIGPIPE (exit 141 on a broken pipe),
  directory fds, `stat`/`lstat`, `realpath`, `utimes` and `isatty`.
- `src/applets/regex.rs` is the regex engine for grep and sed. Patterns
  are UTF-8. Classes compile to UTF-8 byte ranges. A lazy DFA answers yes/no
  questions (`is_match`, `find_line`). The Pike VM gives captures (sed, `-o`)
  and `-w`.
- `src/applets/text/grep.rs` searches whole blocks, as ripgrep does:
  - literal prefilters (rarest byte pair, SSE2)
  - literals with gaps for ASCII classes
  - one-pass search for alternations
  - a DFA run over many lines
  - `-v` in bulk
  Compare speed with `rg` on a large file (hyperfine).
- Path separators: use `io::is_sep`, which accepts `/` and `\` on Windows.

## Pitfalls on Windows

- Do not add files whose names Windows does not allow (for example names
  with `:`). Git cannot check them out on Windows.
- An agent "worktree" tool can start from `main`, not from this branch.
  Make worktrees yourself: `git worktree add ../armyboxw-wt/NAME -b fix/NAME HEAD`.
- Windows Defender scans a new exe in its first runs. Before you measure
  speed, run the new binary a few times or use a large warm-up.
- The applet name comes from argv[0] or from the first argument. A copy of
  the binary must be named `armybox.exe` (or an applet name).
- busybox-w32 expands `*` in arguments itself. Set `BB_GLOBBING=0` when
  you compare outputs.

## Cursor rule: `.cursor/rules/posix-compliance.mdc`

_POSIX compliance standards for armybox applets_

Applies to: `["src/applets/**/*.rs", "src/**/*.rs"]`

# POSIX Compliance Requirements

All armybox applets MUST be 100% POSIX.1-2017 (IEEE Std 1003.1-2017) compliant.

## Core Principles

1. **All POSIX-specified options must be implemented** - Every option defined by POSIX for a utility must be supported with the exact behavior specified.

2. **Exit codes must follow POSIX standards**:
   - 0 = Success
   - 1 = General errors (file not found, permission denied, etc.)
   - 2 = Incorrect usage (invalid options, missing operands)
   - Other codes as specified by individual utility standards

3. **Error messages must go to stderr** - Never write error messages to stdout.

4. **Standard input/output behavior**:
   - When no file operands are given, read from stdin
   - "-" as a filename means stdin/stdout
   - Support reading from multiple files when applicable

## Required Options by Category

### File Test Operators (test/[)
Must support all POSIX primaries:
- -b, -c, -d, -e, -f, -g, -h/-L, -k, -n, -p, -r, -s, -S, -t, -u, -w, -x, -z
- -O, -G (owned by effective UID/GID)
- -nt, -ot, -ef (file comparisons)
- ! (negation)

### Text Utilities
- grep: Must support -E, -F, -v, -c, -i, -l, -n, -q, -s, -x
- sed: Must support s, d, p, a, i, c commands and address ranges
- tr: Must support -c, -C, -d, -s and all POSIX character classes
- sort: Must support -b, -d, -f, -i, -k, -n, -r, -t, -u
- cut: Must support -b, -c, -d, -f, -s

### File Utilities
- ls: Must support -a, -A, -C, -d, -F, -i, -l, -p, -R, -r, -S, -t, -1
- cp: Must support -f, -i, -p, -R/-r
- rm: Must support -f, -i, -r/-R
- mkdir: Must support -m, -p
- chmod: Must support symbolic and octal modes

### Character Classes
All POSIX character classes must be supported in tr, grep, etc:
[:alnum:], [:alpha:], [:blank:], [:cntrl:], [:digit:], [:graph:],
[:lower:], [:print:], [:punct:], [:space:], [:upper:], [:xdigit:]

## Implementation Guidelines

When implementing or modifying applets:
1. Reference the POSIX specification for the utility
2. Ensure all mandatory options are implemented
3. Test with standard POSIX test cases
4. Verify exit codes match specification
5. Check error output goes to stderr

## References

- POSIX.1-2017: https://pubs.opengroup.org/onlinepubs/9699919799/
- Shell & Utilities: https://pubs.opengroup.org/onlinepubs/9699919799/utilities/contents.html

