//! Talks to GitHub through the `gh` command, which holds the login: Twoup never sees a token.
//! Reading is one GraphQL query for the list, and GET requests for the pull request that is open.
//! The only two writes are [`Gh::merge`] and [`Gh::review`], and only the outbox calls them.
//!
//! What was read is kept next to the inbox, so the window opens with it and works without network.

use crate::data::{Evidence, Pr};
use crate::inbox::{self, Decision, There, Verdict, keep, now, read};
use zones::{Reading, Touched, touched};
use rune::Waker;
use rune_kit::diff::{FileDiff, FileStatus, parse};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

#[path = "zones.rs"]
pub mod zones;

/// Apps opened from Finder or a launcher don't get the shell's `PATH`.
const PLACES: &[&str] = &["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/opt/local/bin/gh", "/home/linuxbrew/.linuxbrew/bin/gh", "/usr/bin/gh"];
const LIMIT: Duration = Duration::from_secs(if cfg!(test) { 8 } else { 30 });
/// Seconds between two looks at GitHub: the least, and the most when nothing changes.
const SOON: u64 = 60;
const LATE: u64 = 900;
/// The most while checks run.
const RUNNING: u64 = 120;
/// The least while another window is being used, and the most after a failure.
const ASIDE: u64 = 300;
/// Going down the list with `j` asks only for the one it stops at.
const REST: Duration = Duration::from_millis(250);
/// No answer is longer than this, in bytes. What passes it is not read to the end.
const MOST: u64 = if cfg!(test) { 4 } else { 48 } << 20;
const TOO_LARGE: &str = "the answer is too large to read";

/// Whether a read that took `took` failed because of how much there was: past the size or the time limit.
pub fn too_much(e: &Trouble, took: Duration) -> bool {
    matches!(e, Trouble::Other(w) if w == TOO_LARGE) || *e == Trouble::Offline && took >= LIMIT
}
/// The description is cut here, in characters, so the evidence stays in the window.
const LONG: usize = 320;
/// Why GitHub said no is cut here, in characters: room for every rule of a branch, not for an endless answer.
const REASON: usize = 2000;

/// What a [`Pull`] is made of.
macro_rules! fields {
    () => {
        "\
      number title bodyText url isDraft createdAt updatedAt headRefOid baseRefName additions deletions changedFiles mergeable reviewDecision
      author { login }
      repository { nameWithOwner }
      headRepository { nameWithOwner }
      baseRef { target { oid } }
      commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }"
    };
}

/// The list: your open pull requests, and the ones waiting for your review. With `$more` about each.
macro_rules! list {
    ($more:literal) => {
        concat!(
            "\
query {
  viewer { login }
  mine: search(type: ISSUE, first: 50, query: \"is:pr is:open archived:false author:@me sort:updated-desc\") { ...found }
  asked: search(type: ISSUE, first: 50, query: \"is:pr is:open archived:false review-requested:@me sort:updated-desc\") { ...found }
}
fragment found on SearchResultItemConnection {
  issueCount
  nodes {
    ... on PullRequest {
",
            fields!(),
            $more,
            "
    }
  }
}"
        )
    };
}

/// The paths come with the list, so they are always about the commit it names. GitHub gives no more than
/// a hundred at once, and doesn't say here what a renamed file was called.
const QUERY: &str = list!("\n      files(first: 100) { totalCount nodes { path changeType } }");
/// For when that is too much for GitHub.
const WITHOUT_FILES: &str = list!("");

/// One pull request as it is right now, with what has to be known before writing to it.
const ONE: &str = concat!(
    "\
query($owner: String!, $name: String!, $number: Int!, $me: String!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    viewerDefaultMergeMethod mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed
    pullRequest(number: $number) {
      state mergeStateStatus
",
    fields!(),
    "
      reviews(last: 30, author: $me) { nodes { state body commit { oid } } }
      said: reviews(last: 100) { nodes { author { login } body submittedAt comments(last: 100) { nodes { author { login } body createdAt } } } }
      comments(last: 100) { nodes { author { login } body createdAt } }
    }
  }
}"
);

/// The newest of a long conversation, and how much of it there is. GitHub gives reviews and comments
/// oldest first, a hundred at a time, and only this way the last ones come in one request.
const NEWEST: &str = "\
query newest($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      totalCommentsCount
      reviews(last: 100) { totalCount nodes { fullDatabaseId author { login } state body submittedAt } }
      comments(last: 100) { totalCount nodes { fullDatabaseId author { login } body createdAt } }
    }
  }
}";
/// The checks of a commit that fail, which REST can't be asked for: it gives every check, the newest
/// first and a hundred at a time. GitHub keeps counting a run that failed after its workflow ran again
/// for the same commit, so the names of the last runs come too.
const FAILING: &str = "\
query failing($owner: String!, $name: String!, $sha: GitObjectID!) {
  repository(owner: $owner, name: $name) {
    object(oid: $sha) {
      ... on Commit {
        checkSuites(first: 100) {
          totalCount
          nodes {
            app { databaseId }
            workflowRun { event workflow { databaseId } }
            bad: checkRuns(first: 100, filterBy: { checkType: LATEST, conclusions: [ACTION_REQUIRED, TIMED_OUT, CANCELLED, FAILURE, STARTUP_FAILURE, STALE] }) { totalCount nodes { databaseId name conclusion url } }
            last: checkRuns(first: 100, filterBy: { checkType: LATEST }) { nodes { databaseId name } }
          }
        }
        status { contexts { context state } }
      }
    }
  }
}";
/// The most of each kind GitHub gives at once.
const PAGE: usize = 100;

/// Where every address the window opens for a pull request starts.
pub const SITE: &str = "https://github.com/";

/// Why GitHub could not be read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trouble {
    Missing,
    SignedOut,
    Offline,
    /// The hourly allowance is nearly used. The rest is left for other tools until then.
    Limited(u64),
    /// GitHub said no: the status and its words.
    Refused(u16, String),
    Other(String),
}

impl Trouble {
    /// In one line. The whole reason of a decision that came back is on its page.
    pub fn say(&self) -> String {
        match self {
            Trouble::Missing => "Install GitHub CLI (gh) to see your pull requests".into(),
            Trouble::SignedOut => "Run gh auth login to see your pull requests".into(),
            Trouble::Offline => "Can't reach GitHub".into(),
            Trouble::Limited(until) => format!("GitHub's hourly limit is close. Trying again in {} min", until.saturating_sub(now()).div_ceil(60).max(1)),
            Trouble::Refused(status, why) => format!("GitHub: {} ({status})", brief(why)),
            Trouble::Other(why) => format!("GitHub: {}", brief(why)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ci {
    /// The repository has no checks for this commit.
    None,
    Running,
    Pass,
    Fail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fits {
    Yes,
    Conflicts,
    /// GitHub works it out after each push.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Review {
    /// Nobody has to review it, or nobody has yet.
    None,
    Needed,
    Changes,
    Approved,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pull {
    /// `owner/name`.
    pub repo: String,
    /// The repository its commits are in, which is another one when it comes from a fork. Nothing if
    /// GitHub didn't say: that one was deleted, or the list was kept by an earlier version.
    #[serde(default)]
    pub from: Option<String>,
    pub number: u32,
    /// The commit all of this is about.
    pub head_sha: String,
    /// The newest commit of the branch it goes into.
    #[serde(default)]
    pub base_sha: String,
    /// The name of that branch.
    #[serde(default)]
    pub base: String,
    pub title: String,
    pub body: String,
    pub author: String,
    /// Yours. GitHub doesn't let you approve these.
    pub mine: bool,
    pub draft: bool,
    pub url: String,
    /// Seconds since 1970.
    pub opened: u64,
    /// When it last changed, in seconds since 1970. Pushes, reviews and comments count; checks don't.
    #[serde(default)]
    pub updated: u64,
    pub additions: u32,
    pub deletions: u32,
    pub files: u32,
    /// The delicate zones it touches, by the paths of its files.
    #[serde(default)]
    pub touched: Touched,
    pub ci: Ci,
    pub fits: Fits,
    pub review: Review,
}

impl Pull {
    pub fn same(&self, o: &Pull) -> bool {
        (self.number, &self.repo) == (o.number, &o.repo)
    }

    /// Whether an agent's story is about this one. Agents may leave the owner out, and then `owner` is the
    /// whole name of the repository the story was sent from. It has to be the repository of this one or the
    /// fork it comes from: any other is only called the same, and so may be one that nobody knows whose it is.
    pub fn named(&self, repo: &str, owner: Option<&str>, number: u32) -> bool {
        let is = |whole: &str| owner.is_some_and(|o| o.eq_ignore_ascii_case(whole));
        self.number == number && (repo.eq_ignore_ascii_case(&self.repo) || self.called(repo) && (is(&self.repo) || self.from.as_deref().is_some_and(is)))
    }

    /// Whether it can't be told if a story is about this one, by a list that doesn't say which fork each
    /// comes from: only the name and the number are the same.
    pub fn unsure(&self, repo: &str, owner: Option<&str>, number: u32) -> bool {
        owner.is_some() && self.number == number && self.called(repo) && !self.named(repo, owner, number)
    }

    /// Whether `repo` is its repository without the owner.
    pub fn called(&self, repo: &str) -> bool {
        self.repo.rsplit('/').next().is_some_and(|short| repo.eq_ignore_ascii_case(short))
    }

    /// Everything GitHub knows about says it can be merged.
    pub fn green(&self) -> bool {
        !self.draft && self.ci == Ci::Pass && self.fits == Fits::Yes && matches!(self.review, Review::None | Review::Approved)
    }

    /// What is known about it, the most pressing first.
    pub fn facts(&self) -> Vec<&'static str> {
        let has = |on: bool, said| on.then_some(said);
        let all = [
            has(self.draft, "Draft"),
            has(self.ci == Ci::Fail, "Checks fail"),
            has(self.fits == Fits::Conflicts, "Has conflicts"),
            has(self.review == Review::Changes, "Changes requested"),
            has(self.ci == Ci::Running, "Checks are running"),
            has(self.review == Review::Needed && self.mine, "Needs a review"),
            has(self.ci == Ci::Pass, "Checks pass"),
            has(self.ci == Ci::None, "No checks"),
        ];
        all.into_iter().flatten().collect()
    }

    /// Adds what GitHub knows to a PR an agent sent, or to a [`Pull::blank`] one.
    pub fn dress(&self, mut p: Pr) -> Pr {
        let g: &'static Pull = Box::leak(Box::new(self.clone()));
        (p.repo, p.title, p.github) = (&g.repo, &g.title, Some(g));
        p.evidence = [p.evidence, &[Evidence::Code, Evidence::Checks, Evidence::Comments]].concat().leak();
        p
    }

    /// A PR no agent has sent evidence for.
    pub fn blank(&self) -> Pr {
        Pr {
            id: self.number,
            repo: "",
            agent: self.author.clone().leak(),
            age: "",
            added: Some(self.opened),
            title: "",
            prompt: &[],
            findings: &[],
            results: &[],
            checks: &[],
            undo: "",
            evidence: &[],
            code: &[],
            notes: &[],
            working_on: None,
            note: None,
            github: None,
        }
    }

    /// `repos/owner/name`, if it is one. It goes into an address, so nothing else may.
    pub fn api(&self) -> Option<String> {
        let sha = !self.head_sha.is_empty() && self.head_sha.chars().all(|c| c.is_ascii_hexdigit());
        (own_name(&self.repo) && sha).then(|| format!("repos/{}", self.repo))
    }

    pub fn file(&self, dir: &Path) -> PathBuf {
        // A comma can't be in a name, so no two repositories share a file.
        let safe: String = self.repo.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { ',' }).collect();
        dir.join(format!("{safe}-{}.json", self.number))
    }
}

/// The list as it was read last.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inbox {
    pub login: String,
    /// When it was read, in seconds since 1970.
    pub read: u64,
    pub pulls: Vec<Pull>,
    /// How many more there are on GitHub.
    pub more: u32,
    /// What GitHub refused to list, in its words.
    pub refused: Option<String>,
    /// Whether it was asked which fork each comes from. Not in a list kept by an earlier version.
    #[serde(default)]
    pub forks: bool,
}

pub struct Check {
    pub name: String,
    /// Nothing while it runs.
    pub passed: Option<bool>,
    /// The page that says how it went, if it is on GitHub.
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub who: String,
    pub said: String,
    /// The file it is about, if it is about one.
    pub place: String,
    /// A warning about security. Those are never left behind a tab.
    pub alarm: bool,
    pub at: u64,
}

/// What only the open PR needs.
pub struct Detail {
    /// The commit `files` is about, and the one the checks are.
    pub head: String,
    pub checked: String,
    pub files: Vec<FileDiff>,
    pub checks: Vec<Check>,
    /// Newest first.
    pub notes: Vec<Note>,
    pub unseen: Unseen,
    pub missed: Missed,
}

/// Why `checks` may not name what fails.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Missed {
    #[default]
    Nothing,
    /// There may be more that fail: GitHub didn't give them all.
    Unread,
    /// GitHub says they fail, but only because of runs that others came after.
    Replaced,
}

/// The reviews and comments there are on GitHub that were not read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unseen {
    #[default]
    Nothing,
    /// How many, and the newest are not among them.
    Older(usize),
    /// The newest, because GitHub didn't give them.
    Newest,
}

pub enum News {
    Inbox(Inbox),
    /// The list could not be read.
    Trouble(Trouble),
    /// The open PR: what is new about it, and what could not be read.
    Pull { pull: Box<Pull>, detail: Option<Detail>, trouble: Option<Trouble> },
}

/// Whether a pull request still takes an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Open,
    Closed,
    Merged,
}

