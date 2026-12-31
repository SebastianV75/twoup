# Contributing to Twoup

Bug reports, ideas and pull requests are welcome. For a large change, open an issue first so we can agree on the direction before you spend time on it.

## Set up

```sh
git clone https://github.com/SebastianV75/twoup.git
cd twoup
cargo run
```

`rustup` installs the pinned Rust version from `rust-toolchain.toml`. The first build compiles the UI framework and takes a few minutes. Set `TWOUP_DIR` to another folder to try things without touching your own inbox, and `TWOUP_GH=off` to see the samples instead of your own PRs. With your own PRs on screen, merging and reviewing are real. `TWOUP_T3=off` keeps your requests from reaching T3 Code threads. Tests use stand-ins for `gh` (`src/fixtures/github/gh`) and `t3` (`src/fixtures/t3/t3`), and never reach GitHub or a real thread.

## Before you open a pull request

- Run `cargo test --locked --no-fail-fast`. It drives the window without a display. `--no-fail-fast` keeps going when one group fails, so the tests in `tests/` still run.
- Check the change where people use it: the CLI, the window or the website. The steps are in the [`verify-twoup` skill](.claude/skills/verify-twoup/SKILL.md), with `scripts/verify.sh`.
- Add a test when you fix a bug.
- For a visual change, attach before and after pictures in dark and light.
- Keep one topic per pull request, and use [conventional commits](https://www.conventionalcommits.org) (`fix: …`, `feat: …`, `docs: …`).

### Test an update

`scripts/test-update.py` updates a real copy on Linux: it builds this version and a made-up newer one, installs the first in a temporary home, serves the second from your machine and works the window from "Check for updates" to the restart. Run it when you touch `src/update.rs`, `src/update_view.rs` or `scripts/install.sh`. It needs a GPU driver, so GitHub Actions doesn't run it.

### Take a picture of a scene

Debug builds can save the window as a PNG:

```sh
cargo run -- --scene sessions --snap out.png --size 1440x900 --theme light
cargo run -- --list-scenes
```

## Code

| File | What it holds |
| --- | --- |
| `src/main.rs` | State, keyboard and the scenes used for screenshots |
| `src/view.rs` | Window layout: list, repositories and the open PR |
| `src/keys.rs` | The panel with every shortcut of the window |
| `src/flow.rs` | What each PR asks of a person: its group, the facts said about it, its next step and what changed since the last look |
| `src/answer.rs` | Whether an answer still counts: for the person, and for the agent that has to get it |
| `src/evidence.rs` | Before/after panels and their pins |
| `src/capture.rs` | Captures from agents, and drawn stand-ins for the samples |
| `src/data.rs` | What a PR holds, and the samples |
| `src/inbox.rs` | The folder shared with agents: stories, answers and watching for new ones |
| `src/github.rs` | Reading PRs and sending decisions through `gh`, and what is kept on disk |
| `src/zones.rs` | Which delicate zone a file is in, by its path: sign-in and permissions, database, payments or infrastructure |
| `src/artifacts/` | What is published on a PR in GitHub: `page.rs` takes the pictures out of a page without running it, `label.rs` tells which are before and after, and `mod.rs` checks them and keeps them on disk |
| `src/reread.rs` | What is new in the code of a PR since the last look at it |
| `src/request.rs` | What was asked for: the issues linked to a PR |
| `src/published.rs` | The *Artifacts* evidence in the window |
| `src/outbox.rs` | Decisions on their way to GitHub: the wait, the last look before sending, and what went wrong. Its `Rules` hold what could work another way |
| `src/service.rs` | The service that owns the inbox and sends to GitHub, for the windows connected to it. See [docs/SERVICE.md](docs/SERVICE.md) |
| `src/wire.rs` | What a window and the service say to each other, and its limits |
| `src/journal.rs` | What the service remembers about each decision, so none is sent twice |
| `src/link.rs` | Finding the service, starting it or replacing an older one |
| `src/update.rs` | Finding a newer version, downloading it, checking it and putting it in place |
| `src/update_view.rs` | When the app looks for updates, the panel about them and the restart |
| `src/notify.rs` | Notifications: what needs the person and hasn't been seen, and posting it |
| `src/wake.rs` | Telling the agent's T3 Code thread what was asked, once |
| `src/cli.rs` | The `add`, `reply` and `guide` commands, and the way into `setup` |
| `src/here.rs` | What the folder an agent works in says: its repository, the PR of its branch and which agent it is |
| `src/setup.rs` | The `setup` command: the instructions for agents in the files of a project. `src/guides/` has the texts of older versions, so a pasted copy is still recognized |
| `src/shoot.rs` | Taking screenshots and finding what changed |
| `src/theme.rs`, `src/ui.rs` | Colors, type and shared controls |

The UI framework is [Rune](https://github.com/anomalyco/rune), pinned to one commit because it is young. `index.html` is the earlier web prototype, kept for reference.

## Design

- **Evidence first.** The largest thing on screen is a before and after: captures, measurements, a timeline or the code.
- **It points at the spot.** Each finding has a number, and the same number sits on the pixel, metric, moment or line where it happens.
- **Your own words.** The request is shown as you wrote it.
- **Red means a problem, green an improvement.** The interface itself is neutral grey, in dark and light.
- **Keyboard and screen reader.** Every action needs a key and a name. See the [accessibility audit](docs/ACCESSIBILITY.md).
- **Fast.** Keep to the budgets in [performance](docs/PERFORMANCE.md).

The logo is two frames: before in outline, after raised and solid. It is always black, white or grey. `assets/icon/twoup.png` is exported from the SVG next to it with `rsvg-convert`, and the macOS icon is made from that PNG.

## Release

For maintainers. Raise `version` in `Cargo.toml` and `Cargo.lock` and add a `## <version>` section to `CHANGELOG.md` on `main`. That section becomes the release notes. Then run:

```sh
gh workflow run release.yml --ref main
```

It publishes right away, without waiting for your approval, after testing and building the files from that commit. The files are uploaded to a draft that becomes public once all of them are there.

**A published release can't be corrected.** Immutable releases are on in this repository: the files can't be changed or deleted, the tag can't move, and its name can't be used again even if the release is deleted. Only the title and the notes can be edited. To fix anything else, raise the version and publish a new one. If the workflow fails, look at what it left on the releases page before running it again.

The website doesn't deploy when the change in `site/` lands on `main`. After that change is merged, open the application in Coolify and press Deploy, then open https://twoup.sebasval.dev and check the page offers the new version. The settings are in [site/README.md](site/README.md#deploy).

`scripts/package.sh` builds the download for the system you are on, with the license texts that `scripts/licenses.py` collects. That script stops on a license nobody has checked yet.

Installed copies update themselves from the release marked as latest. They count on the tag being `v<version>`, on the file names and `.sha256` files that `scripts/package.sh` makes, and on `twoup --version` printing `twoup <version>`: changing any of them leaves those copies without updates. On Linux only the program is replaced, so a new icon or launcher entry reaches people when they run `install.sh`. Only builds from `scripts/package.sh` replace themselves (`TWOUP_RELEASE`).

GitHub Actions runs the tests on Linux on every pull request, whatever its base, and on every push to `dev`, and on Linux and macOS on every push to `main` (`.github/workflows/ci.yml`). Changes that only touch documentation or the website skip them. The list of those files is in the `plan` job and in `paths-ignore`: if a test starts reading one of them, take it out of both. On a pull request, `CI result` says how it went, also when the tests were skipped. The website has its own checks (`.github/workflows/site.yml`).

## License

By contributing, you agree that your work is released under the [MIT License](LICENSE).
