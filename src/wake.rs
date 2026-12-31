//! Tells the agent that made a pull request what the person asked for, in the thread where it works.
//! Today that is a thread of T3 Code, through its `t3` command. Without it nothing changes: the answer
//! is in the inbox folder and `twoup reply` reads it.
//!
//! It runs where the agents are, next to the folder. What is told is written down before it is sent, in
//! `wake.json` next to the answer, so each answer goes out once at most, whatever is closed or fails.

use crate::answer::{self, Got};
use crate::inbox::{self, Decision, Story, Verdict, keep, now, read};
use crate::{cli, github};
use rune::Waker;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

/// Seconds before an answer that is only on this machine is told. The notice with Undo is up for ten.
pub const WAIT: u64 = 12;
/// The same, counted from when the notice is found in use.
pub const HELD: u64 = 6;
const FILE: &str = "wake.json";
const PROJECTS: &str = "projects.json";
/// Seconds after which an answer is no longer fresh: Twoup was closed, or the computer slept. What was
/// asked may be done by now, so GitHub has to be read again first, and this long is it waited for.
const STALE: u64 = 60;
const PATIENCE: u64 = 1200;
/// Answers remembered for each pull request, and folders for each repository.
const ANSWERS: usize = 8;
const FOLDERS: usize = 4;
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 1000 });
const LIMIT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 30 });

/// What came of telling the agent.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// It can still be undone.
    Waiting,
    Sending,
    Sent,
    /// An agent read it first, with `twoup reply`.
    Read,
    /// There is no T3 Code here.
    Nowhere,
    /// Nobody was told, and why.
    Failed(String),
    /// It was sent, and nobody could tell what came of it.
    Unsure,
}

impl State {
    /// For the list, when it says more than that the PR waits for `who`.
    pub fn short(&self, who: &str) -> Option<String> {
        match self {
            State::Waiting | State::Sending | State::Nowhere => None,
            State::Sent => Some(format!("Sent to {who}")),
            State::Read => Some(format!("Read by {who}")),
            State::Failed(_) => Some(format!("Not sent to {who}")),
            State::Unsure => Some(format!("Not sure it reached {who}")),
        }
    }