/// One pull request, read right before or after writing to it.
#[derive(Debug)]
pub struct Now {
    pub login: String,
    pub pull: Pull,
    pub state: State,
    /// The rules of the branch it goes into don't let it in yet.
    pub blocked: bool,
    /// How this person merges in this repository, among the ways it allows.
    pub method: &'static str,
    /// Your last review that says something, by its state, its words and its commit.
    pub review: Option<(String, String, String)>,
    /// The security warnings among the latest comments. Nothing if not all of those could be read.
    pub warnings: Option<Vec<Warning>>,
}

/// Who warned about security, when, and in which words.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    pub who: String,
    pub at: u64,
    pub said: String,
}

impl Warning {
    /// Whether it is this one. A [`Note`] may say more: that it came with an approval.
    pub fn is(&self, o: &Warning) -> bool {
        (&self.who, self.at) == (&o.who, o.at) && (self.said.ends_with(&o.said) || o.said.ends_with(&self.said))
    }
}

/// An answer to one request.
#[derive(Debug, Default)]
struct Answer {
    status: u16,
    etag: Option<String>,
    body: String,
    /// `gh` must not be used again before this, in seconds since 1970.
    until: Option<u64>,
    /// The allowance is all used.
    spent: bool,
}

pub struct Gh {
    pub bin: PathBuf,
}

/// `TWOUP_GH` names the command to use, or turns GitHub off with `off`.
pub fn off() -> bool {
    env::var_os("TWOUP_GH").is_some_and(|v| v == "off")
}

pub fn find() -> Option<Gh> {
    if let Some(bin) = env::var_os("TWOUP_GH").filter(|v| !v.is_empty()) {
        return Some(Gh { bin: bin.into() });
    }
    find_in(env::var_os("PATH"), PLACES)
}

pub fn find_in(path: Option<OsString>, places: &[&str]) -> Option<Gh> {
    let on_path = path.iter().flat_map(env::split_paths).filter(|d| d.is_absolute()).map(|d| d.join("gh"));
    on_path.chain(places.iter().map(PathBuf::from)).find(|p| p.is_file()).map(|bin| Gh { bin })
}

impl Gh {
    #[cfg(test)]
    pub fn at(bin: PathBuf) -> Gh {
        Gh { bin }
    }

    fn api(&self, args: &[&str]) -> Result<Answer, Trouble> {
        self.call(args, None, None)
    }

