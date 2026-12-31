---
name: verify-twoup
description: "Check a change to Twoup the way a person or an agent would use it: the agent CLI, the desktop window and the website. Run doctor, drive the real surface, keep the evidence and clean up. Use before saying a change works."
---

# Verify Twoup

Run every command from the root of the checkout. Check the surfaces your change touches, keep the
evidence, and report what you ran and what it said, including what you could not check.

## Surfaces

| Surface | Code | Guide |
| --- | --- | --- |
| Agent CLI: `add`, `reply`, `setup`, `guide` | `src/cli.rs`, `src/setup.rs` | [`features/agent-cli.md`](features/agent-cli.md) |
| Desktop window | `src/main.rs`, `src/view.rs` | [`features/desktop-app.md`](features/desktop-app.md) |
| Website | `site/` | [`features/landing-site.md`](features/landing-site.md) |

## Commands

```bash
scripts/verify.sh doctor            # tools and files
scripts/verify.sh cli               # build, then add, reply and setup in throwaway folders
scripts/verify.sh site              # build the website, then run its tests
scripts/verify.sh clean --dry-run   # what clean would remove, and what other tasks left
scripts/verify.sh clean             # remove this task's evidence, once you no longer need it
```

For keys in the real window, `.claude/skills/verify-twoup/window.sh --help`; see
[`features/desktop-app.md`](features/desktop-app.md#keys-in-the-real-window).

`cli` is a smoke test. The Rust tests drive the window without a display. While you work, run the ones
for what you changed. On a pull request, a green `CI result` on the last commit counts as all of them;
without one, run them all:

```bash
touch src/main.rs tests/*.rs && cargo test --locked --no-fail-fast
```

## Building

- Where `heavy` is installed, run anything heavy through it, always with the same name for the same
  thing: `heavy twoup:build -- cargo build --locked`, `heavy twoup:test -- cargo test --locked --no-fail-fast`. It
  looks at the memory and processor of the moment and starts the command when there is room, next to
  others if they fit. Don't wrap it in `timeout` or `flock`. `verify.sh` already uses it: run that as it is.
- Without `heavy`, build with `-j4`, one heavy build of Twoup at a time, where `flock` exists:
  `flock ~/.cache/agent-scratch/heavy-build-twoup.lock -c 'cargo test --locked --no-fail-fast -j4'`.
- Give each checkout its own `CARGO_TARGET_DIR`, for example
  `export CARGO_TARGET_DIR=~/.cache/agent-scratch/twoup-target-$(basename "$PWD")`, and keep it for
  every build and for the window you run. A target folder shared between checkouts can leave the
  binary of the one built before in place, with no warning. Two checkouts can build at the same time
  only when each has its own.
- Don't assume `target/debug/twoup`. With `build.target-dir` or `CARGO_TARGET_DIR` set, it is
  elsewhere, and a folder shared between checkouts holds whichever was built last. The `touch`
  makes cargo rebuild this checkout's program and tests, and `verify.sh cli` keeps its own copy of the binary in the
  evidence folder. Use that copy.

## Evidence and cleanup

- Everything goes to `~/.cache/agent-scratch/twoup-verify-<task>/`, never `/tmp`. `<task>` is the
  name of the checkout's folder; set `VERIFY_TASK` to choose it.
- Set `TWOUP_DIR`, `TWOUP_GH=off` and `TWOUP_T3=off` whenever you run the binary yourself. Without
  them it uses the person's own inbox, and merging and reviewing from the window are real.
- Stop every window and server you started. `clean` deletes the evidence, so report it first.

## Keeping this skill true

Update it in the same pull request that changes what it describes: a command or option, an
environment variable, a scene name, a script in `site/package.json`, or a test that needs a new
tool. To check it, run every command in this folder as written and fix whatever no longer matches;
add a file under `features/` for a new surface and list it in [`features/README.md`](features/README.md).
