//! Telling the agent, against a stand-in for `t3`. Nothing here can reach a real thread.

use super::*;
use crate::github::tests::{Fake, press, settled, window, words};
use crate::inbox::{self, LATER};
use rune::{Key, KeyEvent};
use std::sync::Arc;

const MADE: &str = r#"[
  {"threadId":"looks","pullRequests":[{"repository":"ana/shop","number":5,"url":"https://github.com/Ana/shop/pull/5","source":"agent"}]},
  {"threadId":"made","pullRequests":[{"repository":"ana/shop","number":5,"url":"https://github.com/Ana/shop/pull/5","source":"created"},
                                     {"repository":"ana/shop","number":6,"url":"https://github.com/Ana/shop/pull/6","source":"created"}]},
  {"threadId":"idle"}
]"#;

struct Box5(Fake);

impl Box5 {
    /// A folder with a `t3`, and the evidence of Ana/shop #5.
    fn new(name: &str) -> Box5 {
        let f = Fake::new(&format!("wake-{name}"));
        std::os::unix::fs::symlink(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/fixtures/t3/t3"), f.0.join("t3")).unwrap();
        f.set("threads.json", MADE);
        let b = Box5(f);
        b.add();
        learn(b.root(), "Ana/shop", b.root()).unwrap();
        b
    }

    fn add(&self) {
        let args = ["--repo", "Ana/shop", "--pr", "5", "--title", "Pay button", "--agent", "An agent", "--metric", "Load,8,3,ms"];
        cli::add(&args.map(String::from), self.root()).unwrap();
    }

    /// A new revision that got there without the request being read, as when both happen at once.
    fn revise(&self) {
        let mut s = Story::load(self.root(), "Ana/shop", 5).unwrap();
        s.revision += 1;
        s.save(self.root()).unwrap();
    }

    fn root(&self) -> &Path {
        &self.0.0
    }

    fn dir(&self) -> PathBuf {
        inbox::folder(self.root(), "Ana/shop", 5)
    }

    fn t3(&self) -> Option<T3> {
        Some(T3::at(self.root().join("t3")))
    }

    fn ask(&self, words: &str) -> Decision {
        let revision = Story::load(self.root(), "Ana/shop", 5).unwrap().revision;
        let d = Decision { revision, verdict: Verdict::Changes, requests: vec![words.into()], head: None, repo: None, merged: false, only: Vec::new() };
        inbox::answer(&self.dir(), Some(&d)).unwrap();
        d
    }

    fn round(&self) {
        round(self.root(), &|| self.t3(), now());
    }

    fn sent(&self) -> String {
        fs::read_to_string(self.root().join("sent")).unwrap_or_default()
    }

    fn times(&self) -> usize {
        self.sent().lines().filter(|l| l.starts_with("to ")).count()
    }

    fn state(&self, d: &Decision) -> Option<State> {
        state(&self.dir(), d)
    }

    fn reply(&self) -> String {
        let mut out = Vec::new();
        cli::hand_over(&["--repo", "Ana/shop", "--pr", "5"].map(String::from), self.root(), &mut out).unwrap();
        String::from_utf8(out).unwrap().trim_end().to_owned()
    }
}

fn later(secs: u64) {
    LATER.set(LATER.get() + secs);
}

#[test]
fn a_request_reaches_the_thread_that_made_it_once_and_after_the_undo() {
    let b = Box5::new("once");
    let odd = "Say \"Pay $(whoami)\"; `rm -rf ~`\nand 'keep' it --json";
    let d = b.ask(odd);
    b.round();
    assert_eq!((b.times(), b.state(&d)), (0, Some(State::Waiting)));
    later(WAIT);
    b.round();
    let sent = b.sent();
    assert!(sent.starts_with("to made\nChanges requested in Twoup on Ana/shop#5"), "{sent}");
    assert!(sent.contains(&format!("- {}\n", odd.replace('\n', "\n  "))), "{sent}");
    assert_eq!(b.state(&d), Some(State::Sent));
    // Nothing the person wrote is where other programs can read it.
    let calls = fs::read_to_string(b.root().join("calls")).unwrap();
    assert!(calls.contains("thread send made -") && !calls.contains("whoami"), "{calls}");
    // Not again: later, nor after starting again, nor when the same answer is written once more.
    later(3600);
    inbox::answer(&b.dir(), Some(&d)).unwrap();
    for _ in 0..3 {
        b.round();
    }
    assert_eq!(b.times(), 1);
    assert!(b.reply().starts_with("changes\nSay"));
    // A new revision, and a new request about it.
    b.add();
    let d = b.ask("Smaller");
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&d)), (2, Some(State::Sent)));
}

#[test]
fn what_is_undone_approved_or_already_done_wakes_nobody() {
    let b = Box5::new("undone");
    let d = b.ask("Bigger");
    inbox::answer(&b.dir(), None).unwrap();
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&d)), (0, None));
    let yes = Decision { verdict: Verdict::Approved, requests: Vec::new(), ..d };
    inbox::answer(&b.dir(), Some(&yes)).unwrap();
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&yes)), (0, None));
    // A new revision came before it was sent.
    let d = b.ask("Bigger");
    b.revise();
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&d)), (0, None));
    // Another answer took its place.
    let first = b.ask("Bigger");
    let second = b.ask("Smaller");
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&first), b.state(&second)), (1, None, Some(State::Sent)));
}

#[test]
fn an_agent_that_is_already_waiting_is_not_told_twice() {
    let b = Box5::new("read");
    let d = b.ask("Bigger");
    assert_eq!(b.reply(), "changes\nBigger");
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&d)), (0, Some(State::Read)));
}

#[test]
fn holding_the_undo_holds_the_request() {
    let b = Box5::new("held");
    b.ask("Bigger");
    later(WAIT - 2);
    hold(&b.dir());
    later(3);
    b.round();
    assert_eq!(b.times(), 0);
    later(HELD);
    b.round();
    assert_eq!(b.times(), 1);
}

#[test]
fn without_one_thread_to_tell_the_answer_stays_and_it_says_why() {
    let failed = |name: &str, change: &dyn Fn(&Box5)| {
        let b = Box5::new(name);
        change(&b);
        let d = b.ask("Bigger");
        later(WAIT);
        b.round();
        b.round();
        assert_eq!((b.times(), b.reply().as_str()), (0, "changes\nBigger"), "{name}");
        // Read, so the next revision can go, and the person still sees that telling it failed.
        assert!(has(&b.dir(), &d), "{name}");
        match b.state(&d) {
            Some(State::Failed(why)) => why,
            s => panic!("{name}: {s:?}"),
        }
    };
    let two = MADE.replace(r#""source":"agent""#, r#""source":"created""#);
    assert!(failed("two", &|b| b.0.set("threads.json", &two)).contains("more than one thread"));
    assert!(failed("no-maker", &|b| b.0.set("threads.json", "[]")).contains("no thread in T3 Code made it"));
    assert!(failed("odd", &|b| b.0.set("threads.json", "hello")).contains("could not read"));
    assert!(failed("down", &|b| b.0.set("mode", "down")).contains("No running T3 Code"));
    assert!(failed("refuse", &|b| b.0.set("mode", "refuse")).contains("not found"));
    let asking = MADE.replace(r#""threadId":"made","#, r#""threadId":"made","waitingForInput":true,"#);
    assert!(failed("asking", &|b| b.0.set("threads.json", &asking)).contains("asked you something else"));
    assert!(failed("no-folder", &|b| fs::remove_file(b.root().join(PROJECTS)).unwrap()).contains("where this project is"));
    assert!(failed("no-command", &|b| fs::remove_file(b.root().join("t3")).unwrap()).contains("did not start"));

    let b = Box5::new("none");
    let d = b.ask("Bigger");
    later(WAIT);
    round(b.root(), &|| None, now());
    assert_eq!((b.state(&d), b.reply().as_str()), (Some(State::Nowhere), "changes\nBigger"));
}

#[test]
fn one_that_may_have_arrived_is_never_sent_again() {
    // T3 Code took it and never answered.
    let b = Box5::new("hang");
    b.0.set("mode", "hang");
    let d = b.ask("Bigger");
    later(WAIT);
    b.round();
    b.round();
    assert_eq!((b.times(), b.state(&d)), (1, Some(State::Unsure)));
    // Or it took it, and the connection dropped before it said so.
    let b = Box5::new("lost");
    b.0.set("mode", "lost");
    let d = b.ask("Bigger");
    later(WAIT);
    b.round();
    b.round();
    assert_eq!((b.times(), b.state(&d)), (1, Some(State::Unsure)));
    // Twoup ended while it was sending.
    let b = Box5::new("cut");
    let d = b.ask("Bigger");
    assert!(edit(&b.dir(), |v| set(v, &d, &State::Waiting, State::Sending)).unwrap());
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&d)), (0, Some(State::Unsure)));
    // The person looked, and asks again.
    inbox::answer(&b.dir(), None).unwrap();
    b.ask("Bigger");
    later(WAIT);
    b.round();
    assert_eq!(b.times(), 1);
}