    /// Runs `gh api`, the only thing it is ever used for. What is written goes in through a pipe, where
    /// other programs can't read it.
    ///
    /// `gh` keeps the locked file `hold` open too, by printing its errors there. If Twoup ends halfway,
    /// the lock lasts as long as what may still arrive.
    fn call(&self, args: &[&str], body: Option<&Value>, hold: Option<&File>) -> Result<Answer, Trouble> {
        let odd = |e: io::Error| Trouble::Other(format!("gh did not start: {e}"));
        let empty = |mut f: &File| f.set_len(0).and_then(|()| f.rewind());
        let errors = match hold {
            Some(f) => empty(f).and_then(|()| f.try_clone()).map_err(odd)?.into(),
            None => Stdio::piped(),
        };
        // What fits is in the pipe before `gh` starts: if Twoup ended in between, it would send an empty one.
        let mut late = None;
        let input = match body.map(Value::to_string) {
            Some(body) => {
                let (from, mut to) = io::pipe().map_err(odd)?;
                if body.len() <= 4096 {
                    to.write_all(body.as_bytes()).map_err(odd)?;
                } else {
                    late = Some((to, body));
                }
                from.into()
            }
            None => Stdio::null(),
        };
        let mut child = Command::new(&self.bin)
            .args(["api", "--include", "--hostname", "github.com"])
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
            .env_remove("GH_DEBUG")
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(errors)
            .spawn()
            .map_err(|e| if e.kind() == ErrorKind::NotFound { Trouble::Missing } else { odd(e) })?;
        let start = Instant::now();
        // Read while it runs: a long answer fills the pipe and it would wait forever.
        let drain = |from: Option<Box<dyn Read + Send>>| {
            thread::spawn(move || {
                let mut v = Vec::new();
                from.map(|f| f.take(MOST + 1).read_to_end(&mut v));
                String::from_utf8_lossy(&v).into_owned()
            })
        };
        let out = drain(child.stdout.take().map(|o| Box::new(o) as _));
        let err = drain(child.stderr.take().map(|o| Box::new(o) as _));
        if let Some((mut to, body)) = late {
            // On its own, or a gh that stopped reading would outlast the limit. If it ended without
            // reading this, what it printed says why.
            thread::spawn(move || to.write_all(body.as_bytes()));
        }
        let code = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s.code(),
                Ok(None) if start.elapsed() < LIMIT => thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Trouble::Offline);
                }
            }
        };
        let mut said = err.join().unwrap_or_default();
        if let Some(mut f) = hold {
            let mut v = Vec::new();
            let _ = f.rewind().and_then(|()| f.take(1 << 20).read_to_end(&mut v));
            said = String::from_utf8_lossy(&v).into_owned();
            let _ = empty(f);
        }
        let out = out.join().unwrap_or_default();
        if out.len() as u64 > MOST {
            return Err(Trouble::Other(TOO_LARGE.into()));
        }
        judge(code, &out, &said)
    }

    /// `None` when it is still what `etag` names, which costs nothing of the allowance.
    fn get<T: DeserializeOwned>(&self, path: &str, etag: Option<&str>) -> Result<(Option<Page<T>>, Option<u64>), Trouble> {
        let known = etag.map(|e| format!("If-None-Match: {e}"));
        let mut args = vec!["--method", "GET", path];
        if let Some(h) = &known {
            args.extend(["--header", h]);
        }
        let a = self.api(&args)?;
        if a.status == 304 {
            return Ok((None, a.until));
        }
        let body = serde_json::from_str(&a.body).map_err(|_| Trouble::Other("the answer could not be read".into()))?;
        Ok((Some(Page { etag: a.etag, body }), a.until))
    }

    /// A list that is asked for whole each time, and until when to leave GitHub alone.
    pub fn list<T: DeserializeOwned>(&self, path: &str) -> Result<(Vec<T>, Option<u64>), Trouble> {
        self.get(path, None).map(|(page, until)| (page.map(|p| p.body).unwrap_or_default(), until))
    }

    /// The list, and until when to leave GitHub alone. The files are the first thing to go: if they are
    /// too much for GitHub, the list is asked for once more without them.
    pub fn inbox(&self) -> Result<(Inbox, Option<u64>), Trouble> {
        let ask = |query| self.api(&["graphql", "--raw-field", &format!("query={query}")]);
        let start = Instant::now();
        let a = match ask(QUERY) {
            Err(e) if e == problems(502) || e == problems(504) || too_much(&e, start.elapsed()) => ask(WITHOUT_FILES)?,
            a => a?,
        };
        Ok((listed(&a.body)?, a.until))
    }

    /// Where each of these is and what it is now, and until when to leave GitHub alone. Nothing for one it
    /// doesn't tell about, and with each whether GitHub did answer about it, or an error got in the way.
    fn states(&self, of: &[Sought]) -> Result<(Vec<Told>, Option<u64>), Trouble> {
        let mut query = "query states {".to_owned();
        for (i, Sought { repo, number, sent }) in of.iter().enumerate() {
            // The names go into the query, so nothing else may.
            let (owner, name) = repo.split_once('/').filter(|_| own_name(repo)).ok_or_else(odd_name)?;
            query += &match sent {
                None => format!(" p{i}: repository(owner: \"{owner}\", name: \"{name}\") {{ nameWithOwner pullRequest(number: {number}) {{ state }} }}"),
                Some(_) => format!(" o{i}: repository(owner: \"{owner}\", name: \"{name}\") {{ nameWithOwner pullRequest(number: {number}) {{ state closedAt }} parent {{ nameWithOwner pullRequest(number: {number}) {{ state closedAt headRepository {{ nameWithOwner }} }} }} }}"),
            };
        }
        let a = self.api(&["graphql", "--raw-field", &format!("query={query} }}")])?;
        let v: Value = serde_json::from_str(&a.body).map_err(|_| Trouble::Other("the answer could not be read".into()))?;
        // It can also say no with 200, next to what it did answer.
        let errors = v["errors"].as_array().map(Vec::as_slice).unwrap_or_default();
        if let Some(e) = errors.iter().find(|e| matches!(e["type"].as_str(), Some("RATE_LIMITED" | "RATE_LIMIT"))) {
            return Err(left_out(e, "GitHub did not answer"));
        }
        let is = |(i, s): (usize, &Sought)| {
            let alias = format!("{}{i}", if s.sent.is_some() { 'o' } else { 'p' });
            let said = &v["data"][&alias];
            // That something isn't there is an answer. An error that names no item is about all of them.
            let sure = v["data"].is_object() && errors.iter().all(|e| e["type"] == "NOT_FOUND" || e["path"][0].as_str().is_some_and(|at| at != alias));
            let is = match s.sent {
                None => state(&said["pullRequest"]).map(|state| (s.repo.clone(), state)),
                Some(sent) => sent_from(said, sent),
            };
            Told { is, sure, name: said["nameWithOwner"].as_str().map(str::to_owned) }
        };
        Ok((of.iter().enumerate().map(is).collect(), a.until))
    }

    /// Asks `query` about a pull request, and until when to leave GitHub alone.
    pub fn about(&self, query: &str, p: &Pull) -> Result<(String, Option<u64>), Trouble> {
        p.api().ok_or_else(odd_name)?;
        let (owner, name) = p.repo.split_once('/').ok_or_else(odd_name)?;
        let a = self.api(&["graphql", "--raw-field", &format!("query={query}"), "--raw-field", &format!("owner={owner}"), "--raw-field", &format!("name={name}"), "--field", &format!("number={}", p.number)])?;
        Ok((a.body, a.until))
    }

    /// The newest reviews and comments of a long conversation, and until when to leave GitHub alone.
    fn newest(&self, p: &Pull) -> Result<(Newest, Option<u64>), Trouble> {
        let (body, until) = self.about(NEWEST, p)?;
        Ok((newest(&body)?, until))
    }

    /// The checks that fail on the commit of `p`, and until when to leave GitHub alone.
    /// Also why some of them are missing, if asking again may bring them.
    fn failing(&self, p: &Pull) -> Result<(Failing, Option<Trouble>, Option<u64>), Trouble> {
        p.api().ok_or_else(odd_name)?;
        let (owner, name) = p.repo.split_once('/').ok_or_else(odd_name)?;
        let vars = [format!("query={FAILING}"), format!("owner={owner}"), format!("name={name}"), format!("sha={}", p.head_sha)];
        let [query, owner, name, sha] = &vars;
        let a = self.api(&["graphql", "--raw-field", query, "--raw-field", owner, "--raw-field", name, "--raw-field", sha])?;
        let (f, trouble) = failing(&a.body)?;
        Ok((f, trouble, a.until))
    }

    /// The pull request as it is now. `me` is whose reviews matter.
    pub fn now(&self, p: &Pull, me: &str) -> Result<Now, Trouble> {
        p.api().ok_or_else(odd_name)?;
        let (owner, name) = p.repo.split_once('/').ok_or_else(odd_name)?;
        let vars = [format!("query={ONE}"), format!("owner={owner}"), format!("name={name}"), format!("me={me}"), format!("number={}", p.number)];
        let [query, owner, name, me, number] = &vars;
        let a = self.api(&["graphql", "--raw-field", query, "--raw-field", owner, "--raw-field", name, "--raw-field", me, "--field", number])?;
        let mut now = one(&a.body)?;
        if (&now.pull.head_sha, &now.pull.base) == (&p.head_sha, &p.base) {
            // The files are not asked for again: the same commit into the same branch touches the same.
            now.pull.touched.clone_from(&p.touched);
        }
        Ok(now)
    }

    /// Merges it, only if `p` is still at the commit that was seen. `hold` stays locked until it is over.
    pub fn merge(&self, p: &Pull, method: &str, hold: &File) -> Result<(), Trouble> {
        let at = format!("{}/pulls/{}/merge", p.api().ok_or_else(odd_name)?, p.number);
        let a = self.call(&["--method", "PUT", &at, "--input", "-"], Some(&json!({ "sha": p.head_sha, "merge_method": method })), Some(hold))?;
        let v: Value = serde_json::from_str(&a.body).unwrap_or_default();
        // Anything else is not a yes, and has to be looked at.
        if v["merged"] == true { Ok(()) } else { Err(Trouble::Other("the answer could not be read".into())) }
    }

    /// Reviews the commit that was seen. `event` is `APPROVE`, `REQUEST_CHANGES` or `COMMENT`.
    pub fn review(&self, p: &Pull, event: &str, body: &str, hold: &File) -> Result<(), Trouble> {
        let at = format!("{}/pulls/{}/reviews", p.api().ok_or_else(odd_name)?, p.number);
        self.call(&["--method", "POST", &at, "--input", "-"], Some(&json!({ "commit_id": p.head_sha, "event": event, "body": body })), Some(hold)).map(|_| ())
    }
}

/// Whether it is the name of a repository, `owner/name`, and can go in an address.
pub fn own_name(repo: &str) -> bool {
    let fine = |s: &str| !["", ".", ".."].contains(&s) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    repo.split_once('/').is_some_and(|(owner, name)| fine(owner) && fine(name))
}

fn odd_name() -> Trouble {
    Trouble::Other("unexpected repository name".into())
}

/// GitHub did not manage to answer. It says so with 502 or 504 when it ran out of time.
fn problems(status: u16) -> Trouble {
    Trouble::Other(format!("it is having problems ({status})"))
}

/// What came of running `gh`, from its exit code and what it printed.
fn judge(code: Option<i32>, out: &str, err: &str) -> Result<Answer, Trouble> {
    let Some(a) = answer(out) else {
        let said = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("gh gave no answer");
        let low = err.to_lowercase();
        return Err(if code == Some(4) || low.contains("gh auth login") {
            Trouble::SignedOut
        } else if ["dial tcp", "lookup", "connect", "timeout", "tls", "network", "eof"].iter().any(|w| low.contains(w)) {
            Trouble::Offline
        } else {
            Trouble::Other(short(said, 120))
        });
    };
    let said = || {
        let v: Value = serde_json::from_str(&a.body).unwrap_or_default();
        // Some answers keep the reason in a list, under a message that only says it failed.
        let list: Vec<&str> = v["errors"].as_array().into_iter().flatten().filter_map(|e| e.as_str().or(e["message"].as_str())).collect();
        let why = if list.is_empty() { v["message"].as_str().unwrap_or("no reason given").to_owned() } else { list.join("\n") };
        reason(&why)
    };
    match a.status {
        200..300 | 304 => Ok(a),
        401 => Err(Trouble::SignedOut),
        403 | 429 if a.spent || brief(&said()).to_lowercase().contains("rate limit") => Err(Trouble::Limited(a.until.unwrap_or(now() + SOON))),
        500.. => Err(problems(a.status)),
        s => Err(Trouble::Refused(s, said())),
    }
}

/// The status, headers and body `gh api --include` prints.
fn answer(out: &str) -> Option<Answer> {
    let mut a = Answer { status: out.strip_prefix("HTTP/")?.split_whitespace().nth(1)?.parse().ok()?, ..Answer::default() };
    let (mut left, mut most, mut reset) = (None, None, None);
    let mut rest = out;
    while let Some((line, more)) = rest.split_once('\n') {
        rest = more;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let Some((name, v)) = line.split_once(": ") else { continue };
        match name.to_ascii_lowercase().as_str() {
            "etag" => a.etag = Some(v.to_owned()),
            "x-ratelimit-remaining" => left = v.parse::<u64>().ok(),
            "x-ratelimit-limit" => most = v.parse::<u64>().ok(),
            "x-ratelimit-reset" => reset = v.parse::<u64>().ok(),
            "retry-after" => (a.until, a.spent) = (v.parse::<u64>().ok().map(|s| now() + s), true),
            _ => {}
        }
    }
    a.body = rest.to_owned();
    a.spent |= left == Some(0);
    if let (Some(left), Some(most), Some(reset)) = (left, most, reset)
        && left * 10 <= most
    {
        // The last tenth is for the person and their agents.
        a.until = a.until.max(Some(reset));
    }
    Some(a)
}

