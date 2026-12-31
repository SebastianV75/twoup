//! What the folder an agent works in already says: its repository, the pull request of its branch,
//! and which agent it is. It only fills in what the agent left out.

use crate::github;
use serde::Deserialize;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{env, thread};

/// Asking GitHub takes under a second. Longer than this is a connection that went away.
const LIMIT: Duration = Duration::from_secs(15);

/// Cap on what `gh pr view` may print before we stop reading.
const MOST: u64 = 1 << 20;

/// A pull request as GitHub CLI tells it. Its title is written by whoever opened it, so it is only shown.
#[derive(Debug, PartialEq)]
pub struct Found {
    pub repo: String,
    pub pr: u32,
    pub title: String,
    pub open: bool,
}

fn path_of(url: &str) -> Option<&str> {
    match url.split_once("://") {
        Some((scheme, rest)) if ["https", "http", "ssh", "git"].contains(&scheme) => {
            Some(rest.split_once('/')?.1)
        }
        Some(_) => None,
        // The short form of SSH: git@github.com:owner/name.git
        None => Some(
            url.split_once(':')
                .filter(|(host, _)| !host.contains('/'))?
                .1,
        ),
    }
}

/// Whether an owner or a repository can be called that.
fn part(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// Whether a repository can be called that: `owner/name`, or only its name.
pub fn possible(repo: &str) -> bool {
    let (owner, name) = repo.split_once('/').map_or((None, repo), |(o, n)| (Some(o), n));
    owner.is_none_or(part) && part(name)
}

/// Whether it is the address of a repository instead of its name.
pub fn address(repo: &str) -> bool {
    repo.contains("://") || repo.starts_with("git@")
}

/// `owner/name` out of the address of a repository, or of anything in it.
pub fn name(url: &str) -> Option<String> {
    let path = path_of(url)?;
    let mut parts = path.split(['/', '?', '#']).filter(|p| !p.is_empty());
    let (owner, name) = (parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    let fine = |s: &str| part(s) && !s.starts_with('-');
    (fine(owner) && fine(name)).then(|| format!("{owner}/{name}"))
}

/// The repository and number out of the address of a pull request.
pub fn link(url: &str) -> Option<(String, u32)> {
    let path = path_of(url)?.split(['?', '#']).next()?;
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    let (_, _, kind, number) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if kind != "pull" {
        return None;
    }
    let repo = name(url)?;
    let number = (!number.starts_with('+'))
        .then(|| number.parse::<u32>().ok())
        .flatten()
        .filter(|&n| n > 0)?;
    Some((repo, number))
}

/// Two names of a repository, either of which may lack its owner.
pub fn same(a: &str, b: &str) -> bool {
    let short = |s: &str| s.rsplit('/').next().unwrap_or_default().to_lowercase();
    if a.contains('/') && b.contains('/') {
        !a.is_empty() && a.eq_ignore_ascii_case(b)
    } else {
        let (sa, sb) = (short(a), short(b));
        !sa.is_empty() && sa == sb
    }
}

/// The repository that pull requests from `at` go to, by its remotes. In a fork that is the original.
pub fn repo(at: &Path) -> Option<String> {
    name(&target(&remotes(at)?)?)
}

/// The same, as proof of whose a short name is: nothing unless it is on GitHub. And the fork `at` is a
/// checkout of, when that is another one there: then a pull request can be in either, and nothing here says
/// which one a number is of.
pub fn whose(at: &Path) -> (Option<String>, Option<String>) {
    let said = remotes(at).unwrap_or_default();
    let of = |url: Option<String>| url.filter(|url| on_github(url)).and_then(|url| name(&url));
    let original = of(target(&said));
    let mine = of(remote(&said, "origin")).filter(|mine| original.as_ref().is_some_and(|o| !o.eq_ignore_ascii_case(mine)));
    (original, mine)
}

/// The other repositories on GitHub that a remote of `at` has under the name of the original, such as a fork
/// added as `mine`: a pull request can be inside one of them. `origin` is for [`whose`] to tell, and
/// `upstream` is where the fork comes from.
pub fn others(at: &Path) -> Vec<String> {
    let said = remotes(at).unwrap_or_default();
    let Some(original) = target(&said).and_then(|url| name(&url)) else { return Vec::new() };
    let short = original.rsplit('/').next().unwrap_or_default();
    said.lines()
        .filter_map(|l| l.strip_prefix("remote.")?.split_once(".url "))
        .filter(|(remote, url)| !["origin", "upstream"].contains(remote) && on_github(url))
        .filter_map(|(_, url)| name(url))
        .filter(|r| !r.eq_ignore_ascii_case(&original) && same(short, r))
        .collect()
}

/// Whether GitHub has an open pull request `pr` in `repo`, which the list may not have read yet. An error if
/// it can't be asked now. With GitHub turned off, without its CLI or without an account in it, there is only
/// the list to go by.
pub fn open_in(at: &Path, repo: &str, pr: u32) -> Result<bool, String> {
    // The tests inside the program never ask the GitHub CLI of the machine they run on.
    let Some(gh) = github::find().filter(|_| !github::off() && !cfg!(test)) else { return Ok(false) };
    match ask(&gh.bin, at, Some(repo), Some(pr)) {
        Ok(found) => Ok(found.open && same(&found.repo, repo)),
        // No such pull request, or no such repository anymore.
        Err(why) if why.contains("Could not resolve to a ") => Ok(false),
        // Nobody is signed in, so the list can't be read either.
        Err(why) if why.contains("gh auth login") || why.contains("GH_TOKEN") => Ok(false),
        Err(why) => Err(why),
    }
}

/// Whether an address is on GitHub, also by an alias for it in the SSH settings, such as `github-work`.
fn on_github(url: &str) -> bool {
    let (ssh, host) = match url.split_once("://") {
        Some((scheme, rest)) => (scheme == "ssh", rest.split('/').next().unwrap_or_default()),
        None => (true, url.split(':').next().unwrap_or_default()),
    };
    let host = host.rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default().to_lowercase();
    let alias = host.strip_prefix("github.com").or(host.strip_prefix("github")).is_some_and(|rest| rest.starts_with(['-', '_']) && !rest.contains('.'));
    ["github.com", "www.github.com", "ssh.github.com"].contains(&host.as_str()) || ssh && alias
}

/// What git says of the remotes: a line for each address and for what GitHub CLI noted.
fn remotes(at: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(at)
        .args(["config", "--get-regexp", r"^remote\..*\.(url|gh-resolved)$"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()
}

/// The address of a remote.
fn remote(said: &str, which: &str) -> Option<String> {
    let key = format!("remote.{which}.url ");
    said.lines().find_map(|l| l.strip_prefix(&key)).map(str::to_owned)
}

/// The address of the repository that pull requests go to.
fn target(said: &str) -> Option<String> {
    let fine = |url: &String| name(url).is_some();
    // What was chosen in GitHub CLI, if it ever asked.
    let chosen = said
        .lines()
        .find_map(|l| l.split_once(".gh-resolved "))
        .and_then(|(remote, what)| match what {
            "base" => self::remote(said, remote.strip_prefix("remote.")?),
            other if other.matches('/').count() >= 2 => Some(format!("https://{other}")),
            other => Some(format!("https://github.com/{other}")),
        })
        .filter(fine);
    chosen.or_else(|| {
        ["upstream", "origin"]
            .iter()
            .find_map(|r| remote(said, r).filter(fine))
    })
}

/// Asks GitHub CLI for a pull request, or for the one of the branch in `at`. The error says why it can't tell.
pub fn pull(at: &Path, repo: Option<&str>, number: Option<u32>) -> Result<Found, String> {
    if github::off() {
        return Err("GitHub is turned off with TWOUP_GH".into());
    }
    let bin = github::find()
        .ok_or("GitHub CLI (gh) is not installed to look it up")?
        .bin;
    ask(&bin, at, repo, number)
}

fn ask(bin: &Path, at: &Path, repo: Option<&str>, number: Option<u32>) -> Result<Found, String> {
    let mut c = Command::new(bin);
    c.current_dir(at)
        .args(["pr", "view", "--json", "number,title,url,state"]);
    if let Some(n) = number {
        c.arg(n.to_string());
        // It takes a repository only with a number, and only by its whole name.
        if let Some(r) = repo.and_then(|r| name(&format!("https://github.com/{r}"))) {
            c.arg(format!("--repo={r}"));
        }
    }
    c.env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .env_remove("GH_DEBUG");
    let mut child = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("gh did not start: {e}"))?;
    let start = Instant::now();
    // Drain stdout and stderr concurrently with a size cap so large output cannot deadlock on the pipe.
    let drain = |from: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut v = Vec::new();
            if let Some(f) = from {
                let _ = f.take(MOST).read_to_end(&mut v);
            }
            let _ = tx.send(v);
        });
        rx
    };
    let out_rx = drain(child.stdout.take().map(|o| Box::new(o) as _));
    let err_rx = drain(child.stderr.take().map(|e| Box::new(e) as _));
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < LIMIT => thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("GitHub didn't answer".into());
            }
            Err(e) => return Err(format!("gh failed: {e}")),
        }
    };
    let left = || LIMIT.saturating_sub(start.elapsed()).max(Duration::from_millis(100));
    let stdout = out_rx.recv_timeout(left()).map_err(|_| "GitHub didn't answer".to_owned())?;
    let stderr = err_rx.recv_timeout(left()).map_err(|_| "GitHub didn't answer".to_owned())?;
    if !status.success() {
        let why = String::from_utf8_lossy(&stderr);
        return Err(format!(
            "gh says: {}",
            why.lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("nothing")
                .trim()
        ));
    }
    #[derive(Deserialize)]
    struct View {
        number: u32,
        title: String,
        url: String,
        state: String,
    }
    let v: View =
        serde_json::from_slice(&stdout).map_err(|_| "what gh said could not be read")?;
    let repo = name(&v.url).ok_or("what gh said could not be read")?;
    Ok(Found {
        repo,
        pr: v.number,
        title: v.title,
        open: v.state == "OPEN",
    })
}