    /// The whole of it, under the request.
    pub fn say(&self) -> Option<String> {
        match self {
            State::Waiting | State::Sending => None,
            State::Sent => Some("The agent has it: sent to its thread in T3 Code.".into()),
            State::Read => Some("The agent has it: it was read with twoup reply.".into()),
            State::Nowhere => Some("The agent gets it when it runs twoup reply.".into()),
            State::Failed(why) => Some(format!("The agent was not told: {}. It gets this when it runs twoup reply, or you can copy it.", why.trim_end_matches('.'))),
            State::Unsure => Some("T3 Code gave no answer, so the agent may not have it. Look at its thread before you copy it there.".into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Note {
    answer: Decision,
    /// Seconds since 1970.
    due: u64,
    /// GitHub has to be read after this for it to go, in seconds since 1970.
    #[serde(default)]
    since: u64,
    state: State,
    /// An agent read it with `twoup reply`, whatever came of telling it. Nothing in a note of 0.1.0,
    /// which had no place for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read: Option<bool>,
    /// The commit the pull request was at when the agent first got this, or when it started on its way
    /// to it. Nothing if that wasn't seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at: Option<String>,
    /// `add` showed it to the agent while refusing, so `at` is settled.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    shown: bool,
    /// The person copied it, to give it to the agent by hand.
    #[serde(default)]
    copied: bool,
}

/// The notes about one pull request, oldest first.
fn notes(dir: &Path) -> Vec<Note> {
    let mut v: Vec<Note> = read(&dir.join(FILE)).unwrap_or_default();
    // Also in 0.1.0, one that was read no longer waited.
    v.iter_mut().filter(|n| n.state == State::Waiting && n.read.is_none()).for_each(|n| n.read = Some(false));
    v
}

/// Changes the notes of a pull request, one at a time among all windows and agents.
fn edit<T>(dir: &Path, change: impl FnOnce(&mut Vec<Note>) -> T) -> io::Result<T> {
    let _lock = turn(dir.parent().unwrap_or(dir))?;
    let mut v = notes(dir);
    let was = v.clone();
    let out = change(&mut v);
    if v.is_empty() && !was.is_empty() {
        fs::remove_file(dir.join(FILE))?;
    } else if v != was {
        keep(dir, FILE, &v)?;
    }
    Ok(out)
}

fn turn(root: &Path) -> io::Result<File> {
    let f = File::options().create(true).truncate(false).write(true).open(root.join("wake.edit"))?;
    f.lock()?;
    Ok(f)
}

/// An answer is about to be written. Only a request for changes is told, `wait` seconds later.
pub fn expect(dir: &Path, d: &Decision, wait: u64) -> io::Result<()> {
    edit(dir, |v| push(v, d, wait))
}

fn push(v: &mut Vec<Note>, d: &Decision, wait: u64) {
    if d.verdict == Verdict::Changes && !v.iter().any(|n| n.answer == *d) {
        v.push(Note { answer: d.clone(), due: now() + wait, since: 0, state: State::Waiting, read: Some(false), at: None, shown: false, copied: false });
        v.drain(..v.len().saturating_sub(ANSWERS));
    }
}

/// An answer was written, or taken back. One that counts again after an undo was told already, or can't
/// be anymore.
pub fn note(dir: &Path, d: Option<&Decision>, wait: u64) -> io::Result<()> {
    edit(dir, |v| {
        if read::<Decision>(&dir.join("decision.json")).as_ref() != d {
            return;
        }
        match d {
            None => v.clear(),
            Some(d) => {
                // Whatever waited was about an answer that no longer counts.
                v.retain(|n| n.answer == *d || n.state != State::Waiting);
                push(v, d, wait);
            }
        }
    })
}

/// Takes an answer back before anyone is told, and says how far that had come. After this it can't start.
pub fn withdraw(dir: &Path, d: &Decision) -> Option<State> {
    let was = edit(dir, |v| {
        let at = v.iter().position(|n| n.answer == *d)?;
        Some(if v[at].state == State::Waiting { v.remove(at).state } else { v[at].state.clone() })
    });
    was.unwrap_or_else(|_| state(dir, d))
}

/// The person is still at the notice with Undo.
pub fn hold(dir: &Path) {
    let _ = edit(dir, |v| v.iter_mut().filter(|n| n.state == State::Waiting).for_each(|n| n.due = n.due.max(now() + HELD)));
}

/// The computer slept, and the notice with Undo did not count that time.
fn slept(root: &Path) {
    for dir in folders_in(root) {
        if notes(&dir).iter().any(|n| n.state == State::Waiting) {
            let _ = edit(&dir, |v| v.iter_mut().filter(|n| n.state == State::Waiting).for_each(|n| (n.due, n.since) = (n.due.max(now() + WAIT), now())));
        }
    }
}

fn folders_in(root: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path())
}

/// An agent is reading this answer, so it needn't be told.
pub fn heard(dir: &Path, d: &Decision, at: Option<String>) {
    if d.verdict != Verdict::Changes || has(dir, d) {
        return;
    }
    let _ = edit(dir, |v| match v.iter_mut().find(|n| n.answer == *d) {
        Some(n) => {
            first_got(n, at);
            n.read = Some(true);
            // What came of telling it stays, for the person to see.
            if n.state == State::Waiting {
                n.state = State::Read;
            }
        }
        None => {
            v.push(Note { answer: d.clone(), due: 0, since: 0, state: State::Read, read: Some(true), at, shown: false, copied: false });
            v.drain(..v.len().saturating_sub(ANSWERS));
        }
    });
}

/// `add` refused and showed this request. The agent still has to read it with `twoup reply`, but what it
/// pushes from now on is its answer.
pub fn shown(dir: &Path, d: &Decision, at: Option<String>) {
    let _ = edit(dir, |v| match v.iter_mut().find(|n| n.answer == *d) {
        Some(n) => {
            first_got(n, at);
            n.shown = true;
        }
        // Its note is gone if the pull request was closed before it went out, and then opened again.
        None => {
            v.push(Note { answer: d.clone(), due: 0, since: 0, state: State::Nowhere, read: Some(false), at, shown: true, copied: false });
            v.drain(..v.len().saturating_sub(ANSWERS));
        }
    });
}

/// The person copied a request to give it to the agent. It doesn't change what is told, nor when.
pub fn copied(dir: &Path, d: &Decision) {
    let _ = edit(dir, |v| match v.iter_mut().find(|n| n.answer == *d) {
        Some(n) => n.copied = true,
        None => v.push(Note { answer: d.clone(), due: 0, since: 0, state: State::Nowhere, read: Some(false), at: None, shown: false, copied: true }),
    });
}

/// Whether the agent has this answer, as far as its note says.
pub fn got(dir: &Path, d: &Decision) -> Got {
    notes(dir).into_iter().find(|n| n.answer == *d).map_or(Got::No, |n| n.got())
}

impl Note {
    fn got(&self) -> Got {
        match self {
            n if n.read == Some(true) || matches!(n.state, State::Read | State::Sent) => Got::Yes,
            n if n.copied || n.read.is_none() => Got::Perhaps,
            _ => Got::No,
        }
    }
}

/// The commit the pull request was at when the agent got this answer: see [`answer::Known::since`].
pub fn got_at(dir: &Path, d: &Decision) -> Option<String> {
    notes(dir).into_iter().find(|n| n.answer == *d).and_then(|n| n.at)
}

/// Keeps the commit the agent is getting this at. Only the first time counts, and not after it may have
/// had it by other means, such as a send that may have arrived: it could have pushed for it already.
fn first_got(n: &mut Note, at: Option<String>) {
    if n.got() == Got::No && !n.shown && !matches!(n.state, State::Sending | State::Unsure) {
        n.at = at;
    }
}

/// The commit the list has the pull request at. Nothing if it can't tell, and on somebody else's, where
/// the author got the request on GitHub.
pub fn commit(root: &Path, dir: &Path, d: &Decision) -> Option<String> {
    let of = about(dir, d)?;
    // If that one turns out to be another, its commit is none of this one, and says nothing.
    let maybe = github::unsure(root, &of.repo, of.owner.as_deref(), of.pr);
    let pull = maybe.or_else(|| github::known(root, &whole(root, &of)?, None, of.pr).ok().flatten())?;
    pull.mine.then_some(pull.head_sha)
}

pub fn has(dir: &Path, d: &Decision) -> bool {
    got(dir, d) == Got::Yes
}

/// A request that new commits didn't answer: see [`answer::owed`].
pub fn owed(dir: &Path, d: &Decision) -> bool {
    answer::owed(d, got(dir, d))
}

/// What came of telling this answer. Nothing if it was given before there was anyone to tell.
pub fn state(dir: &Path, d: &Decision) -> Option<State> {
    notes(dir).into_iter().find(|n| n.answer == *d).map(|n| n.state)
}

fn set(v: &mut [Note], d: &Decision, from: &State, to: State) -> bool {
    let n = v.iter_mut().find(|n| n.answer == *d && n.state == *from);
    n.map(|n| n.state = to).is_some()
}

/// The folders of each repository, by its name in lower case, as agents wrote it.
type Projects = BTreeMap<String, Vec<PathBuf>>;

/// The whole name of a repository, from where its checkout pushes to.
fn owned(repo: &str, at: &Path) -> Option<String> {
    let git = Command::new("git").arg("-C").arg(at).args(["remote", "get-url", "origin"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let url = String::from_utf8(git.stdout).ok().filter(|_| git.status.success())?;
    let url = url.trim().trim_end_matches('/');
    let mut parts = url.strip_suffix(".git").unwrap_or(url).rsplit(['/', ':']);
    let (name, owner) = (parts.next()?, parts.next().filter(|o| !o.is_empty())?);
    name.eq_ignore_ascii_case(repo).then(|| format!("{owner}/{name}"))
}

/// Remembers where a repository is on this machine: T3 Code lists threads by folder. `at` is where the
/// agent works, which is often a worktree that T3 Code doesn't know, so the main checkout goes first.
pub fn learn(root: &Path, repo: &str, at: &Path) -> io::Result<()> {
    let git = Command::new("git").arg("-C").arg(at).args(["worktree", "list", "--porcelain"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let main = git.ok().filter(|o| o.status.success()).and_then(|o| Some(PathBuf::from(String::from_utf8(o.stdout).ok()?.lines().next()?.strip_prefix("worktree ")?)));
    let whole = if repo.contains('/') { None } else { owned(repo, at) };
    let repo = whole.as_deref().unwrap_or(repo);
    let _lock = turn(root)?;
    let mut all: Projects = read(&root.join(PROJECTS)).unwrap_or_default();
    let was = all.entry(repo.to_lowercase()).or_default();
    let mut new: Vec<PathBuf> = main.into_iter().chain([at.to_owned()]).collect();
    new.extend(was.iter().cloned());
    let mut seen = Vec::new();
    new.retain(|p| p.is_absolute() && !seen.contains(p) && (seen.push(p.clone()), true).1);
    new.truncate(FOLDERS);
    if *was == new {
        return Ok(());
    }
    *was = new;
    keep(root, PROJECTS, &all)
}

/// Where `repo` may be. Agents may leave the owner out.
fn folders(root: &Path, repo: &str) -> Vec<PathBuf> {
    let all: Projects = read(&root.join(PROJECTS)).unwrap_or_default();
    let mut v = Vec::new();
    for (_, there) in all.iter().filter(|(name, _)| same_repo(name, repo)) {
        for p in there {
            if !v.contains(p) {
                v.push(p.clone());
            }
        }
    }
    v
}

/// Two names of a repository, either of which may lack its owner.
pub fn same_repo(a: &str, b: &str) -> bool {
    let short = |s: &str| s.rsplit('/').next().unwrap_or_default().to_lowercase();
    if a.contains('/') && b.contains('/') { a.eq_ignore_ascii_case(b) } else { short(a) == short(b) }
}

pub struct T3 {
    bin: PathBuf,
}

/// `TWOUP_T3` names the command to use, or turns this off with `off`.
pub fn find() -> Option<T3> {
    let home = env::home_dir();
    let places = ["/opt/homebrew/bin/t3", "/usr/local/bin/t3"].map(PathBuf::from);
    let places = home.iter().flat_map(|h| [h.join(".local/bin/t3"), h.join(".t3/bin/t3")]).chain(places);
    find_in(env::var_os("TWOUP_T3"), env::var_os("PATH"), places)
}

fn find_in(set: Option<OsString>, path: Option<OsString>, places: impl Iterator<Item = PathBuf>) -> Option<T3> {
    match set.filter(|v| !v.is_empty()) {
        Some(v) if v == "off" => None,
        Some(bin) => Some(T3 { bin: bin.into() }),
        // An app opened from a launcher often has a shorter PATH than a terminal.
        None => {
            let on_path: Vec<PathBuf> = path.iter().flat_map(env::split_paths).filter(|d| d.is_absolute()).map(|d| d.join("t3")).collect();
            on_path.into_iter().chain(places).find(|p| p.is_file()).map(|bin| T3 { bin })
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    thread_id: String,
    /// It asked something, and what it gets next is taken as the answer.
    #[serde(default)]
    waiting_for_input: bool,
    #[serde(default)]
    pull_requests: Vec<Link>,
}

#[derive(Deserialize)]
struct Link {
    /// `owner/name` in lower case. It stays the old one after a repository is renamed; `url` doesn't.
    repository: String,
    number: u32,
    #[serde(default)]
    url: String,
    #[serde(default)]
    source: String,
}

impl Link {
    /// The names it goes by.
    fn names(&self) -> impl Iterator<Item = String> {
        let path = self.url.split_once("://").and_then(|(_, r)| Some(r.split_once('/')?.1.split_once("/pull/")?.0.to_lowercase()));
        [self.repository.to_lowercase()].into_iter().chain(path)
    }
}

/// How running the command went.
enum Ran {
    Done(String),
    /// It ended by saying no, in these words.
    No(String),
    /// It didn't start.
    Never(String),
    /// It was stopped before it ended.
    Cut,
}

impl T3 {
    #[cfg(test)]
    pub fn at(bin: PathBuf) -> T3 {
        T3 { bin }
    }

    /// Runs it without a shell. What the person wrote goes in through a pipe, where other programs
    /// can't read it.
    fn run(&self, args: &[&str], input: Option<&str>) -> Ran {
        let child = Command::new(&self.bin)
            .args(args)
            // It says who is asking, and that is not the agent Twoup may have been opened by.
            .env_remove("T3CODE_THREAD_ID")
            .env("NO_COLOR", "1")
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => return Ran::Never(format!("t3 did not start: {e}")),
        };
        let start = Instant::now();
        // Read while it runs: a long list fills the pipe and it would wait forever.
        let drain = |from: Option<Box<dyn Read + Send>>| {
            let (tell, said) = channel();
            thread::spawn(move || {
                let mut v = Vec::new();
                from.map(|mut f| f.read_to_end(&mut v));
                let _ = tell.send(String::from_utf8_lossy(&v).into_owned());
            });
            said
        };
        let out = drain(child.stdout.take().map(|o| Box::new(o) as _));
        let err = drain(child.stderr.take().map(|o| Box::new(o) as _));
        if let (Some(mut to), Some(input)) = (child.stdin.take(), input) {
            let input = input.to_owned();
            thread::spawn(move || to.write_all(input.as_bytes()));
        }
        let ended = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() < LIMIT => thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ran::Cut;
                }
            }
        };
        // Something it left running may keep the pipes open.
        let said = |from: Receiver<String>| from.recv_timeout(LIMIT).unwrap_or_default();
        match ended.code() {
            Some(0) => Ran::Done(said(out)),
            Some(_) => {
                let err = said(err);
                let line = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no reason given");
                Ran::No(line.chars().take(160).collect())
            }
            None => Ran::Cut,
        }
    }

    /// The only thread that made this pull request, or why there isn't one to tell.
    fn maker(&self, repo: &str, pr: u32, folders: &[PathBuf]) -> Result<String, String> {
        if folders.is_empty() {
            return Err("Twoup doesn't know where this project is yet. It learns it when an agent there runs twoup add".into());
        }
        let (mut made, mut repos, mut heard, mut why) = (Vec::<String>::new(), Vec::<String>::new(), false, String::new());
        let mut asking = false;
        for dir in folders {
            let Some(dir) = dir.to_str() else { continue };
            let said = match self.run(&["thread", "list", &format!("--project={dir}"), "--json"], None) {
                Ran::Done(said) => said,
                Ran::No(no) if no.starts_with("No T3 Code project") => continue,
                Ran::No(no) | Ran::Never(no) => {
                    why = no;
                    continue;
                }
                Ran::Cut => {
                    why = "T3 Code gave no answer".into();
                    continue;
                }
            };
            let Ok(all) = serde_json::from_str::<Vec<Thread>>(&said) else {
                why = "Twoup could not read the threads of T3 Code".into();
                continue;
            };
            heard = true;
            for t in all {
                for l in t.pull_requests.iter().filter(|l| l.source == "created" && l.number == pr) {
                    let names: Vec<String> = l.names().collect();
                    if !names.iter().any(|n| same_repo(n, repo)) {
                        continue;
                    }
                    if !made.contains(&t.thread_id) {
                        made.push(t.thread_id.clone());
                        asking = t.waiting_for_input;
                    }
                    // The one in the address is the name it has now.
                    let name = names.last().cloned().unwrap_or_default();
                    if !repos.contains(&name) {
                        repos.push(name);
                    }
                }
            }
        }
        // One that could not be read may have another thread that made it.
        if !why.is_empty() {
            return Err(why);
        }
        match made.as_slice() {
            [_] if repos.len() == 1 && asking => Err("its thread in T3 Code asked you something else, and would take this as the answer. Answer it there, and ask it to read this one with twoup reply".into()),
            [one] if repos.len() == 1 && !one.starts_with('-') => Ok(one.clone()),
            [_, _, ..] | [_] => Err("more than one thread in T3 Code may have made it".into()),
            [] if heard => Err("no thread in T3 Code made it".into()),
            [] => Err("T3 Code doesn't have this project".into()),
        }
    }
}

/// What the agent reads: what the person wrote, and which pull request it is about.
fn message(repo: &str, pr: u32, add: &str, d: &Decision) -> String {
    let asked: Vec<String> = d.requests.iter().map(|r| format!("- {}", r.replace('\n', "\n  "))).collect();
    let seen = match (&d.head, d.revision) {
        (Some(h), 0) => format!("commit {}", h.chars().take(10).collect::<String>()),
        (Some(h), r) => format!("commit {}, revision {r} of its evidence", h.chars().take(10).collect::<String>()),
        (None, r) => format!("revision {r} of its evidence"),
    };
    format!(
        "Changes requested in Twoup on {repo}#{pr}, the pull request you made. The person reviewed {seen}, and asks for:\n\n{}\n\n\
         Make these changes, push them, and send a new revision with twoup add --repo {add} --pr {pr} (twoup guide says how). \
         This is the answer twoup reply gives: if you have already read it there and made the changes, don't make them again.",
        asked.join("\n")
    )
}

/// A pull request, as `twoup reply` names it.
struct About {
    repo: String,
    /// See [`github::Pull::named`].
    owner: Option<String>,
    pr: u32,
}

/// Which pull request a folder of the inbox is about.
fn about(dir: &Path, d: &Decision) -> Option<About> {
    // An answer about another repository may be next to a story: see `inbox::folder`.
    let of = |s: &Story| d.repo.as_ref().is_none_or(|r| same_repo(r, &s.repo));
    if let Some(s) = read::<Story>(&dir.join("story.json")).filter(of) {
        return Some(About { repo: s.repo, owner: s.owner, pr: s.pr });
    }
    Some(About { repo: d.repo.clone()?, owner: None, pr: dir.file_name()?.to_str()?.rsplit_once('-')?.1.parse().ok()? })
}

/// The name with its owner of a repository an agent left it out of, if only one can be meant.
fn whole(root: &Path, About { repo, owner, pr }: &About) -> Option<String> {
    if repo.contains('/') {
        return Some(repo.clone());
    }
    let listed = github::numbered(root, *pr).into_iter();
    let names: Vec<String> = match owner {
        Some(o) => {
            let about: Vec<_> = listed.filter(|p| p.named(repo, Some(o), *pr)).map(|p| p.repo).collect();
            // It was sent from there, so a project here that is only called the same isn't it.
            if about.is_empty() { vec![o.clone()] } else { about }
        }
        None => {
            // Only a project here says whose it may be, unless the list has another one called the same.
            let all: Projects = read(&root.join(PROJECTS)).unwrap_or_default();
            let mut names: Vec<_> = all.into_keys().filter(|name| name.contains('/') && same_repo(name, repo)).collect();
            if !names.is_empty() {
                names.extend(listed.filter(|p| p.called(repo)).map(|p| p.repo));
            }
            names
        }
    };
    let one = names.first()?.clone();
    names.iter().all(|n| n.eq_ignore_ascii_case(&one)).then_some(one)
}

/// The thread to tell and the repository with its owner, or what came of looking for it.
fn reach(t3: &T3, root: &Path, of: &About) -> Result<(String, String), State> {
    // Another repository may be called the same, and this would go to whoever works there.
    let About { repo, pr, .. } = of;
    let whole = whole(root, of).ok_or_else(|| State::Failed(format!("Twoup can't tell whose repository {repo} is. The agent can send it as owner/{repo}")))?;
    let to = t3.maker(&whole, *pr, &folders(root, &whole)).map_err(State::Failed)?;
    Ok((to, whole))
}

/// Tells the agent. The answer is about `repo` as the agent wrote it, and `whole` with its owner.
fn tell(t3: &T3, (to, whole): &(String, String), About { repo, pr, .. }: &About, d: &Decision) -> State {
    match t3.run(&["thread", "send", to, "-"], Some(&message(whole, *pr, repo, d))) {
        Ran::Done(_) => State::Sent,
        Ran::Never(why) => State::Failed(why),
        Ran::No(why) if refused(&why) => State::Failed(why),
        // Such as a connection lost after T3 Code took it.
        Ran::No(_) | Ran::Cut => State::Unsure,
    }
}

/// The words of T3 Code when it did not even start to send.
fn refused(why: &str) -> bool {
    ["No running T3 Code", "The thread was not found", "This T3 Code server has no", "T3 Code has moved"].iter().any(|w| why.starts_with(w))
}

/// Whether GitHub was read recently enough for an answer about a commit, or why it can't be known.
/// `began` is when this Twoup started sending.
fn fresh(root: &Path, n: &Note, began: u64) -> Result<bool, String> {
    let late = now() > n.due + STALE;
    let from = if late { n.since.max(n.due) } else { n.since };
    if n.answer.head.is_none() || from == 0 || read::<github::Inbox>(&root.join("github/inbox.json")).is_some_and(|i| i.read >= from) {
        return Ok(true);
    }
    if now() > began.max(n.due) + PATIENCE { Err("Twoup could not read GitHub to see if it is still open".into()) } else { Ok(false) }
}

/// Whether GitHub said that the pull request of evidence sent from a known repository is open, when only
/// one that is called the same is in the list.
fn found_open(dir: &Path, of: &About) -> bool {
    of.owner.is_some() && inbox::there(dir).is_some_and(|t| t.state == github::State::Open)
}

/// Goes through every pull request once. Only who has the lock of [`watch`] may do this.
fn round(root: &Path, find: &impl Fn() -> Option<T3>, began: u64) {
    for dir in folders_in(root) {
        for n in notes(&dir) {
            if n.state == State::Sending {
                // Whoever was sending it is gone, and may have been in time.
                let _ = edit(&dir, |v| set(v, &n.answer, &State::Sending, State::Unsure));
            }
            if n.state != State::Waiting || n.due > now() {
                continue;
            }
            let about = about(&dir, &n.answer);
            // The next list says whose thread this is for. Without GitHub there won't be one. Until then
            // there is nothing to give up on: without network it may take hours.
            if !github::off() && about.as_ref().is_some_and(|of| github::unsure(root, &of.repo, of.owner.as_deref(), of.pr).is_some()) {
                continue;
            }
            match fresh(root, &n, began) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(why) => {
                    let _ = edit(&dir, |v| set(v, &n.answer, &State::Waiting, State::Failed(why)));
                    continue;
                }
            }
            // The list may be incomplete, and it could have been merged since.
            if (n.since > 0 || now() > n.due + STALE) && n.answer.head.is_some() && about.as_ref().is_some_and(|of| github::head(root, &of.repo, of.owner.as_deref(), of.pr).is_err() && !found_open(&dir, of)) {
                let _ = edit(&dir, |v| set(v, &n.answer, &State::Waiting, State::Failed("Twoup could not find it on GitHub to see if it is still open".into())));
                continue;
            }
            let Some(pr) = about.filter(|of| counts(root, of, &n.answer)) else {
                drop_stale(root, &dir, &n.answer);
                continue;
            };
            // It takes a while, so it still waits: until it is sent it can be read or taken back.
            let t3 = find();
            let to = match t3.as_ref().ok_or(State::Nowhere).and_then(|t3| Ok((t3, reach(t3, root, &pr)?))) {
                Ok(to) => to,
                Err(end) => {
                    let _ = edit(&dir, |v| set(v, &n.answer, &State::Waiting, end));
                    continue;
                }
            };
            // Seen before it goes: what the agent pushes once it has it comes after. It is kept from the
            // start, since the agent may read it before T3 Code answers.
            let at = commit(root, &dir, &n.answer);
            // Taken back, held, read, replaced or done since it was looked at.
            let mine = edit(&dir, |v| {
                let go = v.iter().any(|o| o.answer == n.answer && o.due <= now()) && counts(root, &pr, &n.answer);
                if go {
                    v.iter_mut().filter(|o| o.answer == n.answer && o.state == State::Waiting).for_each(|o| first_got(o, at.clone()));
                }
                go && set(v, &n.answer, &State::Waiting, State::Sending)
            });
            // Without having written it down it could go out again.
            let Ok(true) = mine else { continue };
            let end = tell(to.0, &to.1, &pr, &n.answer);
            let _ = edit(&dir, |v| {
                // It surely didn't arrive, so the commit it was at then says nothing, unless the agent
                // got it some other way meanwhile.
                if matches!(end, State::Failed(_)) {
                    v.iter_mut().filter(|o| o.answer == n.answer && o.read != Some(true) && !o.shown).for_each(|o| o.at = None);
                }
                set(v, &n.answer, &State::Sending, end)
            });
        }
    }
}

/// Drops a waiting note that no longer counts, checking again under the lock in case its answer just landed.
fn drop_stale(root: &Path, dir: &Path, d: &Decision) {
    let _ = edit(dir, |v| {
        if !about(dir, d).is_some_and(|of| counts(root, &of, d)) {
            // Without its note, one that was given by hand would look like nobody had it.
            v.retain(|o| o.answer != *d || o.state != State::Waiting || o.copied);
            set(v, d, &State::Waiting, State::Nowhere);
        }
    });
}

/// It still is the answer `reply` gives, and the person still waits for the agent.
fn counts(root: &Path, of: &About, d: &Decision) -> bool {
    cli::look(root, &of.repo, of.pr, None).is_ok_and(|now| now.is_some_and(|(is, known)| is == *d && known.gives(d) && known.counts(d)))
}

/// What came of an answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Came {
    pub state: State,
    /// When it was due.
    pub due: u64,
    /// New commits don't answer it: see [`owed`].
    pub owed: bool,
    /// The commit it was about.
    pub head: Option<String>,
}

/// The same for each answer that still is in its folder, by the folder.
pub type Told = HashMap<PathBuf, Came>;

pub fn told(root: &Path) -> Told {
    folders_in(root).filter_map(|dir| {
        let all = notes(&dir);
        let d: Decision = read(&dir.join("decision.json")).filter(|_| !all.is_empty())?;
        let n = all.into_iter().find(|n| n.answer == d)?;
        let owed = owed(&dir, &d);
        Some((dir, Came { state: n.state, due: n.due, owed, head: d.head }))
    })
    .collect()
}

/// Tells agents, and gives what came of it whenever that changes. Any number of windows can do this at
/// the same time: only one of them sends, and another one goes on when it closes.
pub fn watch(root: &Path, find: impl Fn() -> Option<T3> + Send + 'static, wake: Waker) -> Receiver<Told> {
    let (tell, out) = channel();
    let root = root.to_owned();
    let send = {
        let root = root.clone();
        move || {
            let lock = loop {
                match alone(&root) {
                    Ok(Some(f)) => break f,
                    Ok(None) | Err(_) => thread::sleep(LOOK),
                }
            };
            let began = now();
            let (mut clock, mut awake) = (began, Instant::now());
            loop {
                // This clock stops while the computer sleeps, and the other one doesn't.
                if now() > clock + awake.elapsed().as_secs() + 3 {
                    slept(&root);
                }
                (clock, awake) = (now(), Instant::now());
                round(&root, &find, began);
                thread::sleep(LOOK);
                // Kept for as long as this goes on.
                let _ = &lock;
            }
        }
    };
    // On its own: T3 Code may take a while, and what others did has to show meanwhile.
    thread::spawn(send);
    thread::spawn(move || {
        let mut last = None;
        loop {
            // Also when there is nothing, so the window can tell what is new from what was there.
            let now = told(&root);
            if last.as_ref() != Some(&now) {
                last = Some(now.clone());
                if tell.send(now).is_err() {
                    return;
                }
                wake();
            }
            thread::sleep(LOOK);
        }
    });
    out
}

/// The system lets go of it when Twoup ends, however that is.
fn alone(root: &Path) -> io::Result<Option<File>> {
    let f = match File::options().create(true).truncate(false).write(true).open(root.join("wake.lock")) {
        // Nobody has sent anything yet, so there is nothing to tell either.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        f => f?,
    };
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(test)]
#[path = "wake_tests.rs"]
mod tests;