fn listed(body: &str) -> Result<Inbox, Trouble> {
    let v: Value = serde_json::from_str(body).map_err(|_| Trouble::Other("the answer could not be read".into()))?;
    let error = v["errors"].get(0);
    let Some(login) = v["data"]["viewer"]["login"].as_str() else {
        return Err(match error {
            Some(e) if e["type"] == "RATE_LIMITED" => Trouble::Limited(now() + LATE),
            e => Trouble::Other(short(e.and_then(|e| e["message"].as_str()).unwrap_or("the answer had no pull requests"), 120)),
        });
    };
    // Files that didn't come leave no pull request out, and each one says so itself.
    let error = v["errors"].as_array().into_iter().flatten().find(|e| !e["path"].as_array().is_some_and(|p| p.iter().any(|at| at == "files")));
    let mut i = Inbox { login: login.into(), read: now(), refused: error.map(|e| short(e["message"].as_str().unwrap_or("something was left out"), 120)), forks: true, ..Inbox::default() };
    for part in ["mine", "asked"] {
        let Some(nodes) = v["data"][part]["nodes"].as_array() else {
            // Taking this for an empty list would make every PR in it disappear.
            return Err(Trouble::Other(i.refused.unwrap_or("the list came back incomplete".into())));
        };
        i.more += (v["data"][part]["issueCount"].as_u64().unwrap_or(0) as u32).saturating_sub(nodes.len() as u32);
        for p in nodes.iter().filter_map(|n| pull(n, login)) {
            if !i.pulls.iter().any(|o| o.same(&p)) {
                i.pulls.push(p);
            }
        }
    }
    Ok(i)
}

/// Why something is not in an answer, from the error that came with it.
pub fn left_out(error: &Value, or: &str) -> Trouble {
    let said = reason(error["message"].as_str().unwrap_or(or));
    match error["type"].as_str() {
        Some("RATE_LIMITED" | "RATE_LIMIT") => Trouble::Limited(now() + LATE),
        Some("NOT_FOUND") => Trouble::Refused(404, said),
        Some("FORBIDDEN") => Trouble::Refused(403, said),
        _ => Trouble::Other(said),
    }
}

fn one(body: &str) -> Result<Now, Trouble> {
    let v: Value = serde_json::from_str(body).map_err(|_| Trouble::Other("the answer could not be read".into()))?;
    let (repo, error) = (&v["data"]["repository"], &v["errors"][0]);
    let p = &repo["pullRequest"];
    let login = v["data"]["viewer"]["login"].as_str().unwrap_or_default();
    let Some(pull) = pull(p, login).filter(|_| !login.is_empty()) else { return Err(left_out(error, "the pull request was not in the answer")) };
    let state = state(p).ok_or_else(|| Trouble::Other("the answer could not be read".into()))?;
    let ways = [("SQUASH", "squashMergeAllowed", "squash"), ("MERGE", "mergeCommitAllowed", "merge"), ("REBASE", "rebaseMergeAllowed", "rebase")];
    let allowed = || ways.iter().filter(|w| repo[w.1] == true);
    let method = allowed().find(|w| repo["viewerDefaultMergeMethod"] == w.0).or(allowed().next()).map_or("merge", |w| w.2);
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let said = |r: &&Value| r["state"] != "PENDING" && (r["state"] != "COMMENTED" || !text(&r["body"]).is_empty());
    let last = p["reviews"]["nodes"].as_array().and_then(|r| r.iter().rev().find(said));
    Ok(Now {
        warnings: warnings(p),
        login: login.into(),
        pull,
        state,
        blocked: p["mergeStateStatus"] == "BLOCKED",
        method,
        review: last.map(|r| (text(&r["state"]), text(&r["body"]), text(&r["commit"]["oid"]))),
    })
}

fn newest(body: &str) -> Result<Newest, Trouble> {
    let v: Value = serde_json::from_str(body).map_err(|_| Trouble::Other("the answer could not be read".into()))?;
    let p = &v["data"]["repository"]["pullRequest"];
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let count = |v: &Value| v.as_u64().map(|n| n as usize);
    let raw = |n: &Value| RawNote {
        id: n["fullDatabaseId"].as_str().and_then(|id| id.parse().ok()),
        user: text(&n["author"]["login"]).map(|login| RawUser { login }),
        body: text(&n["body"]),
        state: text(&n["state"]),
        path: None,
        created_at: text(&n["createdAt"]),
        submitted_at: text(&n["submittedAt"]),
    };
    let part = |v: &Value| Some(Part { total: count(&v["totalCount"])?, last: v["nodes"].as_array()?.iter().filter(|n| !n.is_null()).map(raw).collect() });
    let all = || Some(Newest { total: count(&p["totalCommentsCount"])?, reviews: part(&p["reviews"])?, comments: part(&p["comments"])? });
    all().ok_or_else(|| left_out(&v["errors"][0], "the newest comments were not in the answer"))
}

fn failing(body: &str) -> Result<(Failing, Option<Trouble>), Trouble> {
    let v: Value = serde_json::from_str(body).map_err(|_| Trouble::Other("the answer could not be read".into()))?;
    let commit = &v["data"]["repository"]["object"];
    let suites = &commit["checkSuites"];
    let Some(all) = suites["nodes"].as_array() else { return Err(left_out(&v["errors"][0], "the failing checks were not in the answer")) };
    // What GitHub could not work out is null.
    let nodes = |v: &Value| v["nodes"].as_array().into_iter().flatten().filter(|n| !n.is_null()).cloned().collect::<Vec<_>>();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    // Names repeat between workflows, so a run only takes the place of another of the same one.
    let same = |s: &Value, name: &Value| {
        let w = &s["workflowRun"];
        w["workflow"]["databaseId"].as_u64().map(|id| (id, text(&w["event"]), text(name)))
    };
    // The newest run of each, and the suite it is in: two jobs of one may share a name.
    let mut newest = HashMap::new();
    for (i, s) in all.iter().enumerate() {
        for r in nodes(&s["last"]).iter().chain(&nodes(&s["bad"])) {
            if let Some(k) = same(s, &r["name"]) {
                let at = newest.entry(k).or_insert((0, i));
                *at = (*at).max((r["databaseId"].as_u64().unwrap_or(0), i));
            }
        }
    }
    let count = |v: &Value| v["totalCount"].as_u64().unwrap_or(u64::MAX);
    let mut f = Failing { cut: count(suites) > all.len() as u64, ..Failing::default() };
    let mut broken = !v["errors"].is_null() || all.iter().any(Value::is_null);
    for (i, s) in all.iter().enumerate() {
        let bad = nodes(&s["bad"]);
        broken |= s["bad"]["nodes"].as_array().is_none_or(|n| n.len() > bad.len());
        f.cut |= count(&s["bad"]) > bad.len() as u64;
        for r in bad {
            let id = r["databaseId"].as_u64();
            f.seen.extend(id);
            if same(s, &r["name"]).is_some_and(|k| newest[&k].1 != i) {
                f.replaced = true;
                continue;
            }
            f.runs.push(RawRun { id, name: text(&r["name"]), conclusion: Some(text(&r["conclusion"]).to_lowercase()), html_url: r["url"].as_str().map(str::to_owned) });
        }
    }
    let contexts = commit["status"]["contexts"].as_array().map_or(&[][..], Vec::as_slice);
    f.of = contexts.len();
    f.statuses = contexts.iter().map(|s| RawStatus { context: text(&s["context"]), state: text(&s["state"]).to_lowercase() }).filter(|s| s.passed() == Some(false)).collect();
    f.cut |= broken;
    Ok((f, broken.then(|| left_out(&v["errors"][0], "some failing checks were not in the answer"))))
}

fn state(p: &Value) -> Option<State> {
    match p["state"].as_str()? {
        "OPEN" => Some(State::Open),
        "MERGED" => Some(State::Merged),
        "CLOSED" => Some(State::Closed),
        _ => None,
    }
}

/// What GitHub said about one of them.
struct Told {
    is: Option<(String, State)>,
    /// It did answer about it: no error got in the way.
    sure: bool,
    /// What the repository that was asked about is called now.
    name: Option<String>,
}

/// A pull request to ask about.
struct Sought {
    repo: String,
    number: u32,
    /// Only the repository its evidence was sent from is known, and this is when. See [`sent_from`].
    sent: Option<u64>,
}

/// The pull request that evidence sent from the repository `v` at `sent` is about, if that is certain.
/// GitHub answers with the name a repository has now, also when asked by an older one.
fn sent_from(v: &Value, sent: u64) -> Option<(String, State)> {
    let (here, parent) = (v["nameWithOwner"].as_str()?, &v["parent"]);
    let whole = |of: &Value| of["nameWithOwner"].as_str().map(str::to_owned);
    let (own, theirs) = (&v["pullRequest"], &parent["pullRequest"]);
    let from_here = theirs["headRepository"]["nameWithOwner"].as_str().is_some_and(|r| r.eq_ignore_ascii_case(here));
    let (repo, p) = match (own.is_object(), theirs.is_object()) {
        (true, false) => (here.to_owned(), own),
        // One of a fork goes to the original, unless the fork has another one with that number.
        (false, true) if from_here => (whole(parent)?, theirs),
        _ => return None,
    };
    let state = state(p)?;
    // One that was over by then is only called the same: evidence is sent about an open one.
    (state == State::Open || p["closedAt"].as_str().and_then(seconds)? >= sent).then_some((repo, state))
}