/// The agent running this, by what each one sets for the commands it runs.
pub fn agent() -> Option<&'static str> {
    const SET: &[(&str, &str)] = &[
        ("CODEX_THREAD_ID", "Codex"),
        ("CURSOR_AGENT", "Cursor"),
        ("GEMINI_CLI", "Gemini CLI"),
        ("OPENCODE", "OpenCode"),
        ("CLAUDECODE", "Claude Code"),
    ];
    SET.iter()
        .find(|(k, _)| env::var_os(k).is_some_and(|v| !v.is_empty()))
        .map(|(_, who)| *who)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::tests::write_program;
    use std::fs;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = env::temp_dir().join(format!("twoup-here-{}-{name}", std::process::id()));
            fs::create_dir_all(&d).unwrap();
            Dir(d)
        }

        fn git(&self, args: &[&str]) {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(&self.0)
                    .args(args)
                    .status()
                    .unwrap()
                    .success(),
                "{args:?}"
            );
        }

        /// A `gh` that keeps what it was asked and answers with `script`.
        fn gh(&self, script: &str) -> PathBuf {
            let bin = self.0.join("gh");
            write_program(
                &bin,
                &format!("#!/bin/sh\necho \"$*\" >\"$(dirname \"$0\")/asked\"\n{script}\n"),
            );
            bin
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_a_repository_on_github_says_whose_a_short_name_is() {
        for url in ["https://github.com/a/b", "http://user:pass@github.com/a/b.git", "git@github.com:a/b", "ssh://git@ssh.github.com:443/a/b", "git@github-work:a/b.git", "ssh://git@github.com-work/a/b", "git@GitHub.com:a/b"] {
            assert!(on_github(url), "{url}");
        }
        for url in ["https://gitlab.com/a/b", "git@gitlab.com:github.com/b", "https://github.example.com/a/b", "https://github-work/a/b", "git@github-work.example.com:a/b", "git@github.com-x.example.com:a/b", "git@work:a/b", "/srv/github.com/a/b", "git@githubs:a/b"] {
            assert!(!on_github(url), "{url}");
        }
        let d = Dir::new("owner");
        d.git(&["init", "-q"]);
        assert_eq!(whose(&d.0).0, None);
        d.git(&["remote", "add", "origin", "https://github.com/me/shop"]);
        assert_eq!(whose(&d.0).0.as_deref(), Some("me/shop"));
        // A fork of what is somewhere else isn't told from its copy on GitHub.
        d.git(&["remote", "add", "upstream", "https://gitlab.com/acme/shop"]);
        assert_eq!((repo(&d.0).as_deref(), whose(&d.0).0), (Some("acme/shop"), None));
        d.git(&["remote", "set-url", "upstream", "git@github-work:acme/shop.git"]);
        assert_eq!(whose(&d.0), (Some("acme/shop".into()), Some("me/shop".into())));
        // Chosen in GitHub CLI, its pull requests are in the fork.
        d.git(&["config", "remote.origin.gh-resolved", "base"]);
        assert_eq!(whose(&d.0), (Some("me/shop".into()), None));
    }

    #[test]
    fn a_repository_is_told_from_any_of_its_addresses() {
        for url in [
            "https://github.com/acme/shop",
            "https://github.com/acme/shop.git",
            "https://user@github.com/acme/shop/pull/7/files",
            "git@github.com:acme/shop.git",
            "ssh://git@github.com/acme/shop.git",
        ] {
            assert_eq!(name(url).as_deref(), Some("acme/shop"), "{url}");
        }
        for url in [
            "",
            "shop",
            "acme/shop",
            "/srv/git/shop.git",
            "file:///srv/shop",
            "https://github.com/acme",
            "https://github.com/--repo/x",
            "https://github.com/../..",
            "https://github.com/acme/..git",
            "git@github.com:a/b c",
        ] {
            assert_eq!(name(url), None, "{url}");
        }
        assert_eq!(
            link("https://github.com/acme/shop/pull/7#issuecomment-1"),
            Some(("acme/shop".into(), 7))
        );
        assert_eq!(link("https://github.com/acme/shop/issues/7"), None);
        assert_eq!(link("https://github.com/acme/pull/7"), None);
        assert_eq!(link("https://github.com/acme/shop/blob/main/pull/123"), None);
        assert_eq!(link("https://github.com/acme/shop/pull/0"), None);
        assert!(
            same("Acme/Shop", "acme/shop")
                && same("shop", "acme/shop")
                && !same("other/shop", "acme/shop")
                && !same("", "acme/")
        );
    }

    #[test]
    fn a_fork_sends_its_pull_requests_to_the_original() {
        let d = Dir::new("fork");
        assert_eq!(repo(&d.0), None);
        d.git(&["init", "-q"]);
        assert_eq!(repo(&d.0), None);
        d.git(&["remote", "add", "origin", "git@github.com:me/shop.git"]);
        assert_eq!(repo(&d.0).as_deref(), Some("me/shop"));
        d.git(&["remote", "add", "upstream", "https://github.com/acme/shop"]);
        assert_eq!(repo(&d.0).as_deref(), Some("acme/shop"));
        d.git(&["config", "remote.origin.gh-resolved", "base"]);
        assert_eq!(repo(&d.0).as_deref(), Some("me/shop"));
        d.git(&["config", "remote.origin.gh-resolved", "acme/other"]);
        assert_eq!(repo(&d.0).as_deref(), Some("acme/other"));
        d.git(&["config", "remote.origin.gh-resolved", "github.com/acme/hosted"]);
        assert_eq!(repo(&d.0).as_deref(), Some("acme/hosted"));
    }

    #[test]
    fn github_cli_is_asked_for_what_is_missing_and_its_reason_is_passed_on() {
        let d = Dir::new("ask");
        let gh = d.gh(r#"echo '{"number":7,"title":"Bigger; rm -rf button","url":"https://github.com/acme/shop/pull/7","state":"MERGED"}'"#);
        let asked = || {
            fs::read_to_string(d.0.join("asked"))
                .unwrap()
                .trim()
                .to_owned()
        };
        let found = Found {
            repo: "acme/shop".into(),
            pr: 7,
            title: "Bigger; rm -rf button".into(),
            open: false,
        };
        assert_eq!(ask(&gh, &d.0, None, None), Ok(found));
        assert_eq!(asked(), "pr view --json number,title,url,state");
        ask(&gh, &d.0, Some("acme/shop"), Some(7)).unwrap();
        assert_eq!(
            asked(),
            "pr view --json number,title,url,state 7 --repo=acme/shop"
        );
        // A short name is not enough for it: the folder tells.
        ask(&gh, &d.0, Some("shop"), Some(7)).unwrap();
        assert_eq!(asked(), "pr view --json number,title,url,state 7");
        let gh = d.gh("echo 'no pull requests found for branch \"x\"' >&2; exit 1");
        assert_eq!(
            ask(&gh, &d.0, None, None),
            Err("gh says: no pull requests found for branch \"x\"".into())
        );
        let gh = d.gh("echo '{}'");
        assert!(ask(&gh, &d.0, None, None).is_err());
        // Large stderr output does not deadlock on the pipe buffer.
        let gh = d.gh(r#"head -c 131072 /dev/zero | tr '\0' 'x' >&2; echo '{"number":7,"title":"Big","url":"https://github.com/acme/shop/pull/7","state":"OPEN"}'"#);
        assert_eq!(ask(&gh, &d.0, None, None).unwrap().pr, 7);
    }
}
