# Agent CLI

What an agent runs. `twoup help` lists every option; *Connect your agent* in the README shows how it is used.

- `add` puts a pull request in the inbox with before and after captures, marks and metrics.
- `reply` prints `waiting`, `approved`, `merged`, `closed`, or `changes` and the requests. Exit codes: `0`
  done or answered, `2` still waiting, `1` error.
- `setup` writes the steps in the `AGENTS.md` or `CLAUDE.md` of a project, after asking, and `--undo` takes
  them out. Try it on a throwaway repository, never on this one. Exit code `2` means nothing was written.
- `guide` prints those steps.
- `serve` and `connect` are for the windows, not for people ([docs/SERVICE.md](../../../../docs/SERVICE.md)).
  `tests/service.rs` covers them.

## Drive it

`scripts/verify.sh cli` covers `--version`, `help`, `guide`, an unknown command, `add` from two PNGs,
sending the same again, `reply` while waiting and for a PR that is not there, and `setup` with its
`--undo` in a new repository. For your change,
use the binary it built, against your own inbox:

```bash
E=~/.cache/agent-scratch/twoup-verify-${VERIFY_TASK:-$(basename "$PWD")}
export TWOUP_DIR=$E/manual TWOUP_GH=off TWOUP_T3=off
printf '<body style="margin:40px"><button style="background:#333;color:#fff">Pay</button>' > $E/before.html
printf '<body style="margin:40px"><button style="background:#06c;color:#fff">Pay $12</button>' > $E/after.html
$E/bin/twoup add --repo acme/shop --pr 12 --title "Show the total" --ask "Show the total before people pay." \
  --before $E/before.html --after $E/after.html
$E/bin/twoup reply --repo acme/shop --pr 12 --wait 2; echo "exit $?"   # waiting, exit 2
```

- HTML files and addresses are captured with a Chromium-based browser (`TWOUP_BROWSER` names
  another). PNGs need none.
- Give `--repo`, `--pr` and `--title`, or `add` asks `gh` about the branch you are on.
- `--repo NAME` without the owner only works in a checkout of it on GitHub. In a fork with `origin` and
  `upstream`, or with a fork in another remote, `add` may ask which of the two; the cases are in `tests/add.rs`.
  With `TWOUP_GH=off` only the list is read; point `TWOUP_GH` at a stand-in to have `add` ask about a
  number the list lacks.
- Only the window writes an answer. `approved`, `merged`, `closed` and `changes` are covered by `cargo test`.
- `reply --wait` blocks until the time is up: keep it short.