fn warnings(p: &Value) -> Option<Vec<Warning>> {
    let reviews = p["said"]["nodes"].as_array()?;
    let mut all: Vec<&Value> = p["comments"]["nodes"].as_array()?.iter().chain(reviews).collect();
    for r in reviews {
        all.extend(r["comments"]["nodes"].as_array()?);
    }
    let mut found = Vec::new();
    for n in all {
        let who = n["author"]["login"].as_str().unwrap_or("ghost").trim_end_matches("[bot]");
        let said = first_line(n["body"].as_str()?);
        if alarm(who, &said) {
            let at = n["submittedAt"].as_str().or(n["createdAt"].as_str()).and_then(seconds).unwrap_or(0);
            found.push(Warning { who: who.into(), at, said });
        }
    }
    Some(found)
}

fn pull(v: &Value, login: &str) -> Option<Pull> {
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let count = |k: &str| v[k].as_u64().unwrap_or(0) as u32;
    // A deleted account has no name.
    let author = v["author"]["login"].as_str().unwrap_or("ghost");
    Some(Pull {
        repo: v["repository"]["nameWithOwner"].as_str()?.into(),
        from: v["headRepository"]["nameWithOwner"].as_str().map(str::to_owned),
        number: v["number"].as_u64()?.try_into().ok()?,
        head_sha: v["headRefOid"].as_str()?.into(),
        base_sha: v["baseRef"]["target"]["oid"].as_str().unwrap_or_default().into(),
        base: text("baseRefName"),
        title: text("title"),
        // Templates and tables leave mostly empty lines.
        body: short(&text("bodyText").split_whitespace().collect::<Vec<_>>().join(" "), LONG),
        author: author.into(),
        mine: author == login,
        draft: v["isDraft"].as_bool().unwrap_or(false),
        url: text("url"),
        opened: v["createdAt"].as_str().and_then(seconds).unwrap_or_else(now),
        updated: v["updatedAt"].as_str().and_then(seconds).unwrap_or(0),
        additions: count("additions"),
        deletions: count("deletions"),
        files: count("changedFiles"),
        touched: paths(&v["files"]).unwrap_or_default(),
        ci: match v["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"].as_str() {
            None => Ci::None,
            Some("SUCCESS") => Ci::Pass,
            Some("FAILURE" | "ERROR") => Ci::Fail,
            Some(_) => Ci::Running,
        },
        fits: match v["mergeable"].as_str() {
            Some("MERGEABLE") => Fits::Yes,
            Some("CONFLICTING") => Fits::Conflicts,
            _ => Fits::Unknown,
        },
        review: match v["reviewDecision"].as_str() {
            Some("APPROVED") => Review::Approved,
            Some("CHANGES_REQUESTED") => Review::Changes,
            Some("REVIEW_REQUIRED") => Review::Needed,
            _ => Review::None,
        },
    })
}

/// What the files of a pull request touch. Nothing if they did not come.
fn paths(files: &Value) -> Option<Touched> {
    let (of, nodes) = (files["totalCount"].as_u64()? as u32, files["nodes"].as_array()?);
    let read: Vec<&str> = nodes.iter().filter_map(|f| f["path"].as_str()).collect();
    let reading = match read.len() as u32 {
        0 if of > 0 => return None,
        n if n < of => Reading::Part { read: n, of },
        _ if nodes.iter().any(|f| f["changeType"] == "RENAMED") => Reading::Renamed,
        _ => Reading::All,
    };
    Some(Touched { zones: touched(read), reading })
}

/// Why GitHub said no, whole, with each of its reasons on a line.
fn reason(s: &str) -> String {
    short(&s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"), REASON)
}

/// The start of a reason, for where only a line fits.
pub fn brief(s: &str) -> String {
    short(&s.split_whitespace().collect::<Vec<_>>().join(" "), 160)
}

fn short(s: &str, most: usize) -> String {
    let s = s.trim();
    match s.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", s[..at].trim_end()),
        None => s.into(),
    }
}

/// `2026-12-22T04:09:35Z` in seconds since 1970.
pub fn seconds(s: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<u64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    if y < 1970 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Years that start in March, so a leap day comes last.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 1;
    Some((days - 719_468) * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?)
}

/// One answer, and the tag that asks whether it is still the same.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Page<T> {
    etag: Option<String>,
    body: T,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct RawFile {
    filename: String,
    #[serde(default)]
    previous_filename: Option<String>,
    status: String,
    /// Missing for binary and very large files.
    #[serde(default)]
    patch: Option<String>,
    /// Ends in the commit it was read from.
    #[serde(default)]
    contents_url: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct RawRuns {
    check_runs: Vec<RawRun>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct RawRun {
    /// Missing in what an older version kept.
    #[serde(default)]
    id: Option<u64>,
    name: String,
    conclusion: Option<String>,
    /// Missing in what an older version kept.
    #[serde(default)]
    html_url: Option<String>,
}

impl RawRun {
    fn passed(&self) -> Option<bool> {
        self.conclusion.as_deref().map(|c| matches!(c, "success" | "neutral" | "skipped"))
    }
}

/// Results reported the older way, by services outside GitHub Actions.
#[derive(Clone, Default, Serialize, Deserialize)]
struct RawStatuses {
    /// Missing in what an older version kept.
    #[serde(default)]
    total_count: usize,
    statuses: Vec<RawStatus>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct RawStatus {
    context: String,
    state: String,
}

impl RawStatus {
    fn passed(&self) -> Option<bool> {
        (!matches!(self.state.as_str(), "pending" | "expected")).then_some(self.state == "success")
    }
}

/// The checks that fail, when there are more checks than fit in a page.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Failing {
    runs: Vec<RawRun>,
    statuses: Vec<RawStatus>,
    /// How many statuses these were taken from.
    of: usize,
    /// Every run that failed, also the ones left out.
    seen: HashSet<u64>,
    /// GitHub had more to say than it did.
    cut: bool,
    /// Some that failed are left out, because they ran again.
    replaced: bool,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct RawUser {
    login: String,
}

/// A review, a comment on a line, or a comment on the PR.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct RawNote {
    /// Missing in what an older version kept.
    #[serde(default)]
    id: Option<u64>,
    user: Option<RawUser>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    submitted_at: Option<String>,
}

/// The end of a conversation that doesn't fit in one page.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Newest {
    /// Everything with words in it: comments, comments on lines, and reviews that say something.
    total: usize,
    reviews: Part,
    comments: Part,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Part {
    total: usize,
    last: Vec<RawNote>,
}

impl Part {
    /// The ones that are not in the first page.
    fn after<'a>(&'a self, first: &[RawNote]) -> Vec<&'a RawNote> {
        let there: HashSet<_> = first.iter().map(|n| n.id).collect();
        self.last.iter().filter(|n| !there.contains(&n.id)).collect()
    }
}

/// Everything read about one PR, as it is kept on disk. The list tells when it is out of date, so
/// GitHub is only asked about a PR that changed.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Kept {
    repo: String,
    number: u32,
    /// The commit `files` is about, and the one the checks are.
    head: String,
    checked: String,
    /// The [`Pull::updated`] and [`Pull::ci`] these are good for. Nothing until all of it was read.
    #[serde(default)]
    updated: Option<u64>,
    #[serde(default)]
    ci: Option<Ci>,
    files: Page<Vec<RawFile>>,
    runs: Page<RawRuns>,
    statuses: Page<RawStatuses>,
    reviews: Page<Vec<RawNote>>,
    lines: Page<Vec<RawNote>>,
    comments: Page<Vec<RawNote>>,
    /// Nothing if the pages above have all of it.
    #[serde(default)]
    newest: Option<Newest>,
    /// The end of a long conversation could not be read the last time.
    #[serde(default)]
    late: bool,
    /// Nothing if none fails or the pages above have all of them.
    #[serde(default)]
    failing: Option<Failing>,
    /// The checks that fail could not be read the last time.
    #[serde(default)]
    unnamed: bool,
}

impl Kept {
    fn load(dir: &Path, p: &Pull) -> Option<Kept> {
        read(&p.file(dir)).filter(|k: &Kept| (k.number, &k.repo) == (p.number, &p.repo))
    }

    /// Whether the code and comments, and the checks, may be other ones by now.
    fn old(&self, p: &Pull) -> (bool, bool) {
        let pushed = self.checked != p.head_sha;
        // An older version kept the first page of a long conversation as if it were all of it.
        let cut = self.newest.is_none() && self.long();
        // And the first page of many checks.
        let hidden = p.ci == Ci::Fail && self.failing.is_none() && self.crowded();
        (pushed || cut || self.updated != Some(p.updated), pushed || hidden || p.ci == Ci::Running || self.ci != Some(p.ci))
    }