#[test]
fn only_one_window_sends_and_another_goes_on_when_it_closes() {
    let b = Box5::new("windows");
    let d = b.ask("Bigger");
    edit(&b.dir(), |v| v[0].due = 0).unwrap();
    let first = alone(b.root()).unwrap().unwrap();
    let bin = b.root().join("t3");
    let told = watch(b.root(), move || Some(T3::at(bin.clone())), Arc::new(|| {}));
    assert_eq!(told.recv_timeout(LIMIT).unwrap()[&b.dir()].state, State::Waiting);
    thread::sleep(LOOK * 10);
    assert_eq!(b.times(), 0);
    drop(first);
    let end = Instant::now() + LIMIT * 3;
    while b.state(&d) != Some(State::Sent) {
        assert!(Instant::now() < end, "it never arrived");
        thread::sleep(LOOK);
    }
    assert_eq!(b.times(), 1);
}

#[test]
fn a_repository_goes_by_its_name_with_or_without_the_owner_and_by_the_new_one() {
    let b = Box5::new("names");
    let there = [b.root().to_owned()];
    let t3 = b.t3().unwrap();
    assert_eq!(t3.maker("shop", 5, &there), Ok("made".into()));
    assert_eq!(t3.maker("ANA/Shop", 5, &there), Ok("made".into()));
    assert!(t3.maker("bob/shop", 5, &there).is_err() && t3.maker("Ana/shop", 7, &there).is_err());
    // T3 Code keeps the old name of a repository that was renamed.
    b.0.set("threads.json", &MADE.replace(r#""repository":"ana/shop""#, r#""repository":"ana/old""#));
    assert_eq!(t3.maker("Ana/shop", 5, &there), Ok("made".into()));
    // Two repositories called the same, when the agent left the owner out.
    b.0.set("threads.json", &MADE.replace("https://github.com/Ana/shop/pull/6", "https://github.com/bob/shop/pull/5").replace(r#""ana/shop","number":6"#, r#""bob/shop","number":5"#));
    assert!(t3.maker("shop", 5, &there).is_err());
}

#[test]
fn a_worktree_is_known_by_its_main_checkout() {
    let f = Fake::new("wake-tree");
    let (main, tree) = (f.0.join("main"), f.0.join("tree"));
    let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=a", "-c", "user.email=a@b", "-c", "commit.gpgsign=false"]).args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success());
    git(&["init", main.to_str().unwrap()]);
    git(&["-C", main.to_str().unwrap(), "commit", "--allow-empty", "-m", "x"]);
    git(&["-C", main.to_str().unwrap(), "worktree", "add", tree.to_str().unwrap()]);
    learn(&f.0, "Ana/Shop", &tree).unwrap();
    let main = main.canonicalize().unwrap();
    assert_eq!(folders(&f.0, "shop"), [main.clone(), tree.clone()]);
    for i in 0..9 {
        let deep = tree.join(i.to_string());
        fs::create_dir(&deep).unwrap();
        learn(&f.0, "Ana/Shop", &deep).unwrap();
    }
    assert_eq!((folders(&f.0, "ana/shop").len(), &folders(&f.0, "ana/shop")[0]), (FOLDERS, &main));
    assert!(folders(&f.0, "bob/shop").is_empty());
}

#[test]
fn the_command_is_found_like_any_other_and_can_be_turned_off() {
    let b = Box5::new("find");
    let here = || [b.root().join("t3")].into_iter();
    assert!(find_in(None, None, here()).is_some());
    assert!(find_in(Some("off".into()), Some(b.root().into()), here()).is_none());
    assert!(find_in(None, Some("relative".into()), std::iter::empty()).is_none());
    assert_eq!(find_in(Some("/x/t3".into()), None, here()).unwrap().bin, Path::new("/x/t3"));
}

#[test]
fn the_window_says_what_came_of_it() {
    let b = Box5::new("window");
    let mut s = b.0.app();
    s.receive(inbox::load_all(b.root()));
    let at = s.prs.len() - 1;
    s.open(at);
    let mut rt = window(s, (1440.0, 900.0));
    press(&mut rt, "r");
    rt.update(|s, _| s.note = rune::TextEdit::new("Bigger"));
    let mut send = KeyEvent::from(Key::Enter);
    (send.mods.cmd, send.mods.ctrl) = (true, true);
    rt.key(send);
    settled(&mut rt);
    let d: Decision = read(&b.dir().join("decision.json")).unwrap();
    assert_eq!(b.state(&d), Some(State::Waiting));
    rt.update(move |s, _| {
        s.waiting_open = true;
        s.open(at);
    });
    let cases = [
        (State::Sent, "sent to its thread in T3 Code"),
        (State::Read, "read with twoup reply"),
        (State::Nowhere, "when it runs twoup reply"),
        (State::Failed("no thread in T3 Code made it".into()), "The agent was not told: no thread in T3 Code made it."),
        (State::Unsure, "may not have it"),
    ];
    for (state, said) in cases {
        for next in [&State::Sending, &state] {
            edit(&b.dir(), |v| v[0].state = next.clone()).unwrap();
            let now = told(b.root());
            rt.update(move |s, _| {
                s.news = None;
                s.hear_told(now.clone());
            });
        }
        settled(&mut rt);
        // Only what went wrong is said over whatever is on screen, and not again for an old one.
        let went_wrong = matches!(state, State::Failed(_) | State::Unsure);
        assert_eq!(rt.state.news.is_some(), went_wrong, "{state:?}: {:?}", rt.state.news);
        let same = told(b.root());
        rt.update(move |s, _| {
            s.news = None;
            s.hear_told(same.clone());
        });
        assert_eq!(rt.state.news, None);
        let all = words(&mut rt);
        assert!(all.contains(said), "{said}: {all}");
        let short = state.short("an agent");
        assert!(short.is_none_or(|w| all.contains(&w)), "{all}");
    }
    // One that goes wrong before the window saw it wait is said too, once.
    for (due, says) in [(1, true), (1, false), (2, true)] {
        edit(&b.dir(), |v| (v[0].state, v[0].due) = (State::Failed("no".into()), due)).unwrap();
        let now = told(b.root());
        rt.update(move |s, _| {
            s.news = None;
            s.hear_told(now.clone());
        });
        assert_eq!(rt.state.news.is_some(), says, "{due}");
    }
    // Several at once are said together, and a row that isn't open changes too.
    let other = inbox::folder(b.root(), "Ana/shop", 9);
    cli::add(&["--repo", "Ana/shop", "--pr", "9", "--title", "Other", "--agent", "An agent", "--metric", "Load,8,3,ms"].map(String::from), b.root()).unwrap();
    inbox::answer(&other, Some(&Decision { revision: 1, ..d.clone() })).unwrap();
    for (dir, due) in [(b.dir(), 3), (other, 4)] {
        edit(&dir, |v| (v[0].state, v[0].due) = (State::Failed("no".into()), due)).unwrap();
    }
    let (now, all) = (told(b.root()), inbox::load_all(b.root()));
    rt.update(move |s, _| {
        s.receive(all.clone());
        s.open(0);
        s.waiting_open = true;
        s.hear_told(now.clone());
    });
    assert!(rt.state.news.as_ref().is_some_and(|n| n.starts_with("2 requests")), "{:?}", rt.state.news);
    assert!(words(&mut rt).contains("Not sent to"));
    for next in [State::Sent, State::Read] {
        edit(&b.dir(), |v| v[0].state = next.clone()).unwrap();
        let now = told(b.root());
        rt.update(move |s, _| s.hear_told(now.clone()));
        settled(&mut rt);
        assert!(words(&mut rt).contains(&next.short("an agent").unwrap()), "{next:?}");
    }
    // Taking it back says that the agent may be at it already.
    edit(&b.dir(), |v| v[0].state = State::Sent).unwrap();
    press(&mut rt, "z");
    assert!(words(&mut rt).contains("may already have the request"));
    assert_eq!((b.reply().as_str(), notes(&b.dir()).len()), ("waiting", 0));
}

#[test]
fn an_answer_that_is_no_longer_fresh_waits_until_github_is_read() {
    let b = Box5::new("stale");
    let github = b.root().join("github");
    fs::create_dir_all(&github).unwrap();
    let pull = github::Pull { repo: "Ana/shop".into(), number: 5, head_sha: "abc".into(), ..b.0.inbox().pulls[0].clone() };
    let list = |read| keep(&github, "inbox.json", &github::Inbox { read, more: 1, pulls: vec![pull.clone()], ..Default::default() }).unwrap();
    let ask = |words: &str| {
        let d = Decision { head: Some("abc".into()), ..b.ask(words) };
        inbox::answer(&b.dir(), None).unwrap();
        inbox::answer(&b.dir(), Some(&d)).unwrap();
        d
    };
    // On time it goes with the list there is.
    list(now());
    ask("Bigger");
    later(WAIT);
    b.round();
    assert_eq!(b.times(), 1);
    // Twoup was closed for a day.
    let d = ask("Smaller");
    later(86_400);
    b.round();
    assert_eq!((b.times(), b.state(&d)), (1, Some(State::Waiting)));
    list(now());
    b.round();
    assert_eq!((b.times(), b.state(&d)), (2, Some(State::Sent)));
    // GitHub can't be read: it says so in the end.
    let d = ask("Rounder");
    later(86_400);
    let began = now();
    round(b.root(), &|| b.t3(), began);
    assert_eq!(b.state(&d), Some(State::Waiting));
    later(PATIENCE + 1);
    round(b.root(), &|| b.t3(), began);
    assert!(matches!(b.state(&d), Some(State::Failed(why)) if why.contains("could not read GitHub")));
    // The computer slept while it could still be undone: that time doesn't count, and the list is old.
    let d = ask("Flatter");
    later(3600);
    slept(b.root());
    b.round();
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&d)), (2, Some(State::Waiting)));
    list(now());
    b.round();
    assert_eq!((b.times(), b.state(&d)), (3, Some(State::Sent)));
    // The list isn't whole and it is not in it: it could have been merged.
    let d = ask("Lighter");
    later(86_400);
    keep(&github, "inbox.json", &github::Inbox { read: now(), more: 1, ..Default::default() }).unwrap();
    b.round();
    assert!(matches!(b.state(&d), Some(State::Failed(why)) if why.contains("could not find it on GitHub")));
    assert_eq!(b.times(), 3);
}

#[test]
fn a_name_without_its_owner_reaches_nobody_elses_thread() {
    let b = Box5::new("owner");
    let git = |at: &Path, args: &[&str]| assert!(Command::new("git").arg("-C").arg(at).args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success());
    let ask = || {
        cli::add(&["--repo", "shop", "--pr", "5", "--title", "Pay", "--metric", "Load,8,3,ms"].map(String::from), b.root()).unwrap();
        let revision = Story::load(b.root(), "shop", 5).unwrap().revision;
        let d = Decision { revision, verdict: Verdict::Changes, requests: vec!["Bigger".into()], head: None, repo: None, merged: false, only: Vec::new() };
        let dir = inbox::folder(b.root(), "shop", 5);
        inbox::answer(&dir, Some(&d)).unwrap();
        later(WAIT);
        b.round();
        state(&dir, &d)
    };
    // `add` learns from where it runs, which is the checkout of these tests.
    fs::remove_file(b.root().join(PROJECTS)).unwrap();
    assert!(matches!(ask(), Some(State::Failed(why)) if why.contains("whose repository shop is")));
    assert_eq!(b.times(), 0);
    // The checkout says whose it is.
    fs::remove_file(b.root().join(PROJECTS)).unwrap();
    let there = b.root().join("there");
    fs::create_dir(&there).unwrap();
    git(&there, &["init"]);
    git(&there, &["remote", "add", "origin", "git@github.com:Ana/shop.git"]);
    learn(b.root(), "shop", &there).unwrap();
    let shop = About { repo: "shop".into(), owner: None, pr: 5 };
    let known = || whole(b.root(), &shop);
    assert_eq!(known().as_deref(), Some("ana/shop"));
    // The list of GitHub has someone else's of the same name and number, so it could be either.
    let pull = github::Pull { repo: "Bob/shop".into(), number: 5, head_sha: "abc".into(), ..b.0.inbox().pulls[0].clone() };
    fs::create_dir_all(b.root().join("github")).unwrap();
    keep(&b.root().join("github"), "inbox.json", &github::Inbox { read: now(), pulls: vec![pull], ..Default::default() }).unwrap();
    assert_eq!(known(), None);
    // Being the only one listed doesn't make it the one.
    let projects = fs::read(b.root().join(PROJECTS)).unwrap();
    fs::remove_file(b.root().join(PROJECTS)).unwrap();
    assert_eq!(known(), None);
    fs::write(b.root().join(PROJECTS), projects).unwrap();
    fs::remove_dir_all(b.root().join("github")).unwrap();
    for (url, name) in [("https://github.com/Bob/shop", Some("Bob/shop")), ("ssh://git@github.com/Bob/shop.git/", Some("Bob/shop")), ("https://github.com/Bob/other", None)] {
        git(&there, &["remote", "set-url", "origin", url]);
        assert_eq!(owned("shop", &there).as_deref(), name, "{url}");
    }
    learn(b.root(), "bob/shop", &there).unwrap();
    assert_eq!(known(), None);
}

/// The evidence of a `shop` #5 sent from a checkout of `owner`, and the list with only `listed` #5, whose
/// commits are in `from`.
fn sent_from(name: &str, owner: &str, listed: &str, from: &str) -> (Box5, PathBuf) {
    let b = Box5::new(name);
    fs::remove_dir_all(b.dir()).unwrap();
    // Both have a checkout here, and a thread that made its #5.
    keep(b.root(), PROJECTS, &Projects::from([("ana/shop".into(), vec![b.root().to_owned()]), ("bob/shop".into(), vec![b.root().to_owned()])])).unwrap();
    let thread = |id: &str, repo: &str| format!(r#"{{"threadId":"{id}","pullRequests":[{{"repository":"{repo}","number":5,"url":"https://github.com/{repo}/pull/5","source":"created"}}]}}"#);
    b.0.set("threads.json", &format!("[{},{}]", thread("of-ana", "ana/shop"), thread("of-bob", "bob/shop")));
    let args = ["--repo", "shop", "--pr", "5", "--title", "Pay", "--metric", "Load,8,3,ms"].map(String::from);
    cli::add_from(&args, b.root(), Some(owner), &mut io::sink()).unwrap();
    // `add` also learns the checkout these tests run in.
    keep(b.root(), PROJECTS, &Projects::from([("ana/shop".into(), vec![b.root().to_owned()]), ("bob/shop".into(), vec![b.root().to_owned()])])).unwrap();
    list_5(&b, listed, from, "abc");
    let dir = inbox::folder(b.root(), "shop", 5);
    (b, dir)
}

fn list_5(b: &Box5, listed: &str, from: &str, head: &str) {
    let pull = github::Pull { repo: listed.into(), from: Some(from.into()), number: 5, head_sha: head.into(), mine: true, ..b.0.inbox().pulls[0].clone() };
    fs::create_dir_all(b.root().join("github")).unwrap();
    keep(&b.root().join("github"), "inbox.json", &github::Inbox { read: now(), pulls: vec![pull], forks: true, ..Default::default() }).unwrap();
}

/// The same list as an earlier version kept it.
fn older_5(b: &Box5, listed: &str, head: &str) {
    list_5(b, listed, "", head);
    let at = b.root().join("github");
    let i: github::Inbox = read(&at.join("inbox.json")).unwrap();
    let pulls = i.pulls.into_iter().map(|p| github::Pull { from: None, ..p }).collect();
    keep(&at, "inbox.json", &github::Inbox { forks: false, read: 1, pulls, ..i }).unwrap();
}

fn ask_shop(dir: &Path, head: Option<&str>) -> Decision {
    let d = Decision { revision: 1, verdict: Verdict::Changes, requests: vec!["Bigger".into()], head: head.map(String::from), repo: None, merged: false, only: Vec::new() };
    inbox::answer(dir, Some(&d)).unwrap();
    d
}

#[test]
fn a_request_never_goes_to_whoever_made_the_pull_request_of_another_owner() {
    // The commit is there if it was asked while an earlier version took one for the other.
    for (n, head) in [None, Some("abc")].into_iter().enumerate() {
        let (b, dir) = sent_from(&format!("apart-sent-{n}"), "Ana/shop", "Bob/shop", "Bob/shop");
        let d = ask_shop(&dir, head);
        later(WAIT);
        b.round();
        assert_eq!((state(&dir, &d), b.times()), (Some(State::Sent), 1), "{head:?}");
        assert!(b.sent().starts_with("to of-ana\n") && b.sent().contains("Ana/shop#5"), "{}", b.sent());
        assert_eq!(got_at(&dir, &d), None, "that commit is of the other one");
    }
    // Nobody here made it: it stays for `reply`.
    let (b, dir) = sent_from("apart-nobody", "Eve/shop", "Bob/shop", "Bob/shop");
    let d = ask_shop(&dir, None);
    later(WAIT);
    b.round();
    assert_eq!(b.times(), 0);
    assert!(matches!(state(&dir, &d), Some(State::Failed(_))));
}

#[test]
fn a_request_that_was_read_stands_whatever_another_owner_pushes() {
    let args = ["--repo", "shop", "--pr", "5"].map(String::from);
    for (n, head) in [None, Some("abc"), Some("old")].into_iter().enumerate() {
        let (b, dir) = sent_from(&format!("apart-read-{n}"), "Ana/shop", "Bob/shop", "Bob/shop");
        let d = ask_shop(&dir, head);
        let stands = || cli::look(b.root(), "shop", 5, None).unwrap().is_some_and(|(is, known)| is == d && known.counts(&d) && known.gives(&d));
        assert!(stands(), "{head:?}");
        cli::hand_over_from(&args, b.root(), Some("Ana/shop"), &mut io::sink(), &mut io::sink()).unwrap();
        assert_eq!((got(&dir, &d), got_at(&dir, &d)), (Got::Yes, None), "{head:?}");
        assert!(stands(), "{head:?}: reading it is not answering it");
        list_5(&b, "Bob/shop", "Bob/shop", "abc1");
        assert!(stands(), "{head:?}: that push is of the other one");
        // New evidence is the answer.
        let again = ["--repo", "shop", "--pr", "5", "--metric", "Load,8,2,ms"].map(String::from);
        cli::add_from(&again, b.root(), Some("Ana/shop"), &mut io::sink()).unwrap();
        assert!(cli::look(b.root(), "shop", 5, None).unwrap().is_none(), "{head:?}");
    }
}

#[test]
fn a_request_from_before_updating_waits_until_the_list_says_whose_it_is() {
    // From the fork it was sent from, or only called the same. Then GitHub may have said how its own is.
    let cases = [("Ana/shop", None, Some("of-bob")), ("Bob/shop", Some(github::State::Open), Some("of-ana")), ("Bob/shop", None, None)];
    for (n, (from, found, to)) in cases.into_iter().enumerate() {
        let listed = "Bob/shop";
        let (b, dir) = sent_from(&format!("older-sent-{n}"), "Ana/shop", listed, from);
        older_5(&b, listed, "abc");
        let d = ask_shop(&dir, Some("abc"));
        later(WAIT);
        b.round();
        // Also without network for hours.
        later(PATIENCE * 10);
        b.round();
        assert_eq!((b.times(), state(&dir, &d)), (0, Some(State::Waiting)), "{to:?}");
        if let Some(state) = found {
            inbox::keep_there(&dir, &inbox::There { repo: "Ana/shop".into(), state, since: now() }).unwrap();
        }
        list_5(&b, listed, from, "abc");
        b.round();
        if let Some(to) = to {
            assert!(b.sent().starts_with(&format!("to {to}\n")), "{}", b.sent());
        } else {
            // This late, nobody knows if it is still open.
            assert_eq!(b.times(), 0);
            assert!(matches!(state(&dir, &d), Some(State::Failed(why)) if why.contains("could not find it on GitHub")));
        }
    }
}

#[test]
fn a_request_from_before_updating_doesnt_give_up_without_network() {
    for sleeps in [false, true] {
        let (b, dir) = sent_from(&format!("older-offline-{sleeps}"), "Ana/shop", "Bob/shop", "Ana/shop");
        older_5(&b, "Bob/shop", "abc");
        let d = ask_shop(&dir, Some("abc"));
        // The one Twoup that stays open, so what it waits counts from the same start.
        let began = now();
        for wait in [WAIT, PATIENCE + 1, PATIENCE * 10] {
            later(wait);
            if sleeps {
                slept(b.root());
                later(WAIT);
            }
            round(b.root(), &|| b.t3(), began);
            assert_eq!((b.times(), state(&dir, &d)), (0, Some(State::Waiting)), "{sleeps} {wait}");
        }
        // The network is back.
        list_5(&b, "Bob/shop", "Ana/shop", "abc");
        round(b.root(), &|| b.t3(), began);
        assert_eq!((b.times(), state(&dir, &d)), (1, Some(State::Sent)), "{sleeps}: {}", b.sent());
    }
}

#[test]
fn a_request_read_before_the_list_says_whose_it_is_isnt_answered_by_an_older_push() {
    let (b, dir) = sent_from("older-read", "Ana/shop", "Bob/shop", "Ana/shop");
    // The person looked at one commit, and there was another when the agent read it.
    older_5(&b, "Bob/shop", "abc1");
    let d = ask_shop(&dir, Some("abc"));
    let args = ["--repo", "shop", "--pr", "5"].map(String::from);
    cli::hand_over_from(&args, b.root(), Some("Ana/shop"), &mut io::sink(), &mut io::sink()).unwrap();
    let counts = || cli::look(b.root(), "shop", 5, None).unwrap().unwrap().1.counts(&d);
    assert!(counts());
    list_5(&b, "Bob/shop", "Ana/shop", "abc1");
    assert!(counts(), "that push was there already");
    list_5(&b, "Bob/shop", "Ana/shop", "abc2");
    assert!(!counts(), "this one came after");
}

#[test]
fn a_request_about_a_pull_request_from_a_fork_follows_the_original() {
    for owner in ["Ana/shop", "ana/SHOP", "Bob/shop", "bob/Shop"] {
        let (b, dir) = sent_from(&format!("fork-{}", owner.replace('/', "-")), owner, "Bob/shop", "Ana/shop");
        let d = ask_shop(&dir, Some("abc"));
        let of = about(&dir, &d).unwrap();
        assert_eq!(whole(b.root(), &of).as_deref(), Some("Bob/shop"), "{owner}");
        assert_eq!(commit(b.root(), &dir, &d).as_deref(), Some("abc"), "{owner}");
        later(WAIT);
        b.round();
        assert!(b.sent().starts_with("to of-bob\n"), "{owner}: {}", b.sent());
        let counts = || cli::look(b.root(), "shop", 5, None).unwrap().unwrap().1.counts(&d);
        assert!(counts(), "{owner}");
        list_5(&b, "Bob/shop", "Ana/shop", "abc1");
        assert!(!counts(), "{owner}: a push to it answers");
    }
}

#[test]
fn taking_it_back_stops_it_or_says_it_is_too_late() {
    let b = Box5::new("withdraw");
    let d = b.ask("Bigger");
    assert_eq!((withdraw(&b.dir(), &d), b.state(&d)), (Some(State::Waiting), None));
    let d = b.ask("Smaller");
    edit(&b.dir(), |v| set(v, &d, &State::Waiting, State::Sending)).unwrap();
    assert_eq!((withdraw(&b.dir(), &d), b.state(&d)), (Some(State::Sending), Some(State::Sending)));
}

#[test]
fn what_happens_while_the_thread_is_looked_for_still_counts() {
    // It is read, replaced, taken back or done by then.
    let done: [(&str, &dyn Fn(&Box5)); 4] = [
        ("read", &|b| _ = b.reply()),
        ("replaced", &|b| _ = b.ask("Smaller")),
        ("undone", &|b| inbox::answer(&b.dir(), None).unwrap()),
        ("pushed", &|b| b.revise()),
    ];
    for (name, change) in done {
        let b = Box5::new(&format!("while-{name}"));
        b.ask("Bigger");
        later(WAIT);
        round(b.root(), &|| (change(&b), b.t3()).1, now());
        assert_eq!(b.times(), 0, "{name}");
        b.round();
        assert_eq!(b.times(), 0, "{name}");
    }
}

#[test]
fn an_answer_that_is_not_saved_leaves_the_one_before_as_it_was() {
    let b = Box5::new("unsaved");
    let first = b.ask("Bigger");
    let second = Decision { requests: vec!["Smaller".into()], ..first.clone() };
    // Twoup ended between the two.
    expect(&b.dir(), &second, WAIT).unwrap();
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&first), b.state(&second)), (1, Some(State::Sent), None));
    // It was slow, and by then its note was gone.
    expect(&b.dir(), &second, 0).unwrap();
    b.round();
    assert_eq!(b.state(&second), None);
    inbox::answer(&b.dir(), Some(&second)).unwrap();
    assert_eq!(b.state(&second), Some(State::Waiting));
    // Nothing can be written over a folder.
    let file = b.dir().join("decision.json");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    let third = Decision { requests: vec!["Rounder".into()], ..first.clone() };
    assert!(inbox::answer(&b.dir(), Some(&third)).is_err());
    assert_eq!((b.state(&second), b.state(&third)), (Some(State::Waiting), None));
    // Not being able to note who to tell doesn't lose the answer.
    fs::remove_dir(&file).unwrap();
    fs::remove_file(b.root().join("wake.edit")).unwrap();
    fs::create_dir(b.root().join("wake.edit")).unwrap();
    inbox::answer(&b.dir(), Some(&third)).unwrap();
    assert_eq!(b.reply(), "changes\nRounder");
}