    /// Asks for what may have changed. Returns whether anything did, until when to stop, and what failed.
    fn refresh(&mut self, gh: &Gh, p: &Pull) -> (bool, Option<u64>, Option<Trouble>) {
        let Some(at) = p.api() else { return (false, None, Some(odd_name())) };
        let (talk, checks) = self.old(p);
        (self.repo, self.number) = (p.repo.clone(), p.number);
        let mut changed = false;
        for page in [&mut self.reviews, &mut self.comments] {
            // Without numbers there is no telling which ones the newest repeat.
            page.etag.take_if(|_| page.body.iter().any(|n| n.id.is_none()));
        }
        if self.checked != p.head_sha {
            self.checked.clone_from(&p.head_sha);
            (self.runs, self.statuses) = (Page::default(), Page::default());
            (self.failing, self.unnamed) = (None, false);
            changed = true;
        }
        let (n, sha) = (p.number, &p.head_sha);
        let (mut until, mut trouble) = (None, None);
        let (files, said, ran) = thread::scope(|s| {
            macro_rules! ask {
                ($when:ident, $page:ident, $path:expr) => {{
                    let page = &mut self.$page;
                    let path = $path;
                    $when.then(|| {
                        s.spawn(move || {
                            gh.get(&path, page.etag.as_deref()).map(|(new, until)| {
                                let changed = new.is_some();
                                if let Some(new) = new {
                                    *page = new;
                                }
                                (changed, until)
                            })
                        })
                    })
                }};
            }
            let files = ask!(talk, files, format!("{at}/pulls/{n}/files?per_page=100"));
            let said = [
                ask!(talk, reviews, format!("{at}/pulls/{n}/reviews?per_page=100")),
                ask!(talk, lines, format!("{at}/pulls/{n}/comments?per_page=100&sort=created&direction=desc")),
                ask!(talk, comments, format!("{at}/issues/{n}/comments?per_page=100")),
            ];
            let ran = [
                ask!(checks, runs, format!("{at}/commits/{sha}/check-runs?per_page=100")),
                ask!(checks, statuses, format!("{at}/commits/{sha}/status?per_page=100")),
            ];
            // One that was not asked for is as good as one that said "nothing new".
            let done = |h: Option<thread::ScopedJoinHandle<_>>| h.map_or(Ok((false, None)), |h| h.join().unwrap_or(Err(Trouble::Other("the request failed".into()))));
            (done(files), said.map(done), ran.map(done))
        });
        // The tag of a full first page stays the same when something is written after it, so this is
        // asked for whatever the pages said.
        let end = if !talk || said.iter().any(Result::is_err) {
            Ok((false, None))
        } else if self.long() {
            gh.newest(p).map(|(new, until)| {
                let changed = self.newest.as_ref() != Some(&new);
                self.newest = Some(new);
                (changed, until)
            })
        } else {
            Ok((self.newest.take().is_some(), None))
        };
        if talk {
            let late = self.long() && said.iter().chain([&end]).any(Result::is_err);
            changed |= std::mem::replace(&mut self.late, late) != late;
        }
        // A tag says nothing about the checks after the first page either.
        let named = if !checks || ran.iter().any(Result::is_err) {
            Ok((false, None))
        } else if p.ci == Ci::Fail && self.crowded() {
            gh.failing(p).and_then(|(new, trouble, until)| {
                let new = Some(new);
                let differs = self.failing != new;
                changed |= differs;
                self.failing = new;
                trouble.map_or(Ok((differs, until)), Err)
            })
        } else {
            Ok((self.failing.take().is_some(), None))
        };
        if checks {
            let unnamed = self.crowded() && ran.iter().chain([&named]).any(Result::is_err);
            changed |= std::mem::replace(&mut self.unnamed, unnamed) != unnamed;
        }
        if files.is_ok() {
            // A push since the list was read makes these the files of another commit.
            let of = self.files.body.first().and_then(|f| f.contents_url.rsplit_once("?ref=")).map_or(p.head_sha.as_str(), |(_, sha)| sha);
            changed |= self.head != of;
            self.head = of.to_owned();
        }
        self.updated = (files.is_ok() && self.head == p.head_sha && said.iter().chain([&end]).all(Result::is_ok)).then_some(p.updated);
        self.ci = ran.iter().chain([&named]).all(Result::is_ok).then_some(p.ci);
        for r in [files].into_iter().chain(said).chain([end]).chain(ran).chain([named]) {
            match r {
                Ok((c, u)) => {
                    changed |= c;
                    until = until.max(u);
                }
                Err(e) => {
                    if let Trouble::Limited(u) = e {
                        until = until.max(Some(u));
                    }
                    trouble = trouble.or(Some(e));
                }
            }
        }
        (changed, until, trouble)
    }

    /// Whether a page is full, so there may be more than was read.
    fn long(&self) -> bool {
        [&self.reviews, &self.lines, &self.comments].iter().any(|p| p.body.len() >= PAGE)
    }

    /// Whether there may be more checks than were read.
    fn crowded(&self) -> bool {
        self.runs.body.check_runs.len() >= PAGE || self.statuses.body.statuses.len() >= PAGE
    }

    pub fn detail(&self) -> Detail {
        let (runs, statuses) = (&self.runs.body.check_runs, &self.statuses.body);
        let f = self.failing.as_ref();
        let cut = f.is_some_and(|f| self.unnamed || f.cut || f.of < statuses.total_count);
        // What fails was asked for on its own. If not all of it came, the pages may have more.
        let known = |f: &Failing, r: &RawRun| r.id.map_or_else(|| f.runs.iter().any(|o| o.name == r.name), |id| f.seen.contains(&id));
        let ran = runs.iter().filter(|r| r.passed() != Some(false) || f.is_none_or(|f| cut && !known(f, r)));
        let told = statuses.statuses.iter().filter(|s| s.passed() != Some(false) || f.is_none_or(|f| cut && !f.statuses.iter().any(|o| o.context == s.context)));
        let mut checks: Vec<Check> = ran
            .chain(f.iter().flat_map(|f| &f.runs))
            .map(|r| Check { name: r.name.clone(), url: r.html_url.clone().filter(|u| u.starts_with(SITE)), passed: r.passed() })
            .collect();
        checks.extend(told.chain(f.iter().flat_map(|f| &f.statuses)).map(|s| Check { name: s.context.clone(), url: None, passed: s.passed() }));
        let missed = if cut || self.unnamed || f.is_none() && self.ci == Some(Ci::Fail) && self.crowded() {
            Missed::Unread
        } else if f.is_some_and(|f| f.replaced) && checks.iter().all(|c| c.passed != Some(false)) {
            Missed::Replaced
        } else {
            Missed::Nothing
        };
        let (mut reviews, mut comments): (Vec<_>, Vec<_>) = (self.reviews.body.iter().collect(), self.comments.body.iter().collect());
        let mut unseen = Unseen::Nothing;
        if let Some(n) = &self.newest {
            reviews.extend(n.reviews.after(&self.reviews.body));
            comments.extend(n.comments.after(&self.comments.body));
            let words = reviews.iter().filter(|r| r.body.as_ref().is_some_and(|b| !b.is_empty())).count() + self.lines.body.len() + comments.len();
            // GitHub leaves reviews without words out of its total, so those are counted on their own.
            let silent = n.reviews.total.saturating_sub(reviews.len()) + n.comments.total.saturating_sub(comments.len());
            unseen = Some(n.total.saturating_sub(words).max(silent)).filter(|&n| n > 0).map_or(Unseen::Nothing, Unseen::Older);
        }
        if self.late || self.newest.is_none() && self.long() {
            unseen = Unseen::Newest;
        }
        let mut notes: Vec<Note> = reviews.into_iter().chain(&self.lines.body).chain(comments).filter_map(note).collect();
        notes.sort_by_key(|n| std::cmp::Reverse(n.at));
        Detail { head: self.head.clone(), checked: self.checked.clone(), files: self.files.body.iter().map(file).collect(), checks, notes, unseen, missed }
    }
}

fn note(r: &RawNote) -> Option<Note> {
    let did = match r.state.as_deref() {
        Some("APPROVED") => "Approved",
        Some("CHANGES_REQUESTED") => "Requested changes",
        _ => "",
    };
    let line = first_line(r.body.as_deref().unwrap_or_default());
    let said = match (did, line.as_str()) {
        ("", "") => return None,
        (did, "") => did.into(),
        ("", line) => line.into(),
        (did, line) => format!("{did}: {line}"),
    };
    let who = r.user.as_ref().map_or("ghost", |u| u.login.trim_end_matches("[bot]"));
    Some(Note {
        who: who.into(),
        alarm: alarm(who, &line),
        said,
        place: r.path.clone().unwrap_or_default(),
        at: r.submitted_at.as_deref().or(r.created_at.as_deref()).and_then(seconds).unwrap_or(0),
    })
}

/// Whether a comment warns about security: by who wrote it, or by its first line. One that says all
/// is well doesn't, but only if it says nothing else: a warning too many is better than a hidden one.
fn alarm(who: &str, line: &str) -> bool {
    const BOTS: &[&str] = &["github-advanced-security", "gitguardian", "snyk-bot", "socket-security", "semgrep-app", "semgrep-code"];
    const WORDS: &[&str] = &["security", "vulnerab", "leaked", "exposed secret"];
    // "No new security issues found": what there is none of, and the words before and after it.
    const THINGS: &[&str] = &["issue", "issues", "problem", "problems", "vulnerability", "vulnerabilities", "alert", "alerts", "secret", "secrets", "risk", "risks", "finding", "findings", "warnings"];
    const BEFORE: &[&str] = &["new", "known", "open", "other", "security", "leaked", "exposed", "critical", "high"];
    const AROUND: &[&str] = &[
        "security", "vulnerability", "secret", "code", "dependency", "scan", "scanning", "check", "report", "result", "results", "summary", "found", "detected", "were", "was", "have", "been", "in", "this", "the", "pull", "request", "pr",
        "commit", "all", "clear", "passed",
    ];
    let line = line.to_lowercase();
    if line.contains("cve-") {
        return true;
    }
    // Each word, and whether a part of the sentence ends with it.
    let words: Vec<(&str, bool)> = line.split_whitespace().map(|w| (w.trim_matches(|c: char| !c.is_alphanumeric()), w.ends_with(|c: char| !c.is_alphanumeric()))).collect();
    let mut rest = Vec::new();
    let mut fine = false;
    let mut at = 0;
    while at < words.len() {
        if matches!(words[at], ("no" | "0" | "zero", false)) {
            let before = words[at + 1..].iter().take_while(|(w, end)| !end && BEFORE.contains(w)).count();
            if words.get(at + 1 + before).is_some_and(|(w, _)| THINGS.contains(w)) {
                (fine, at) = (true, at + before + 2);
                continue;
            }
        }
        rest.extend(Some(words[at].0).filter(|w| !w.is_empty()));
        at += 1;
    }
    if rest.is_empty() || fine && rest.iter().all(|w| AROUND.contains(w)) {
        return false;
    }
    let who = who.to_lowercase();
    let rest = rest.join(" ");
    BOTS.iter().any(|b| who.starts_with(b)) || WORDS.iter().any(|w| rest.contains(w))
}