#[test]
fn a_slow_save_is_neither_dropped_nor_sent_after_reply_read_it() {
    // A round saw the old answer before the save, and reached its removal only after the new answer landed.
    let b = Box5::new("slow-drop");
    let first = b.ask("Bigger");
    let second = Decision { requests: vec!["Smaller".into()], ..first.clone() };
    expect(&b.dir(), &second, 0).unwrap();
    inbox::answer(&b.dir(), Some(&second)).unwrap();
    drop_stale(b.root(), &b.dir(), &second);
    assert_eq!(b.state(&second), Some(State::Waiting));
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&second)), (1, Some(State::Sent)));

    // A round dropped the note before the save, then `twoup reply` read the saved answer before `note` ran.
    let b = Box5::new("slow-read");
    let first = b.ask("Bigger");
    let second = Decision { requests: vec!["Smaller".into()], ..first.clone() };
    expect(&b.dir(), &second, 0).unwrap();
    b.round();
    assert_eq!(b.state(&second), None);
    keep(&b.dir(), "decision.json", &second).unwrap();
    assert_eq!(b.reply(), "changes\nSmaller");
    note(&b.dir(), Some(&second), WAIT).unwrap();
    assert_eq!(b.state(&second), Some(State::Read));
    later(WAIT);
    b.round();
    assert_eq!((b.times(), b.state(&second)), (0, Some(State::Read)));

    // A stalled `note` from an older save does not overwrite or clear a newer answer's note.
    let b = Box5::new("slow-note");
    let first = b.ask("Bigger");
    let second = b.ask("Smaller");
    note(&b.dir(), Some(&first), WAIT).unwrap();
    note(&b.dir(), None, WAIT).unwrap();
    assert_eq!((b.state(&first), b.state(&second)), (None, Some(State::Waiting)));
}

#[test]
fn an_answer_that_was_not_printed_is_still_told() {
    struct Shut;
    impl Write for Shut {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let b = Box5::new("shut");
    let d = b.ask("Bigger");
    assert_eq!(cli::hand_over(&["--repo", "Ana/shop", "--pr", "5"].map(String::from), b.root(), &mut Shut), Ok(0));
    assert_eq!(b.state(&d), Some(State::Waiting));
}

#[test]
fn undo_leaves_alone_what_another_window_answered() {
    let b = Box5::new("other-window");
    let mut s = b.0.app();
    s.receive(inbox::load_all(b.root()));
    let at = s.prs.len() - 1;
    s.open(at);
    let mut rt = window(s, (1440.0, 900.0));
    press(&mut rt, "r");
    rt.update(|s, _| s.note = rune::TextEdit::new("Bigger"));
    rt.update(|s, _| s.send());
    let d = b.ask("Smaller");
    press(&mut rt, "z");
    assert!(words(&mut rt).contains("answered again somewhere else"));
    assert_eq!((b.state(&d), b.reply().as_str()), (Some(State::Waiting), "changes\nSmaller"));
}

#[test]
fn a_request_solved_before_it_was_told_wakes_nobody() {
    for solved in [false, true] {
        let b = Box5::new(&format!("solved-{solved}"));
        let github = b.root().join("github");
        fs::create_dir_all(&github).unwrap();
        // The list there is from before the request, so it can't say that it is solved.
        let pull = github::Pull { repo: "Ana/shop".into(), number: 5, head_sha: "abc".into(), ci: github::Ci::Pass, ..b.0.inbox().pulls[0].clone() };
        keep(&github, "inbox.json", &github::Inbox { read: now(), pulls: vec![pull], ..Default::default() }).unwrap();
        let d = Decision { revision: 1, verdict: Verdict::Changes, requests: vec!["Fix the failing checks.".into()], head: Some("abc".into()), repo: None, merged: false, only: vec![crate::flow::Fault::Checks] };
        inbox::answer(&b.dir(), Some(&d)).unwrap();
        if solved {
            inbox::retire(&b.dir(), &d).unwrap();
        }
        later(WAIT);
        b.round();
        let (times, state) = if solved { (0, None) } else { (1, Some(State::Sent)) };
        assert_eq!((b.times(), b.state(&d)), (times, state));
        assert_eq!(b.reply(), if solved { "waiting" } else { "changes\nFix the failing checks." });
    }
}

#[test]
fn a_push_before_it_was_told_does_not_lose_the_request() {
    for evidence in [false, true] {
        for (head, times) in [(Some("abc1"), 1), (None, 0)] {
            let b = Box5::new(&format!("pushed-{evidence}-{times}"));
            if !evidence {
                fs::remove_file(b.dir().join("story.json")).unwrap();
            }
            let github = b.root().join("github");
            fs::create_dir_all(&github).unwrap();
            let list = |head: Option<&str>| {
                let pulls = head.map(|h| github::Pull { repo: "Ana/shop".into(), number: 5, head_sha: h.into(), ..b.0.inbox().pulls[0].clone() });
                keep(&github, "inbox.json", &github::Inbox { read: now(), pulls: pulls.into_iter().collect(), ..Default::default() }).unwrap();
            };
            list(Some("abc"));
            let repo = (!evidence).then(|| "Ana/shop".to_owned());
            let d = Decision { revision: u32::from(evidence), verdict: Verdict::Changes, requests: vec!["Bigger".into()], head: Some("abc".into()), repo, merged: false, only: Vec::new() };
            inbox::answer(&b.dir(), Some(&d)).unwrap();
            // New commits, or it is no longer open.
            list(head);
            later(WAIT);
            b.round();
            assert_eq!((b.times(), b.state(&d)), (times, head.map(|_| State::Sent)), "evidence {evidence}, {head:?}");
        }
    }
}

/// PR 4 of the person, asked for changes in the window. Gives its row and its folder.
fn asked_4(f: &Fake) -> (crate::App, github::Inbox, usize, PathBuf) {
    let i = f.inbox();
    let mut s = f.app();
    listed_4(f, &mut s, &i);
    let at = crate::github::tests::row(&s, 4);
    s.open(at);
    ask_4(&mut s, "Change the title");
    (s, i, at, inbox::folder(&f.0, "SebastianV75/twoup", 4))
}

fn ask_4(s: &mut crate::App, words: &str) {
    s.start_request();
    s.note = rune::TextEdit::new(words);
    s.send();
}

/// The list as the window and the commands read it.
fn listed_4(f: &Fake, s: &mut crate::App, i: &github::Inbox) {
    let i = github::Inbox { read: now(), ..i.clone() };
    fs::create_dir_all(f.0.join("github")).unwrap();
    keep(&f.0.join("github"), "inbox.json", &i).unwrap();
    s.hear(github::News::Inbox(i));
}

fn push_4(f: &Fake, s: &mut crate::App, i: &mut github::Inbox) {
    i.pulls.iter_mut().find(|p| p.number == 4).unwrap().head_sha = "abc1".into();
    listed_4(f, s, i);
}

fn reply_4(f: &Fake) -> String {
    let mut out = Vec::new();
    cli::hand_over(&["--repo", "SebastianV75/twoup", "--pr", "4"].map(String::from), &f.0, &mut out).unwrap();
    String::from_utf8(out).unwrap().trim_end().to_owned()
}

fn add_4(f: &Fake) -> Result<String, String> {
    cli::add(&["--repo", "SebastianV75/twoup", "--pr", "4", "--title", "T", "--metric", "Load,2,1,s"].map(String::from), &f.0)
}

const ENDS: [State; 3] = [State::Nowhere, State::Unsure, State::Waiting];

#[test]
fn a_request_copied_by_hand_is_answered_by_a_push() {
    for (n, end) in ENDS.into_iter().chain([State::Failed("no".into())]).enumerate() {
        let f = Fake::new(&format!("copied-{n}"));
        let (s, mut i, at, dir) = asked_4(&f);
        edit(&dir, |v| v[0].state = end.clone()).unwrap();
        let mut rt = window(s, (1440.0, 900.0));
        rt.update(move |s, _| s.open(at));
        settled(&mut rt);
        rt.click("copy");
        assert_eq!(rt.state.news.as_deref(), Some("Request copied"));
        // It says nothing new about T3 Code, and `reply` still has it.
        let d: Decision = read(&dir.join("decision.json")).unwrap();
        assert_eq!((state(&dir, &d), cli::reply(&["--repo", "SebastianV75/twoup", "--pr", "4"].map(String::from), &f.0).unwrap().0), (Some(end.clone()), 0));
        push_4(&f, &mut rt.state, &mut i);
        for _ in 0..2 {
            assert_eq!(rt.state.group(at), Some(crate::flow::Group::Decide), "{end:?}");
            assert_eq!(reply_4(&f), "waiting", "{end:?}");
            // Also once its turn to be told has passed, and it wasn't.
            later(WAIT);
            round(&f.0, &|| panic!("told after a push"), now());
            rt.state.hear_told(told(&f.0));
            listed_4(&f, &mut rt.state, &i);
        }
        assert!(add_4(&f).is_ok(), "{end:?}");
    }
}

#[test]
fn copying_a_request_neither_stops_it_nor_sends_it_twice() {
    for copies in [1, 2] {
        let f = Fake::new(&format!("copied-sent-{copies}"));
        std::os::unix::fs::symlink(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/fixtures/t3/t3"), f.0.join("t3")).unwrap();
        f.set("threads.json", &MADE.replace("ana/shop", "SebastianV75/twoup").replace("Ana/shop", "SebastianV75/twoup").replace("\"number\":5", "\"number\":4").replace("pull/5", "pull/4"));
        learn(&f.0, "SebastianV75/twoup", &f.0).unwrap();
        let (s, _, at, dir) = asked_4(&f);
        let mut rt = window(s, (1440.0, 900.0));
        rt.update(move |s, _| s.open(at));
        settled(&mut rt);
        for _ in 0..copies {
            rt.click("copy");
        }
        for _ in 0..3 {
            later(WAIT);
            round(&f.0, &|| Some(T3::at(f.0.join("t3"))), now());
        }
        let sent = fs::read_to_string(f.0.join("sent")).unwrap_or_default();
        let d: Decision = read(&dir.join("decision.json")).unwrap();
        assert_eq!((sent.lines().filter(|l| l.starts_with("to ")).count(), state(&dir, &d)), (1, Some(State::Sent)));
    }
}

/// `wake.json` as each version writes it. The first one had nowhere to say that it was read later.
#[test]
fn an_old_note_that_cannot_say_if_it_was_read_is_answered_by_a_push() {
    let states = [r#""nowhere""#, r#"{"failed":"no"}"#, r#""unsure""#];
    // What it has about reading, and whether the request is still owed after a push.
    for (n, (read, owed)) in [("", false), (r#","read":true"#, false), (r#","read":false"#, true)].into_iter().enumerate() {
        for (m, end) in states.iter().enumerate() {
            for evidence in [false, true] {
                let f = Fake::new(&format!("old-{n}-{m}-{evidence}"));
                if evidence {
                    add_4(&f).unwrap();
                }
                let mut i = f.inbox();
                let mut s = f.app();
                s.receive(inbox::load_all(&f.0));
                listed_4(&f, &mut s, &i);
                let dir = inbox::folder(&f.0, "SebastianV75/twoup", 4);
                fs::create_dir_all(&dir).unwrap();
                let head = &i.pulls.iter().find(|p| p.number == 4).unwrap().head_sha;
                let repo = if evidence { "" } else { r#","repo":"SebastianV75/twoup""# };
                let d = format!(r#"{{"revision":{},"verdict":"changes","requests":["Change the title"],"head":"{head}"{repo}}}"#, u32::from(evidence));
                fs::write(dir.join("decision.json"), &d).unwrap();
                fs::write(dir.join(FILE), format!(r#"[{{"answer":{d},"due":1,"since":0,"state":{end}{read}}}]"#)).unwrap();
                let case = format!("{read:?} {end} evidence {evidence}");
                push_4(&f, &mut s, &mut i);
                let mut s = f.app();
                s.receive(inbox::load_all(&f.0));
                listed_4(&f, &mut s, &i);
                let at = crate::github::tests::row(&s, 4);
                assert_eq!(s.group(at), Some(if owed { crate::flow::Group::Waiting } else { crate::flow::Group::Decide }), "{case}");
                if !evidence {
                    assert_eq!(add_4(&f).is_err(), owed, "{case}");
                }
                // With evidence a push alone never ended it for `reply`.
                assert_eq!(reply_4(&f), if owed || evidence { "changes\nChange the title" } else { "waiting" }, "{case}");
                assert!(add_4(&f).is_ok(), "{case}");
            }
        }
    }
}

#[test]
fn an_old_note_that_still_waits_was_not_read() {
    let f = Fake::new("old-waits");
    let (mut s, mut i, at, dir) = asked_4(&f);
    let old = fs::read_to_string(dir.join(FILE)).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&old).unwrap();
    v[0].as_object_mut().unwrap().remove("read");
    fs::write(dir.join(FILE), v.to_string()).unwrap();
    // Nobody to tell: that is written down by this version.
    later(WAIT);
    round(&f.0, &|| None, now());
    push_4(&f, &mut s, &mut i);
    assert_eq!((s.group(at), reply_4(&f).as_str()), (Some(crate::flow::Group::Waiting), "changes\nChange the title"));
}

#[test]
fn the_window_hears_that_a_request_was_read_without_reading_github() {
    use crate::flow::Group::{Decide, Waiting};
    for (n, end) in ENDS.into_iter().chain([State::Failed("no".into())]).enumerate() {
        for known in [true, false] {
            let case = format!("{end:?}, commit known {known}");
            let f = Fake::new(&format!("heard-{n}-{known}"));
            let (mut s, mut i, at, dir) = asked_4(&f);
            edit(&dir, |v| v[0].state = end.clone()).unwrap();
            push_4(&f, &mut s, &mut i);
            let was = told(&f.0);
            s.hear_told(was.clone());
            assert_eq!(s.group(at), Some(Waiting), "{case}");
            s.news = None;
            // The commit is unknown when there is no list to read it from as the agent gets the request:
            // the push the window has seen then answers it. With the list, that push came before. So is it
            // after a send that may have arrived, with the list or without it.
            if !known {
                fs::remove_file(f.0.join("github/inbox.json")).unwrap();
            }
            assert_eq!(reply_4(&f), "changes\nChange the title");
            let is = told(&f.0);
            assert!(was != is, "{case}: the window is only told what is new");
            s.hear_told(is);
            let then = if known && end != State::Unsure { Waiting } else { Decide };
            assert_eq!((s.group(at), s.news.as_deref()), (Some(then), None), "{case}");
        }
    }
}

#[test]
fn a_request_with_new_commits_nobody_read_says_so() {
    let f = Fake::new("says-unread");
    let (s, mut i, at, dir) = asked_4(&f);
    edit(&dir, |v| v[0].state = State::Nowhere).unwrap();
    let mut rt = window(s, (1440.0, 900.0));
    rt.update(move |s, _| s.open(at));
    let hear = |rt: &mut crate::github::tests::Rt| {
        let now = told(&f.0);
        rt.update(move |s, _| s.hear_told(now.clone()));
        words(rt)
    };
    const SAID: &str = "New commits, request still unread";
    assert!(!hear(&mut rt).contains(SAID));
    push_4(&f, &mut rt.state, &mut i);
    let all = hear(&mut rt);
    assert!(all.contains(SAID) && all.contains("Decide again"), "{all}");
    // The person fixed it, and says so.
    rt.click("again");
    assert_eq!(rt.state.group(at), Some(crate::flow::Group::Decide));
    assert!(!hear(&mut rt).contains(SAID));
    assert_eq!(reply_4(&f), "waiting");
}

#[test]
fn a_push_leaves_the_undo_of_a_request_that_was_not_sent() {
    for evidence in [false, true] {
        let f = Fake::new(&format!("undo-pushed-{evidence}"));
        if evidence {
            add_4(&f).unwrap();
        }
        let mut i = f.inbox();
        let mut s = f.app();
        s.receive(inbox::load_all(&f.0));
        listed_4(&f, &mut s, &i);
        let at = crate::github::tests::row(&s, 4);
        s.open(at);
        ask_4(&mut s, "Change the title");
        let dir = inbox::folder(&f.0, "SebastianV75/twoup", 4);
        let d: Decision = read(&dir.join("decision.json")).unwrap();
        push_4(&f, &mut s, &mut i);
        assert!(s.undo.is_some(), "evidence {evidence}: it still goes out, so it still can be undone");
        s.undo();
        assert_eq!((state(&dir, &d), s.group(at), reply_4(&f).as_str()), (None, Some(crate::flow::Group::Decide), "waiting"));

        // Once the agent has it and pushes there is nothing to take back.
        ask_4(&mut s, "Change the title again");
        assert!(s.undo.is_some());
        reply_4(&f);
        push_to_4(&f, &mut s, &mut i, "abc2");
        s.hear_told(told(&f.0));
        assert!(s.undo.is_none());

        // A push from before it got the request leaves Undo in sight, which says that it has it.
        s.open(at);
        ask_4(&mut s, "Change the title once more");
        push_to_4(&f, &mut s, &mut i, "abc3");
        assert_eq!(reply_4(&f), "changes\nChange the title once more", "evidence {evidence}");
        s.hear_told(told(&f.0));
        assert_eq!((s.group(at), s.undo.is_some()), (Some(crate::flow::Group::Waiting), true), "evidence {evidence}");
        s.undo();
        let said = s.news.as_deref().unwrap_or_default();
        assert!(said.starts_with("Undone here, but ") && said.contains("may already have the request"), "{said}");
    }
}

#[test]
fn undoing_a_second_request_after_a_push_does_not_bring_back_one_that_was_answered() {
    let f = Fake::new("undo-second");
    let (mut s, mut i, at, _) = asked_4(&f);
    reply_4(&f);
    s.open(at);
    // Changed on disk by the same window: a second request over the first one, which was read.
    s.status[at] = crate::data::Status::New;
    ask_4(&mut s, "Another title");
    push_4(&f, &mut s, &mut i);
    s.undo();
    assert_eq!((s.group(at), s.asked[at].len(), reply_4(&f).as_str()), (Some(crate::flow::Group::Decide), 0, "waiting"));
}

/// PR 4 asked for changes in the window, with evidence or without it.
fn asked_on_4(f: &Fake, evidence: bool) -> (crate::App, github::Inbox, usize, PathBuf) {
    if evidence {
        add_4(f).unwrap();
    }
    let i = f.inbox();
    let mut s = f.app();
    s.receive(inbox::load_all(&f.0));
    listed_4(f, &mut s, &i);
    let at = crate::github::tests::row(&s, 4);
    s.open(at);
    ask_4(&mut s, "Change the title");
    (s, i, at, inbox::folder(&f.0, "SebastianV75/twoup", 4))
}

fn push_to_4(f: &Fake, s: &mut crate::App, i: &mut github::Inbox, head: &str) {
    i.pulls.iter_mut().find(|p| p.number == 4).unwrap().head_sha = head.into();
    listed_4(f, s, i);
}

/// A `t3` whose thread "made" made PR 4.
fn t3_for_4(f: &Fake) {
    std::os::unix::fs::symlink(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/fixtures/t3/t3"), f.0.join("t3")).unwrap();
    f.set("threads.json", &MADE.replace("ana/shop", "SebastianV75/twoup").replace("Ana/shop", "SebastianV75/twoup").replace("\"number\":5", "\"number\":4").replace("pull/5", "pull/4"));
    learn(&f.0, "SebastianV75/twoup", &f.0).unwrap();
}

fn send_4(f: &Fake) {
    later(WAIT);
    round(&f.0, &|| Some(T3::at(f.0.join("t3"))), now());
}

/// Where the open window has PR 4, and one opened now.
fn groups(f: &Fake, s: &mut crate::App, i: &github::Inbox, at: usize) -> [Option<crate::flow::Group>; 2] {
    s.hear_told(told(&f.0));
    listed_4(f, s, i);
    let mut new = f.app();
    new.receive(inbox::load_all(&f.0));
    listed_4(f, &mut new, i);
    [s.group(at), new.group(crate::github::tests::row(&new, 4))]
}

const WAITS: [Option<crate::flow::Group>; 2] = [Some(crate::flow::Group::Waiting); 2];
const DECIDE: [Option<crate::flow::Group>; 2] = [Some(crate::flow::Group::Decide); 2];
const ASKED: &str = "changes\nChange the title";

#[test]
fn a_push_from_before_the_agent_got_the_request_does_not_answer_it() {
    for evidence in [false, true] {
        for sent in [false, true] {
            let case = format!("evidence {evidence}, sent {sent}");
            let f = Fake::new(&format!("before-{evidence}-{sent}"));
            t3_for_4(&f);
            let (mut s, mut i, at, dir) = asked_on_4(&f, evidence);
            push_to_4(&f, &mut s, &mut i, "abc1");
            if sent {
                send_4(&f);
                let d: Decision = read(&dir.join("decision.json")).unwrap();
                assert_eq!(state(&dir, &d), Some(State::Sent), "{case}");
            } else {
                assert_eq!(reply_4(&f), ASKED, "{case}");
            }
            assert_eq!(groups(&f, &mut s, &i, at), WAITS, "{case}");
            // Also each time the agent asks again, and after copying it.
            let d: Decision = read(&dir.join("decision.json")).unwrap();
            copied(&dir, &d);
            assert_eq!(reply_4(&f), ASKED, "{case}");
            assert_eq!(groups(&f, &mut s, &i, at), WAITS, "{case}");

            // The push that comes after it answers it.
            push_to_4(&f, &mut s, &mut i, "abc2");
            assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "{case}");
            assert_eq!(reply_4(&f), if evidence { ASKED } else { "waiting" }, "{case}");
            // Reading it again doesn't bring it back.
            assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "{case}");
        }
    }
}

/// Without the commit at that moment, the next one the list shows is taken for the answer, as before.
#[test]
fn a_request_given_with_no_commit_in_view_is_answered_by_a_push() {
    for (n, list) in ["none", "incomplete", "broken"].into_iter().enumerate() {
        for evidence in [false, true] {
            for sent in [false, true] {
                let case = format!("{list}, evidence {evidence}, sent {sent}");
                let f = Fake::new(&format!("unseen-{n}-{evidence}-{sent}"));
                t3_for_4(&f);
                let (mut s, mut i, at, _) = asked_on_4(&f, evidence);
                push_to_4(&f, &mut s, &mut i, "abc1");
                let file = f.0.join("github/inbox.json");
                match list {
                    "none" => fs::remove_file(&file).unwrap(),
                    "broken" => fs::write(&file, "{").unwrap(),
                    _ => keep(&f.0.join("github"), "inbox.json", &github::Inbox { read: now(), more: 1, ..Default::default() }).unwrap(),
                }
                if sent {
                    send_4(&f);
                } else {
                    assert_eq!(reply_4(&f), ASKED, "{case}");
                }
                listed_4(&f, &mut s, &i);
                assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "{case}");
            }
        }
    }
}

/// A send that may have arrived: nobody knows when the agent got the request.
#[test]
fn reading_after_a_send_that_may_have_arrived_keeps_no_commit() {
    for (n, state) in [State::Unsure, State::Sending].into_iter().enumerate() {
        let f = Fake::new(&format!("may-have-{n}"));
        let (mut s, mut i, at, dir) = asked_on_4(&f, false);
        edit(&dir, |v| v[0].state = state.clone()).unwrap();
        push_to_4(&f, &mut s, &mut i, "abc1");
        assert_eq!(reply_4(&f), ASKED, "{state:?}");
        assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "{state:?}");
        assert_eq!(reply_4(&f), "waiting", "{state:?}");
    }
}

/// The list moves on while the answer is being printed: the agent has it by then.
#[test]
fn a_push_seen_once_the_request_is_out_answers_it() {
    struct ThenPush<'a>(&'a Path, github::Inbox);
    impl std::io::Write for ThenPush<'_> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            keep(&self.0.join("github"), "inbox.json", &self.1)
        }
    }
    let f = Fake::new("while-printing");
    let (mut s, i, at, _) = asked_on_4(&f, false);
    let mut pushed = github::Inbox { read: now(), ..i.clone() };
    pushed.pulls.iter_mut().find(|p| p.number == 4).unwrap().head_sha = "abc1".into();
    let args = ["--repo", "SebastianV75/twoup", "--pr", "4"].map(String::from);
    cli::hand_over(&args, &f.0, &mut ThenPush(&f.0, pushed.clone())).unwrap();
    assert_eq!(groups(&f, &mut s, &pushed, at), DECIDE);
}

/// `add` refuses with the text of the request, so what the agent pushes from then on answers it.
#[test]
fn a_push_after_add_showed_the_request_answers_it() {
    for evidence in [false, true] {
        for sent in [false, true] {
            let case = format!("evidence {evidence}, sent {sent}");
            let f = Fake::new(&format!("refused-{evidence}-{sent}"));
            t3_for_4(&f);
            let (mut s, mut i, at, dir) = asked_on_4(&f, evidence);
            assert!(add_4(&f).unwrap_err().contains("Change the title"), "{case}");
            push_to_4(&f, &mut s, &mut i, "abc1");
            // Neither being refused again, sending it nor reading it moves when the agent got it.
            assert!(add_4(&f).is_err(), "{case}");
            if sent {
                send_4(&f);
                let d: Decision = read(&dir.join("decision.json")).unwrap();
                assert_eq!(state(&dir, &d), Some(State::Sent), "{case}");
            } else {
                assert_eq!(reply_4(&f), ASKED, "{case}");
            }
            assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "{case}");
        }
    }
}