/// The first line with words in it. Bots start with comments nobody sees and with callouts and boxes to tick.
fn first_line(body: &str) -> String {
    let mut rest = body;
    let mut seen = String::new();
    while let Some((before, hidden)) = rest.split_once("<!--") {
        seen.push_str(before);
        rest = hidden.split_once("-->").map_or("", |(_, after)| after);
    }
    seen.push_str(rest);
    let bare = |l: &str| l.trim_start_matches(|c: char| c.is_whitespace() || "#>*-_".contains(c)).trim_end_matches(|c: char| c.is_whitespace() || "*_".contains(c)).to_owned();
    let line = seen.lines().map(bare).find(|l| l.chars().any(char::is_alphanumeric) && !["[!", "[ ]", "[x]", "<"].iter().any(|s| l.starts_with(s)));
    short(&line.unwrap_or_default().replace("**", ""), 200)
}

fn file(r: &RawFile) -> FileDiff {
    // The names are set after, so one that looks like part of a patch can't be taken for one.
    let text = format!("diff --git a/x b/x\n--- a/x\n+++ b/x\n{}", r.patch.as_deref().unwrap_or_default());
    let mut f = parse(&text).into_iter().next().unwrap_or_else(|| FileDiff::from_texts("", "", ""));
    f.status = match r.status.as_str() {
        "added" => FileStatus::Added,
        "removed" => FileStatus::Deleted,
        "renamed" => FileStatus::Renamed,
        "copied" => FileStatus::Copied,
        _ => FileStatus::Modified,
    };
    let old = r.previous_filename.as_ref().unwrap_or(&r.filename);
    f.old_path = (f.status != FileStatus::Added).then(|| old.clone());
    f.new_path = (f.status != FileStatus::Deleted).then(|| r.filename.clone());
    f
}

/// Seconds to wait before looking again, after this many looks that found nothing new.
fn pace(quiet: u32) -> u64 {
    (SOON << quiet.min(4)).min(LATE)
}

/// Makes the folder readable only by its owner: private code ends up here. Nothing may be written
/// if that fails.
pub fn private(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// How much the window is being looked at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    /// Nobody can see it, so GitHub is left alone.
    Away,
    /// It can be seen, and another window is being used.
    Aside,
    #[default]
    Here,
    /// Whoever is looking asked to read it now.
    Again,
}

/// The window's side of [`watch`].
pub struct Line {
    /// Asks for what only an open PR needs, if what is kept of it is out of date.
    pub want: Sender<Pull>,
    /// Says how the window is looked at. Saying it again means it is being used.
    pub look: Sender<Look>,
    pub news: Receiver<News>,
}

/// Reads GitHub in the background: the list while someone looks at the window, and the PRs asked
/// for. `wake` is called whenever there is news.
pub fn watch(root: &Path, gh: impl Fn() -> Option<Gh> + Clone + Send + 'static, wake: Waker) -> Line {
    let dir = root.join("github");
    let (tx, news) = channel();
    let (want, wanted) = channel();
    let (look, looks) = channel();
    let tell = move |n| {
        let sent = tx.send(n).is_ok();
        wake();
        sent
    };
    thread::spawn({
        let (dir, gh, tell) = (dir.clone(), gh.clone(), tell.clone());
        move || watch_list(&dir, gh, &looks, tell)
    });
    thread::spawn(move || {
        watch_open(&dir, gh, |wait| wanted.recv_timeout(wait), |p, kept, trouble| tell(News::Pull { pull: Box::new(p.clone()), detail: kept.map(Kept::detail), trouble }));
    });
    Line { want, look, news }
}

/// What is on disk, without asking anyone: the list and the `n`th PR in it.
pub fn kept(root: &Path, n: usize) -> Vec<News> {
    let dir = root.join("github");
    let Some(i) = read::<Inbox>(&dir.join("inbox.json")) else { return Vec::new() };
    let pull = i.pulls.get(n).and_then(|p| Some(News::Pull { pull: Box::new(p.clone()), detail: Some(Kept::load(&dir, p)?.detail()), trouble: None }));
    [News::Inbox(i)].into_iter().chain(pull).collect()
}

/// What the list said last about a pull request, or nothing if it isn't there. An error if it
/// can't be told, because there is no list, it isn't whole, or another repository has that short name.
/// `owner` is the one of [`Pull::named`].
pub fn known(root: &Path, repo: &str, owner: Option<&str>, number: u32) -> Result<Option<Pull>, ()> {
    let i: Inbox = read(&root.join("github/inbox.json")).ok_or(())?;
    let other = i.pulls.iter().any(|p| p.number == number && p.called(repo));
    let mut found = i.pulls.into_iter().filter(|p| p.named(repo, owner, number));
    match (found.next(), found.next()) {
        (Some(p), None) => Ok(Some(p)),
        (Some(_), Some(_)) => Err(()),
        // An answer may have been given while that one was taken for it.
        (None, _) if other => Err(()),
        (None, _) if i.more == 0 && i.refused.is_none() => Ok(None),
        (None, _) => Err(()),
    }
}

/// The pull requests the list has with that number.
pub fn numbered(root: &Path, number: u32) -> Vec<Pull> {
    let pulls = read::<Inbox>(&root.join("github/inbox.json")).map(|i| i.pulls).unwrap_or_default();
    pulls.into_iter().filter(|p| p.number == number).collect()
}

/// The pull request that may be the one of a story, until a list says which fork each comes from.
pub fn unsure(root: &Path, repo: &str, owner: Option<&str>, number: u32) -> Option<Pull> {
    let i: Inbox = read(&root.join("github/inbox.json")).filter(|i: &Inbox| !i.forks)?;
    if i.pulls.iter().any(|p| p.named(repo, owner, number)) {
        return None;
    }
    i.pulls.into_iter().find(|p| p.unsure(repo, owner, number))
}

/// What the list said last about a pull request: the commit it is at, or nothing if it isn't there.
/// An error if it can't be told, because there is no list or it isn't whole.
pub fn head(root: &Path, repo: &str, owner: Option<&str>, number: u32) -> Result<Option<String>, ()> {
    known(root, repo, owner, number).map(|p| p.map(|p| p.head_sha))
}

/// A request that GitHub can tell is done, and whose it is, as in [`Pull::named`].
type Asked = (String, Option<String>, u32, Decision);

/// The requests there are now that GitHub can tell are done.
fn asked(root: &Path) -> Vec<Asked> {
    let all = inbox::everything(root);
    let stories = all.stories.into_iter().filter_map(|(s, d)| Some((s.repo, s.owner, s.pr, d?)));
    let bare = all.asked.into_iter().filter_map(|(pr, d)| Some((d.repo.clone()?, None, pr, d)));
    stories.chain(bare).filter(|(.., d)| !d.only.is_empty()).collect()
}

/// Takes back the ones among `before` that are done by this list. They are from before it was read: a
/// list can't say that something asked later is done. One that can't be taken back still counts, for
/// the window and for the agent, until the next list.
fn take_solved(root: &Path, before: &[Asked], i: &Inbox) {
    for (repo, owner, pr, d) in before {
        let mut found = i.pulls.iter().filter(|p| p.named(repo, owner.as_deref(), *pr));
        // Two could be meant when the owner was left out.
        if found.next().is_some_and(|g| d.solved(g)) && found.next().is_none() {
            let _ = inbox::retire(&inbox::folder(root, repo, *pr), d);
        }
    }
}

const NEVER: Duration = Duration::from_secs(86_400);

/// When to read the list next.
#[derive(Default)]
struct Pace {
    look: Look,
    /// The last time it was tried, in seconds since 1970, and whether that failed.
    tried: u64,
    failed: bool,
    /// How many times in a row there was nothing new.
    quiet: u32,
    /// Checks are running on some PR.
    running: bool,
    /// GitHub must be left alone until then.
    until: Option<u64>,
}

impl Pace {
    fn hear(&mut self, look: Look) {
        if look == Look::Again {
            // GitHub's own limit still counts.
            (self.look, self.quiet, self.tried) = (Look::Here, 0, 0);
            return;
        }
        if look == Look::Here {
            self.quiet = 0;
            if self.look != look && self.failed {
                // Back from signing in, perhaps.
                self.tried = 0;
            }
        }
        self.look = look;
    }

    /// Seconds from `now`, or nothing while nobody looks.
    fn wait(&self, now: u64) -> Option<u64> {
        let most = if self.running { RUNNING } else if self.failed { ASIDE } else { LATE };
        let calm = pace(self.quiet).min(most);
        let gap = match self.look {
            Look::Away => return None,
            Look::Aside => calm.max(ASIDE),
            Look::Here | Look::Again => calm,
        };
        // Never longer than the gap, in case the clock was set back.
        let next = (self.tried + gap).saturating_sub(now).min(gap);
        Some(next.max(self.until.map_or(0, |u| u.saturating_sub(now).min(3600))))
    }
}