#[test]
fn a_push_from_before_add_showed_the_request_does_not_answer_it() {
    for evidence in [false, true] {
        let f = Fake::new(&format!("refused-late-{evidence}"));
        let (mut s, mut i, at, _) = asked_on_4(&f, evidence);
        push_to_4(&f, &mut s, &mut i, "abc1");
        assert!(add_4(&f).is_err());
        assert_eq!(reply_4(&f), ASKED, "evidence {evidence}");
        assert_eq!(groups(&f, &mut s, &i, at), WAITS, "evidence {evidence}");
        push_to_4(&f, &mut s, &mut i, "abc2");
        assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "evidence {evidence}");
    }
}

/// Sends the request about PR 4 and does `meanwhile` before T3 Code answers `end`.
fn while_sending_4(f: &Fake, dir: &Path, end: &str, meanwhile: impl FnOnce()) {
    f.set("mode", "gate");
    let d: Decision = read(&dir.join("decision.json")).unwrap();
    later(WAIT);
    // The clock of the tests is of this thread, and the send goes in another.
    let ahead = LATER.get();
    std::thread::scope(|threads| {
        threads.spawn(|| {
            LATER.set(ahead);
            round(&f.0, &|| Some(T3::at(f.0.join("t3"))), now());
        });
        let end_by = Instant::now() + LIMIT;
        while state(dir, &d) != Some(State::Sending) {
            assert!(Instant::now() < end_by, "it was never sent");
            thread::sleep(LOOK);
        }
        meanwhile();
        f.set("go", end);
    });
}

#[test]
fn a_request_read_while_it_is_being_sent_is_not_answered_by_an_older_push() {
    for end in ["sent", "lost", "refuse"] {
        for evidence in [false, true] {
            let case = format!("{end}, evidence {evidence}");
            let f = Fake::new(&format!("during-{end}-{evidence}"));
            t3_for_4(&f);
            let (mut s, mut i, at, dir) = asked_on_4(&f, evidence);
            push_to_4(&f, &mut s, &mut i, "abc1");
            while_sending_4(&f, &dir, end, || assert_eq!(reply_4(&f), ASKED, "{case}"));
            assert_eq!(groups(&f, &mut s, &i, at), WAITS, "{case}");
            push_to_4(&f, &mut s, &mut i, "abc2");
            assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "{case}");
        }
    }
}

/// It surely didn't get there, so the commit it was at then says nothing about the agent.
#[test]
fn a_send_that_failed_keeps_no_commit() {
    let f = Fake::new("failed-send");
    t3_for_4(&f);
    let (mut s, mut i, at, dir) = asked_on_4(&f, true);
    push_to_4(&f, &mut s, &mut i, "abc1");
    while_sending_4(&f, &dir, "refuse", || {});
    copied(&dir, &read(&dir.join("decision.json")).unwrap());
    assert_eq!(reply_4(&f), ASKED);
    assert_eq!(groups(&f, &mut s, &i, at), DECIDE);
}