/// Reads the list while somebody looks.
pub fn watch_list(dir: &Path, gh: impl Fn() -> Option<Gh>, looks: &Receiver<Look>, tell: impl Fn(News) -> bool) {
    let mut last: Option<Inbox> = read(&dir.join("inbox.json"));
    let mut pace = Pace::default();
    let mut heard = Heard::default();
    let running = |i: &Inbox| i.pulls.iter().any(|p| p.ci == Ci::Running);
    if let Some(i) = &last {
        // Opening the window again right away asks nothing.
        (pace.tried, pace.running) = (i.read, running(i));
        if !tell(News::Inbox(i.clone())) {
            return;
        }
    }
    loop {
        match pace.wait(now()) {
            Some(0) => {}
            wait => {
                match looks.recv_timeout(wait.map_or(NEVER, Duration::from_secs)) {
                    Ok(look) => pace.hear(look),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                continue;
            }
        }
        // What was said in the meantime, so one look at the window is not taken for several.
        for look in looks.try_iter() {
            pace.hear(look);
        }
        if pace.look == Look::Away {
            continue;
        }
        let before = dir.parent().map(asked).unwrap_or_default();
        let got = gh().ok_or(Trouble::Missing).and_then(|gh| gh.inbox());
        (pace.tried, pace.failed) = (now(), got.is_err());
        let news = match got {
            Ok((mut i, until)) => {
                if let Some(root) = dir.parent() {
                    // By what GitHub says now, without what it said before.
                    take_solved(root, &before, &i);
                }
                settle(&mut i, last.as_ref());
                let same = last.as_ref().is_some_and(|l| (&l.pulls, &l.login) == (&i.pulls, &i.login));
                pace.quiet = if same { pace.quiet + 1 } else { 0 };
                if !same {
                    heard = Heard::default();
                }
                (pace.running, pace.until) = (running(&i), until);
                if last.as_ref().is_some_and(|l| l.login != i.login) {
                    // Another account may not be allowed to read what this one was.
                    forget(dir, &Inbox::default());
                }
                // Before the list is kept: a request that waits for it needs to know if what isn't in it is open.
                if let (None, Some(gh), Some(root)) = (until, gh(), dir.parent()) {
                    pace.until = follow(root, &gh, &i, last.as_ref(), &mut heard);
                }
                if private(dir).is_ok() {
                    let _ = keep(dir, "inbox.json", &i);
                }
                forget(dir, &i);
                last = Some(i.clone());
                News::Inbox(i)
            }
            Err(e) => {
                pace.quiet += 1;
                pace.until = if let Trouble::Limited(u) = e { Some(u) } else { None };
                News::Trouble(e)
            }
        };
        if !tell(news) {
            return;
        }
        if let Some(u) = pace.until
            && !tell(News::Trouble(Trouble::Limited(u)))
        {
            return;
        }
    }
}

/// What [`follow`] heard from GitHub that spares asking again while the list stays the same.
#[derive(Default)]
struct Heard {
    /// What it had nothing certain to say about, by the repository asked about, the number and, if only
    /// that is known, when the evidence was sent.
    nothing: HashSet<(String, u32, Option<u64>)>,
    /// Open pull requests asked about by a name their repository no longer has, and the name it has now.
    moved: HashMap<(String, u32), String>,
}

/// Finds out what became of the PRs in the inbox that still wait and aren't in the list. Not being
/// there says little: it may only be that nobody asks for your review anymore. Returns until when to
/// leave GitHub alone. What can't be read now is asked for again with the next list.
fn follow(root: &Path, gh: &Gh, i: &Inbox, last: Option<&Inbox>, heard: &mut Heard) -> Option<u64> {
    const AT_ONCE: usize = 50;
    let all = inbox::everything(root);
    let stories = all.stories.iter().filter(|(_, d)| d.as_ref().is_none_or(|d| d.verdict == Verdict::Changes)).map(|(s, _)| (s.repo.as_str(), s.owner.as_deref().map(|o| (o, s.added)), s.pr));
    let asked = all.asked.iter().filter(|(_, d)| d.verdict == Verdict::Changes).filter_map(|(pr, d)| Some((d.repo.as_deref()?, None, *pr)));
    let mut todo = Vec::new();
    for (repo, sent, pr) in stories.chain(asked) {
        let owner = sent.map(|(o, _)| o);
        let dir = inbox::folder(root, repo, pr);
        let was = inbox::there(&dir).filter(|t| crate::wake::same_repo(&t.repo, repo));
        // Evidence that stays apart, after a transfer for one, has its pull request in the list under the
        // name GitHub gave for it.
        let there_listed = |p: &Pull| was.as_ref().is_some_and(|t| p.number == pr && p.repo.eq_ignore_ascii_case(&t.repo));
        if i.pulls.iter().any(|p| p.named(repo, owner, pr) || there_listed(p)) {
            if let Some(t) = was.filter(|t| t.state != State::Open) {
                // Opened again.
                let _ = inbox::keep_there(&dir, &There { state: State::Open, since: now(), ..t });
            }
            continue;
        }
        if was.as_ref().is_some_and(|t| t.state == State::Merged) {
            continue;
        }
        let known = || {
            let mut found = last?.pulls.iter().filter(|p| p.named(repo, owner, pr));
            let p = found.next().filter(|_| found.next().is_none())?;
            // The next list won't know its whole name anymore.
            let _ = inbox::keep_there(&dir, &There { repo: p.repo.clone(), state: State::Open, since: now() });
            Some(p.repo.clone())
        };
        let whole = was.as_ref().map(|t| t.repo.clone()).or_else(|| own_name(repo).then(|| repo.to_owned())).or_else(known);
        let sought = match (whole, sent) {
            (Some(repo), _) => Some(Sought { repo, number: pr, sent: None }),
            (None, Some((owner, at))) => Some(Sought { repo: owner.to_owned(), number: pr, sent: Some(at) }),
            _ => None,
        };
        // The list has it, under the name its repository has now.
        let listed = |to: &String| i.pulls.iter().any(|p| p.number == pr && p.repo.eq_ignore_ascii_case(to));
        let new = |s: &Sought| !heard.nothing.contains(&(s.repo.clone(), s.number, s.sent)) && (s.sent.is_some() || !heard.moved.get(&(s.repo.clone(), s.number)).is_some_and(listed));
        if let Some(sought) = sought.filter(|s| own_name(&s.repo) && new(s)) {
            todo.push((dir, repo, was.map(|t| t.state), sought));
        }
    }
    while !todo.is_empty() {
        let some: Vec<_> = todo.drain(..todo.len().min(AT_ONCE)).collect();
        let (places, of): (Vec<_>, Vec<_>) = some.into_iter().map(|(dir, repo, was, s)| ((dir, repo, was), s)).unzip();
        let (states, until) = match gh.states(&of) {
            Ok(v) => v,
            Err(Trouble::Limited(u)) => return Some(u),
            Err(_) => return None,
        };
        for (((dir, name, was), s), told) in places.iter().zip(&of).zip(states) {
            // The first time, where it is is news too. Under another name it couldn't be found again.
            if s.sent.is_none()
                && let Some(to) = told.name.filter(|_| matches!(told.is, Some((_, State::Open))))
            {
                heard.moved.insert((s.repo.clone(), s.number), to);
            }
            // A state that says nothing new is different: asking again is how its end is heard of.
            let nothing = told.sure && (s.sent.is_some() || told.is.is_none());
            let news = told.is.filter(|(repo, state)| if s.sent.is_some() { crate::wake::same_repo(repo, name) } else { *state != was.unwrap_or(State::Open) });
            if let Some((repo, state)) = news {
                let _ = inbox::keep_there(dir, &There { repo, state, since: now() });
            } else if nothing {
                heard.nothing.insert((s.repo.clone(), s.number, s.sent));
            }
        }
        if until.is_some() {
            return until;
        }
    }
    None
}

/// After each push GitHub takes a while to say whether it can be merged, and it asks itself again
/// now and then. What it said about the same two commits stands until then. It also forgets the fork a
/// pull request comes from once that is deleted, and it can't come from another one.
fn settle(i: &mut Inbox, last: Option<&Inbox>) {
    for p in i.pulls.iter_mut().filter(|p| p.from.is_none()) {
        p.from = last.and_then(|l| l.pulls.iter().find(|o| o.same(p))?.from.clone());
    }
    for p in i.pulls.iter_mut().filter(|p| p.fits == Fits::Unknown) {
        if let Some(old) = last.and_then(|l| l.pulls.iter().find(|o| o.same(p) && (&o.head_sha, &o.base_sha) == (&p.head_sha, &p.base_sha))) {
            p.fits = old.fits;
        }
    }
}

/// Deletes what was kept about PRs that are no longer in the list.
fn forget(dir: &Path, i: &Inbox) {
    let open: HashSet<PathBuf> = i.pulls.iter().map(|p| p.file(dir)).chain([dir.join("inbox.json")]).collect();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let at = e.path();
        if at.extension().is_some_and(|x| x == "json") && !open.contains(&at) {
            let _ = fs::remove_file(at);
        } else if at.extension().is_some_and(|x| x == "asked" || x == "code") && !open.contains(&at.with_extension("json")) {
            let _ = fs::remove_file(at);
        } else if at.extension().is_some_and(|x| x == "artifacts") && !open.contains(&at.with_extension("json")) && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = fs::remove_dir_all(at);
        }
    }
}

/// Reads the PRs asked for. `tell` gets each one with all that is kept of it if that is new, and what
/// could not be read. Has no clock of its own: the window asks again after each look at the list.
pub fn watch_open(dir: &Path, gh: impl Fn() -> Option<Gh>, mut wanted: impl FnMut(Duration) -> Result<Pull, RecvTimeoutError>, tell: impl Fn(&Pull, Option<&Kept>, Option<Trouble>) -> bool) {
    let mut open: Option<(Pull, Kept)> = None;
    let mut wait = NEVER;
    let mut paused = 0;
    loop {
        match wanted(wait) {
            Ok(p) => {
                let kept = match open.take() {
                    Some((was, kept)) if was.same(&p) => kept,
                    _ => {
                        let kept = Kept::load(dir, &p);
                        if let Some(k) = &kept
                            && !tell(&p, Some(k), None)
                        {
                            return;
                        }
                        kept.unwrap_or_default()
                    }
                };
                wait = if kept.old(&p) == (false, false) { NEVER } else { REST };
                open = Some((p, kept));
                continue;
            }
            Err(RecvTimeoutError::Timeout) => wait = NEVER,
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some((p, kept)) = &mut open else { continue };
        let (changed, until, trouble) = match gh() {
            _ if paused > now() => (false, Some(paused), Some(Trouble::Limited(paused))),
            None => (false, None, Some(Trouble::Missing)),
            Some(gh) => kept.refresh(&gh, p),
        };
        // Also when nothing came: it says what it is good for now.
        if (changed || trouble.is_none()) && private(dir).is_ok() {
            let _ = keep(dir, p.file(dir).file_name().and_then(|n| n.to_str()).unwrap_or("pull.json"), kept);
        }
        // Without this, a PR nothing was ever read about would say it is loading forever.
        if !tell(p, changed.then_some(&*kept), trouble) {
            return;
        }
        paused = until.unwrap_or(0);
    }
}

#[cfg(test)]
#[path = "github_tests.rs"]
pub mod tests;