/// The agent may have pushed for it already, so reading it later says nothing about when it got it.
#[test]
fn reading_a_request_that_a_push_already_answered_does_not_bring_it_back() {
    for how in ["copied", "old note"] {
        let f = Fake::new(&format!("again-{}", how.len()));
        let (mut s, mut i, at, dir) = asked_on_4(&f, true);
        let d: Decision = read(&dir.join("decision.json")).unwrap();
        if how == "copied" {
            copied(&dir, &d);
        } else {
            // As a version that didn't keep the commit writes one that was read.
            let note = serde_json::json!([{ "answer": d, "due": 1, "since": 0, "state": "read", "read": true }]);
            fs::write(dir.join(FILE), note.to_string()).unwrap();
        }
        push_to_4(&f, &mut s, &mut i, "abc1");
        assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "{how}");
        assert_eq!(reply_4(&f), ASKED, "{how}");
        assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "{how}");
    }
}

/// Closed before the request went out, its note is dropped. Opened again, `add` shows the request, so
/// it has to write one: what is pushed from then on is the answer.
#[test]
fn a_push_after_add_showed_a_request_that_lost_its_note_answers_it() {
    for evidence in [false, true] {
        let f = Fake::new(&format!("reopened-{evidence}"));
        let (mut s, mut i, at, dir) = asked_on_4(&f, evidence);
        let d: Decision = read(&dir.join("decision.json")).unwrap();
        let open = i.clone();
        i.pulls.retain(|p| p.number != 4);
        listed_4(&f, &mut s, &i);
        let closed = inbox::There { repo: "SebastianV75/twoup".into(), state: github::State::Closed, since: now() };
        inbox::keep_there(&dir, &closed).unwrap();
        send_4(&f);
        assert_eq!(state(&dir, &d), None, "evidence {evidence}");

        i = open;
        inbox::keep_there(&dir, &inbox::There { state: github::State::Open, ..closed }).unwrap();
        listed_4(&f, &mut s, &i);
        assert!(add_4(&f).unwrap_err().contains("Change the title"), "evidence {evidence}");
        push_to_4(&f, &mut s, &mut i, "abc1");
        assert_eq!(reply_4(&f), ASKED, "evidence {evidence}");
        assert_eq!(groups(&f, &mut s, &i, at), DECIDE, "evidence {evidence}");
        assert_eq!(reply_4(&f), if evidence { ASKED } else { "waiting" }, "evidence {evidence}");
    }
}
