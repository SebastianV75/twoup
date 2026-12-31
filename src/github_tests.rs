//! Against a stand-in for `gh` that answers with recorded JSON. Nothing here uses the network.

use super::zones::{Touch, Zone};
use super::*;
use crate::data::{Evidence, PRS, Status};
use crate::flow::{self, Group, Step, Tone};
use crate::{App, inbox, poll, view};
use rune::{Env, Key, KeyEvent, Runtime};
use rune_kit::diff::LineKind;
use std::sync::Arc;

/// A folder with a `gh` of its own, removed at the end.
pub struct Fake(pub PathBuf);

impl Fake {
    pub fn new(name: &str) -> Fake {
        let d = env::temp_dir().join(format!("twoup-gh-{}-{name}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/fixtures/github/gh");
        // A link: starting a file another test is still writing fails on Linux.
        std::os::unix::fs::symlink(real, d.join("gh")).unwrap();
        Fake(d)
    }

    pub fn gh(&self) -> Gh {
        Gh::at(self.0.join("gh"))
    }

    pub fn set(&self, name: &str, v: &str) {
        fs::write(self.0.join(name), v).unwrap();
    }

    /// The files of a PR come from this commit from now on.
    fn files_of(&self, sha: &str) {
        self.set("files.json", &include_str!("fixtures/github/files.json").replace("8abb6d5e8866b2bf7c26886b873765e17d4b16c0", sha));
    }

    pub fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.0.join("calls")).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    pub fn inbox(&self) -> Inbox {
        self.gh().inbox().unwrap().0
    }

    pub fn app(&self) -> App {
        let mut s = App::new();
        s.root = self.0.clone();
        s
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Writes a script that can be started right away.
///
/// Another process writes it. If this one did, a test that starts a program at the same moment would
/// hand the open file to its child, and Linux doesn't start a file that anybody has open to write.
pub fn write_program(at: &Path, script: &str) {
    let done = Command::new("sh").args(["-c", "printf %s \"$1\" >\"$2\" && chmod 755 \"$2\"", "sh", script]).arg(at).status().unwrap();
    assert!(done.success(), "{}", at.display());
}

pub type Rt = Runtime<App>;

pub fn window(s: App, size: (f32, f32)) -> Rt {
    let mut rt = Runtime::new(s, view::view, size, Env::new(true, 1.0));
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(poll);
    settled(&mut rt);
    rt
}

pub fn settled(rt: &mut Rt) {
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
}

pub fn press(rt: &mut Rt, k: &str) {
    rt.key(KeyEvent::from(Key::Text(k.into())));
    settled(rt);
}

pub fn words(rt: &mut Rt) -> String {
    settled(rt);
    rt.accessibility_json().to_string()
}

pub fn row(s: &App, number: u32) -> usize {
    (0..s.prs.len()).find(|&i| s.prs[i].id == number && s.on_github(i).is_some()).unwrap()
}

/// What the window says about a PR, in one line.
fn facts(p: &Pr) -> String {
    flow::sentence(&flow::facts(p, &[]))
}

/// What the background would send after reading a PR.
pub fn read_pull(fake: &Fake, p: &Pull) -> News {
    let mut k = Kept::default();
    fake.files_of(&p.head_sha);
    let (_, _, trouble) = k.refresh(&fake.gh(), p);
    News::Pull { pull: Box::new(p.clone()), detail: Some(k.detail()), trouble }
}

#[test]
fn the_list_is_read_with_everything_needed_to_decide() {
    let fake = Fake::new("list");
    let i = fake.inbox();
    assert_eq!((i.login.as_str(), i.pulls.len(), i.more, &i.refused), ("SebastianV75", 3, 0, &None));
    let p = &i.pulls[0];
    assert_eq!((p.repo.as_str(), p.number, p.mine, p.ci, p.fits), ("SebastianV75/twoup", 4, true, Ci::Pass, Fits::Yes));
    assert_eq!(p.head_sha, "8abb6d5e8866b2bf7c26886b873765e17d4b16c0");
    assert!(p.green() && i.pulls[1].ci == Ci::Running && !i.pulls[1].green());
    let theirs = &i.pulls[2];
    assert_eq!((theirs.repo.as_str(), theirs.author.as_str(), theirs.mine, theirs.ci), ("acme/shop", "octocat", false, Ci::Fail));
}

#[test]
fn a_list_that_came_back_incomplete_is_never_taken_for_an_empty_one() {
    let missing = r#"{"data":{"viewer":{"login":"me"},"mine":null,"asked":{"issueCount":0,"nodes":[]}},"errors":[{"message":"Something went wrong"}]}"#;
    assert_eq!(listed(missing), Err(Trouble::Other("Something went wrong".into())));
    assert!(matches!(listed(r#"{"errors":[{"type":"RATE_LIMITED","message":"API rate limit exceeded"}]}"#), Err(Trouble::Limited(_))));
    assert!(matches!(listed("<html>"), Err(Trouble::Other(_))));
    // An organization that asks for its own login leaves holes, and says so.
    let holes = r#"{"data":{"viewer":{"login":"me"},"mine":{"issueCount":60,"nodes":[null,{}]},"asked":{"issueCount":0,"nodes":[]}},"errors":[{"message":"Resource protected by organization SAML enforcement."}]}"#;
    let i = listed(holes).unwrap();
    assert_eq!((i.pulls.len(), i.more), (0, 58));
    assert!(i.refused.unwrap().contains("SAML"));
}

/// The list with one pull request whose files are `files`.
fn with_files(files: Value) -> Pull {
    let mut v: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
    v["data"]["mine"]["nodes"][0]["files"] = files;
    listed(&v.to_string()).unwrap().pulls.remove(0)
}

#[test]
fn a_pull_request_says_what_it_touches_and_how_much_was_read() {
    let file = |path: &str, change: &str| json!({ "path": path, "changeType": change });
    let files = |of: usize, nodes: &[Value]| with_files(json!({ "totalCount": of, "nodes": nodes })).touched;
    let (login, code) = (file("src/login.rs", "ADDED"), file("src/list.rs", "MODIFIED"));
    let auth = [Touch { zone: Zone::Auth, files: vec!["src/login.rs".into()], count: 1 }];
    assert_eq!(files(0, &[]), Touched { zones: vec![], reading: Reading::All });
    assert_eq!(files(1, &[code.clone()]), Touched { zones: vec![], reading: Reading::All });
    assert_eq!(files(2, &[code.clone(), login.clone()]), Touched { zones: auth.to_vec(), reading: Reading::All });
    // Only the new name comes, so nobody can tell what it was.
    assert_eq!(files(2, &[file("src/enter.rs", "RENAMED"), login.clone()]), Touched { zones: auth.to_vec(), reading: Reading::Renamed });
    // The first hundred, and one that GitHub left out.
    let many = vec![code.clone(); 100];
    assert_eq!(files(100, &many).reading, Reading::All);
    assert_eq!(files(128, &many), Touched { zones: vec![], reading: Reading::Part { read: 100, of: 128 } });
    assert_eq!(files(2, &[login, Value::Null]), Touched { zones: auth.to_vec(), reading: Reading::Part { read: 1, of: 2 } });
    // What didn't come is never taken for a pull request that touches nothing.
    for nothing in [Value::Null, json!({}), json!({ "totalCount": 3, "nodes": null }), json!({ "totalCount": 3, "nodes": [null, null, null] }), json!({ "nodes": [code] })] {
        assert_eq!(with_files(nothing.clone()).touched, Touched::default(), "{nothing}");
    }
    assert_eq!(Touched::default().reading, Reading::Unread);
}

#[test]
fn files_that_did_not_come_leave_no_pull_request_out() {
    let mut v: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
    v["data"]["mine"]["nodes"][0]["files"] = Value::Null;
    v["errors"] = json!([{ "message": "Something went wrong", "path": ["mine", "nodes", 0, "files"] }]);
    let i = listed(&v.to_string()).unwrap();
    assert_eq!((i.pulls.len(), &i.refused, i.pulls[0].touched.reading, i.pulls[1].touched.reading), (3, &None, Reading::Unread, Reading::All));
    // Another one that came with it still shows.
    v["errors"].as_array_mut().unwrap().push(json!({ "message": "Resource protected by organization SAML enforcement.", "path": ["mine", "nodes", 1] }));
    assert!(listed(&v.to_string()).unwrap().refused.unwrap().contains("SAML"));
}

#[test]
fn a_list_that_is_too_much_with_files_comes_without_them() {
    let fake = Fake::new("no-files");
    let ask = || {
        let before = fake.calls().len();
        (fake.gh().inbox(), fake.calls().split_off(before).iter().map(|c| c.contains("changeType")).collect::<Vec<_>>())
    };
    let (got, calls) = ask();
    assert_eq!(calls, [true]);
    assert!(got.unwrap().0.pulls.iter().all(|p| p.touched.reading == Reading::All));
    for how in ["502", "504", "slow"] {
        fake.set("no-files", how);
        let (got, calls) = ask();
        let i = got.unwrap().0;
        assert_eq!(calls, [true, false], "{how}");
        assert_eq!((i.pulls.len(), i.refused), (3, None));
        assert!(i.pulls.iter().all(|p| p.touched == Touched::default()), "{how}");
    }
    // Asking for less doesn't help with anything else.
    for how in ["401", "403", "404", "429", "500", "503"] {
        fake.set("no-files", how);
        let (got, calls) = ask();
        assert!(got.is_err() && calls == [true], "{how}: {got:?}");
    }
    for how in ["signed-out", "offline"] {
        fake.set("mode", how);
        let (got, calls) = ask();
        assert!(got.is_err() && calls == [true], "{how}: {got:?}");
    }
}

#[test]
fn what_an_older_version_kept_was_not_checked() {
    let fake = Fake::new("kept-unread");
    let mut i = fake.inbox();
    i.pulls[0].touched = Touched { zones: vec![Touch { zone: Zone::Payments, files: vec!["src/refund.rs".into()], count: 4 }], reading: Reading::Part { read: 100, of: 128 } };
    keep(&fake.0, "inbox.json", &i).unwrap();
    assert_eq!(read::<Inbox>(&fake.0.join("inbox.json")), Some(i.clone()));
    let mut old = serde_json::to_value(&i).unwrap();
    for p in old["pulls"].as_array_mut().unwrap() {
        assert!(p.as_object_mut().unwrap().remove("touched").is_some());
    }
    fake.set("inbox.json", &old.to_string());
    let old: Inbox = read(&fake.0.join("inbox.json")).unwrap();
    assert_eq!((old.pulls.len(), &old.pulls[1].title), (3, &i.pulls[1].title));
    assert!(old.pulls.iter().all(|p| p.touched == Touched::default()));
}

#[test]
fn only_the_list_asks_for_files() {
    assert!(QUERY.contains("files(first: 100)") && !WITHOUT_FILES.contains("files(") && !ONE.contains("files("));
    let fake = Fake::new("one-files");
    let p = fake.inbox().pulls.remove(0);
    let now = |p: &Pull| fake.gh().now(p, "SebastianV75").unwrap().pull.touched;
    // The same commit keeps what the list said of it. Another one, or another branch, was not read.
    assert_eq!((p.touched.reading, now(&p)), (Reading::All, p.touched.clone()));
    assert!(!fake.calls().last().unwrap().contains("changeType"));
    assert_eq!(now(&Pull { head_sha: "abc123".into(), ..p.clone() }), Touched::default());
    assert_eq!(now(&Pull { base: "release".into(), ..p }), Touched::default());
}

#[test]
fn each_way_it_can_fail_has_its_own_words() {
    let fake = Fake::new("trouble");
    fake.set("mode", "signed-out");
    assert_eq!(fake.gh().inbox(), Err(Trouble::SignedOut));
    fake.set("mode", "offline");
    assert_eq!(fake.gh().inbox(), Err(Trouble::Offline));
    assert_eq!(Gh::at(fake.0.join("nothing")).inbox(), Err(Trouble::Missing));
    let http = |status: &str, more: &str, body: &str| judge(Some(1), &format!("HTTP/2.0 {status}\r\n{more}\r\n{body}"), "").unwrap_err();
    assert_eq!(http("401 Unauthorized", "", r#"{"message":"Bad credentials"}"#), Trouble::SignedOut);
    assert!(matches!(http("403 Forbidden", "Retry-After: 30\r\n", "{}"), Trouble::Limited(u) if u >= now() + 29));
    assert_eq!(http("404 Not Found", "", r#"{"message":"Not Found"}"#), Trouble::Refused(404, "Not Found".into()));
    assert!(matches!(http("502 Bad Gateway", "", "<html>"), Trouble::Other(_)));
}

/// Three rules, as GitHub gives them for a branch with several.
const RULES: &str = "Repository rule violations found\n\nChanges must be made through a pull request, with a review from someone who owns the code that changed.\n\n2 of 3 required status checks are expected: build and end-to-end tests.\n\nCommits must have verified signatures.";

#[test]
fn every_reason_github_gives_is_kept_up_to_a_limit() {
    let no = |body: Value| match judge(Some(1), &format!("HTTP/2.0 422 No\r\n\r\n{body}"), "").unwrap_err() {
        Trouble::Refused(422, why) => why,
        t => panic!("{t:?}"),
    };
    let whole = no(json!({ "message": RULES }));
    assert_eq!(whole, RULES.replace("\n\n", "\n"));
    assert_eq!(no(json!({ "message": "Validation Failed", "errors": ["One.", { "message": "Two." }, { "code": "custom" }] })), "One.\nTwo.");
    assert_eq!(no(json!({ "message": "Validation Failed", "errors": [{ "code": "custom" }] })), "Validation Failed");
    assert_eq!(no(json!({ "message": "x".repeat(1 << 20) })).chars().count(), REASON + 1);
    // What only has a line gets one.
    let said = Trouble::Refused(422, whole).say();
    assert!(!said.contains('\n') && said.chars().count() < 200 && said.contains("found Changes"), "{said}");
    // A rule that names a limit is not GitHub asking to wait.
    assert!(matches!(judge(Some(1), &format!("HTTP/2.0 403 No\r\n\r\n{}", json!({ "message": format!("{RULES}\n\nThe rate limit tests must pass.") })), ""), Err(Trouble::Refused(403, _))));
}

#[test]
fn the_page_says_the_whole_reason_and_the_row_one_line() {
    let f = Fake::new("whole");
    f.set("write", "422");
    f.set("why", &json!({ "message": RULES }).to_string());
    let mut s = f.app();
    let bin = f.0.join("gh");
    s.outbox.line = Some(crate::outbox::watch(&f.0, move || Some(Gh::at(bin.clone())), Arc::new(|| {})));
    let i = f.inbox();
    let p = i.pulls.iter().find(|p| p.number == 4).unwrap().clone();
    s.hear(News::Inbox(i));
    s.hear(read_pull(&f, &p));
    let at = row(&s, 4);
    s.open(at);
    let mut rt = window(s, (960.0, 600.0));
    press(&mut rt, "m");
    // Twice, if it first asks about something in the comments.
    if rt.state.outbox.orders.is_empty() {
        press(&mut rt, "m");
    }
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !rt.state.outbox.returned.contains_key(&at) {
        assert!(std::time::Instant::now() < end, "it never came back");
        settled(&mut rt);
    }
    let last = "Commits must have verified signatures";
    rt.update(move |s, _| s.open(at + 1));
    // With another one open there is only its row and the card.
    let said = words(&mut rt);
    assert!(said.contains("#4: not merged. GitHub said no: Repository rule violations found Changes") && !said.contains(last), "{said}");
    rt.update(move |s, _| s.open(at));
    assert!(words(&mut rt).contains(last));
}

#[test]
fn gh_is_found_where_macos_apps_would_miss_it() {
    let fake = Fake::new("find");
    let at = fake.0.join("gh");
    let place = at.to_str().unwrap();
    assert_eq!(find_in(Some("/no/such/folder".into()), &[place]).unwrap().bin, at);
    assert_eq!(find_in(Some(fake.0.clone().into()), &[]).unwrap().bin, at);
    assert!(find_in(None, &["/no/such/gh"]).is_none());
    assert!(PLACES.contains(&"/opt/homebrew/bin/gh") && PLACES.contains(&"/usr/local/bin/gh"));
}

#[test]
fn asking_again_sends_the_tags_and_only_takes_what_changed() {
    let fake = Fake::new("etag");
    let p = fake.inbox().pulls.remove(0);
    let mut k = Kept::default();
    let (changed, until, trouble) = k.refresh(&fake.gh(), &p);
    assert_eq!((changed, until, trouble), (true, None, None));
    let d = k.detail();
    assert_eq!((d.head.as_str(), d.files.len(), d.checks.len()), (p.head_sha.as_str(), 2, 4));
    assert!(d.files.iter().all(|f| !f.hunks.is_empty()) && d.checks.iter().all(|c| c.passed == Some(true)));
    let said: Vec<_> = d.notes.iter().map(|n| (n.who.as_str(), n.said.as_str(), n.place.as_str())).collect();
    assert_eq!(said[..2], [("octocat", "Requested changes", ""), ("octocat", "Does the label fit in German?", "src/ui.rs")]);
    assert_eq!(said[3].0, "coderabbitai");
    assert!(said[3].1.starts_with("This repository does not receive automatic reviews"), "{said:?}");

    // From disk, as after closing the window. The list says nothing changed, so nothing is asked.
    keep(&fake.0, "kept.json", &k).unwrap();
    let mut k: Kept = read(&fake.0.join("kept.json")).unwrap();
    let asked = |k: &mut Kept, p: &Pull| {
        let before = fake.calls().len();
        let (changed, _, trouble) = k.refresh(&fake.gh(), p);
        assert_eq!(trouble, None);
        let calls = fake.calls().split_off(before);
        assert!(calls.iter().all(|c| c.contains("If-None-Match: W/")), "{calls:#?}");
        (changed, calls.len(), calls.iter().filter(|c| c.contains("/commits/")).count())
    };
    assert_eq!(asked(&mut k, &p), (false, 0, 0));
    assert_eq!(k.detail().files.len(), 2);

    // While checks run only they are asked about, and once more when they end.
    let runs = Pull { ci: Ci::Running, ..p.clone() };
    assert_eq!(asked(&mut k, &runs), (false, 2, 2));
    assert_eq!(asked(&mut k, &runs), (false, 2, 2));
    assert_eq!(asked(&mut k, &p), (false, 2, 2));
    assert_eq!(asked(&mut k, &p), (false, 0, 0));

    // Someone wrote something: the checks are still the same ones.
    fake.set("issue-comments.json", "[]");
    let p = Pull { updated: p.updated + 1, ..p };
    assert_eq!(asked(&mut k, &p), (true, 4, 0));
    assert_eq!(k.detail().notes.len(), 2);

    // After a push the checks are other ones, and what fails keeps the code that was there.
    fake.set("mode", "offline");
    let next = Pull { head_sha: "abc123".into(), ..p.clone() };
    assert_eq!(k.refresh(&fake.gh(), &next), (true, None, Some(Trouble::Offline)));
    let d = k.detail();
    assert_eq!((d.head, d.files.len(), d.checks.len()), (p.head_sha.clone(), 2, 0));
    // What failed is asked for again.
    fake.set("mode", "");
    assert_eq!(k.old(&next), (true, true));
    // GitHub still gives the code of the commit before: it says so, and is asked again.
    assert_eq!(k.refresh(&fake.gh(), &next).2, None);
    assert_eq!((k.detail().head, k.old(&next)), (p.head_sha.clone(), (true, false)));
    fake.files_of("abc123");
    assert_eq!(k.refresh(&fake.gh(), &next).2, None);
    assert_eq!((k.detail().checks.len(), k.old(&next)), (4, (false, false)));
}

/// Fills the conversation of a PR as GitHub would answer about it: `n` reviews, `n` comments on lines
/// and `n` comments, each written after the one before. The words say which one it is.
fn conversation(fake: &Fake, n: usize) {
    let at = |i: usize| format!("2026-12-22T{:02}:{:02}:{:02}Z", i / 3600, i / 60 % 60, i % 60);
    let user = json!({ "login": "octocat" });
    let comments: Vec<_> = (1..=n).map(|i| json!({ "id": 7_935_010_000_u64 + i as u64, "user": user, "body": format!("Comment {i} of {n}"), "created_at": at(i * 3) })).collect();
    let reviews: Vec<_> = (1..=n).map(|i| json!({ "id": i, "user": user, "body": format!("Review {i} of {n}"), "state": "COMMENTED", "submitted_at": at(i * 3 + 1) })).collect();
    let lines: Vec<_> = (1..=n).rev().map(|i| json!({ "id": i, "user": user, "body": format!("Line {i} of {n}"), "path": "src/ui.rs", "created_at": at(i * 3 + 2) })).collect();
    for (name, all) in [("issue-comments.json", &comments), ("reviews.json", &reviews), ("comments.json", &lines)] {
        fake.set(name, &json!(all[..n.min(100)]).to_string());
    }
    let last = |all: &[Value], when: &str| {
        let nodes: Vec<_> = all[n.saturating_sub(100)..]
            .iter()
            .map(|c| json!({ "fullDatabaseId": c["id"].to_string(), "author": user, "body": c["body"], "state": c["state"], when: c[if when == "createdAt" { "created_at" } else { "submitted_at" }] }))
            .collect();
        json!({ "totalCount": n, "nodes": nodes })
    };
    let pull = json!({ "totalCommentsCount": n * 3, "comments": last(&comments, "createdAt"), "reviews": last(&reviews, "submittedAt") });
    fake.set("newest.json", &json!({ "data": { "repository": { "pullRequest": pull } } }).to_string());
}

#[test]
fn the_newest_comment_is_read_however_many_there_are() {
    // How many of each there are, how many are read, and the calls that takes.
    for (n, read, calls) in [(0, 0, 6), (99, 297, 6), (100, 300, 7), (101, 302, 7), (250, 500, 7)] {
        let fake = Fake::new(&format!("many-{n}"));
        conversation(&fake, n);
        let (mut s, i) = with(&fake, 4, |_| ());
        let before = fake.calls().len();
        s.hear(read_pull(&fake, &i.pulls[0]));
        let notes = s.github.details[&s.sel].notes.clone();
        assert_eq!((notes.len(), fake.calls().len() - before), (read, calls), "{n}");
        let words_of: HashSet<_> = notes.iter().map(|n| &n.said).collect();
        assert_eq!(words_of.len(), read, "none is there twice: {n}");
        if n == 0 {
            continue;
        }
        let newest: Vec<_> = notes[..3].iter().map(|n| n.said.clone()).collect();
        assert_eq!(newest, [format!("Line {n} of {n}"), format!("Review {n} of {n}"), format!("Comment {n} of {n}")]);
        let tab = s.tabs().into_iter().find(|&t| s.pr().evidence[t].name() == "Comments").unwrap();
        s.show(tab);
        let mut rt = window(s, (1440.0, 900.0));
        let said = words(&mut rt);
        assert!(said.contains(&format!("Comment {n} of {n}")) && said.contains(&format!("Review {n} of {n}")));
        assert!(said.contains(&format!("{} more on GitHub", n * 3 - 8)), "{said}");
        // Of 101 on lines the first is left out, and of 250 the ones in between too.
        assert_eq!(said.contains(&format!("Twoup didn't read {}", n * 3 - read)), read < n * 3, "{said}");
        assert_eq!(said.contains("Twoup didn't read"), read < n * 3, "{said}");
    }
}

#[test]
fn a_long_conversation_is_only_read_again_when_there_is_something_new() {
    let fake = Fake::new("many-again");
    conversation(&fake, 100);
    let p = fake.inbox().pulls.remove(0);
    let mut k = Kept::default();
    assert_eq!(k.refresh(&fake.gh(), &p), (true, None, None));
    // As after closing the window.
    keep(&fake.0, "kept.json", &k).unwrap();
    let mut k: Kept = read(&fake.0.join("kept.json")).unwrap();
    let asked = |k: &mut Kept, p: &Pull| {
        let before = fake.calls().len();
        let (changed, _, trouble) = k.refresh(&fake.gh(), p);
        let calls = fake.calls().split_off(before);
        assert!(calls.iter().all(|c| c.contains("If-None-Match: W/") || c.contains("query newest")), "{calls:#?}");
        (changed, calls.len(), trouble)
    };
    assert_eq!(asked(&mut k, &p), (false, 0, None));
    // Something else about it changed.
    let p = Pull { updated: p.updated + 1, ..p };
    assert_eq!(asked(&mut k, &p), (false, 5, None));

    // The next comment leaves the first hundred as they were, so their tag says nothing is new.
    let first = fs::read_to_string(fake.0.join("issue-comments.json")).unwrap();
    conversation(&fake, 101);
    fake.set("issue-comments.json", &first);
    let p = Pull { updated: p.updated + 1, ..p };
    assert_eq!(asked(&mut k, &p), (true, 5, None));
    assert!(k.detail().notes.iter().any(|n| n.said == "Comment 101 of 101"));

    // What can't be read is said, is asked for again, and doesn't take away what there was.
    let good = fs::read_to_string(fake.0.join("newest.json")).unwrap();
    fake.set("newest.json", r#"{"data":{"repository":{"pullRequest":null}},"errors":[{"message":"Something went wrong"}]}"#);
    let p = Pull { updated: p.updated + 1, ..p };
    assert_eq!(asked(&mut k, &p), (true, 5, Some(Trouble::Other("Something went wrong".into()))));
    let d = k.detail();
    assert!(d.notes.iter().any(|n| n.said == "Comment 101 of 101") && d.unseen == Unseen::Newest && k.old(&p).0);
    assert_eq!(asked(&mut k, &p), (false, 5, Some(Trouble::Other("Something went wrong".into()))), "it is only told once");
    fake.set("newest.json", &good);
    assert_eq!(asked(&mut k, &p), (true, 5, None));
    assert_eq!((k.old(&p), k.detail().unseen), ((false, false), Unseen::Older(1)));

    // An older version kept no number to tell them apart by: the page is read again, once.
    let mut old = serde_json::to_value(&k).unwrap();
    for n in old["comments"]["body"].as_array_mut().unwrap() {
        n.as_object_mut().unwrap().remove("id");
    }
    let mut k: Kept = serde_json::from_value(old).unwrap();
    let p = Pull { updated: p.updated + 1, ..p };
    let before = fake.calls().len();
    assert_eq!(k.refresh(&fake.gh(), &p).2, None);
    assert_eq!(fake.calls()[before..].iter().filter(|c| c.contains("/issues/") && !c.contains("If-None-Match")).count(), 1);
    assert_eq!(k.detail().notes.len(), 302);
}

#[test]
fn a_short_page_an_older_version_kept_is_not_repeated() {
    let fake = Fake::new("many-old");
    conversation(&fake, 100);
    // Forty comments next to a hundred reviews.
    let part = |name: &str, at: &str| {
        let mut v: Value = serde_json::from_str(&fs::read_to_string(fake.0.join(name)).unwrap()).unwrap();
        v.pointer_mut(at).unwrap().as_array_mut().unwrap().truncate(40);
        fake.set(name, &v.to_string());
    };
    part("issue-comments.json", "");
    part("newest.json", "/data/repository/pullRequest/comments/nodes");
    let p = fake.inbox().pulls.remove(0);
    let mut k = Kept::default();
    k.refresh(&fake.gh(), &p);
    let mut old = serde_json::to_value(&k).unwrap();
    old.as_object_mut().unwrap().remove("newest");
    for page in ["reviews", "comments"] {
        for n in old[page]["body"].as_array_mut().unwrap() {
            n.as_object_mut().unwrap().remove("id");
        }
    }
    let mut k: Kept = serde_json::from_value(old).unwrap();
    k.refresh(&fake.gh(), &Pull { updated: p.updated + 1, ..p });
    assert_eq!(k.detail().notes.len(), 240);
}

#[test]
fn what_an_older_version_kept_is_completed_without_waiting_for_a_change() {
    // With a hundred of each, and with a hundred comments on lines and nothing else.
    for (name, only_lines, read) in [("many-kept", false, 302), ("many-kept-lines", true, 100)] {
        let fake = Fake::new(name);
        conversation(&fake, 101);
        if only_lines {
            fake.set("reviews.json", "[]");
            fake.set("issue-comments.json", "[]");
            let none = json!({ "totalCount": 0, "nodes": [] });
            let pull = json!({ "totalCommentsCount": 101, "comments": none, "reviews": none });
            fake.set("newest.json", &json!({ "data": { "repository": { "pullRequest": pull } } }).to_string());
        }
        let p = fake.inbox().pulls.remove(0);
        let mut k = Kept::default();
        assert_eq!(k.refresh(&fake.gh(), &p).2, None);
        let mut old = serde_json::to_value(&k).unwrap();
        old.as_object_mut().unwrap().retain(|k, _| k != "newest" && k != "late");
        for page in ["reviews", "lines", "comments"] {
            for n in old[page]["body"].as_array_mut().unwrap() {
                n.as_object_mut().unwrap().remove("id");
            }
        }
        let dir = fake.0.join("github");
        fs::create_dir_all(&dir).unwrap();
        fs::write(p.file(&dir), old.to_string()).unwrap();
        let good = fs::read_to_string(fake.0.join("newest.json")).unwrap();
        fake.set("newest.json", r#"{"data":null,"errors":[{"message":"Something went wrong"}]}"#);

        // The window asks for the same PR three times: GitHub fails, then answers, then has nothing new.
        let before = fake.calls().len();
        let (mut step, mut waits, told) = (0, Vec::new(), std::cell::RefCell::new(Vec::new()));
        let wanted = |wait| {
            step += 1;
            waits.push(wait);
            match step {
                1 | 3 | 5 => Ok(p.clone()),
                2 => Err(RecvTimeoutError::Timeout),
                4 => {
                    fake.set("newest.json", &good);
                    Err(RecvTimeoutError::Timeout)
                }
                _ => Err(RecvTimeoutError::Disconnected),
            }
        };
        watch_open(&dir, || Some(fake.gh()), wanted, |_, kept, trouble| {
            told.borrow_mut().push((kept.map(Kept::detail), trouble.is_some()));
            true
        });
        // Once it is asked for it is read shortly after, and by itself never again.
        assert_eq!(waits, [NEVER, REST, NEVER, REST, NEVER, NEVER], "{name}");
        assert_eq!(fake.calls()[before..].iter().filter(|c| c.contains("query newest")).count(), 2, "{name}");
        let told = told.into_inner();
        assert_eq!(told.iter().map(|t| t.1).collect::<Vec<_>>(), [false, true, false], "{name}");
        let d = told[2].0.as_ref().expect("the whole conversation");
        assert_eq!((d.notes.len(), d.unseen), (read, Unseen::Older(1)), "{name}");
        assert!(only_lines || d.notes.iter().any(|n| n.said == "Comment 101 of 101"));
    }
}

#[test]
fn a_full_page_without_words_still_says_what_is_missing() {
    let fake = Fake::new("many-silent");
    conversation(&fake, 0);
    let silent: Vec<_> = (1..=100).map(|i| json!({ "id": i, "user": { "login": "octocat" }, "body": "", "state": "COMMENTED", "submitted_at": "2026-12-22T00:00:00Z" })).collect();
    fake.set("reviews.json", &json!(silent).to_string());
    fake.set("newest.json", r#"{"data":null,"errors":[{"message":"Something went wrong"}]}"#);
    let (mut s, i) = with(&fake, 4, |_| ());
    s.hear(read_pull(&fake, &i.pulls[0]));
    let tab = s.tabs().into_iter().find(|&t| s.pr().evidence[t].name() == "Comments").expect("the tab is there");
    s.show(tab);
    assert!(words(&mut window(s, (960.0, 600.0))).contains("Twoup couldn't read the newest comments"));
}

#[test]
fn newest_comments_that_cant_be_read_are_said() {
    let fake = Fake::new("many-cut");
    conversation(&fake, 250);
    fake.set("newest.json", r#"{"data":null,"errors":[{"message":"Something went wrong"}]}"#);
    let (mut s, i) = with(&fake, 4, |_| ());
    s.hear(read_pull(&fake, &i.pulls[0]));
    let tab = s.tabs().into_iter().find(|&t| s.pr().evidence[t].name() == "Comments").unwrap();
    s.show(tab);
    let mut rt = window(s, (960.0, 600.0));
    assert!(words(&mut rt).contains("Twoup couldn't read the newest comments"));
}

#[test]
fn an_early_security_warning_stays_when_the_conversation_grows() {
    let fake = Fake::new("many-alarm");
    conversation(&fake, 250);
    let first = fs::read_to_string(fake.0.join("issue-comments.json")).unwrap();
    fake.set("issue-comments.json", &first.replace("Comment 2 of 250", "Security: it logs the token"));
    let (mut s, i) = with(&fake, 4, |_| ());
    s.hear(read_pull(&fake, &i.pulls[0]));
    let mut rt = window(s, (1440.0, 900.0));
    assert!(rt.presented("alarms").is_some() && words(&mut rt).contains("it logs the token"));
}

/// A run of a check as REST tells about it.
fn run(id: usize, name: &str, conclusion: &str) -> Value {
    json!({ "id": id, "name": name, "conclusion": conclusion, "html_url": format!("https://github.com/a/b/actions/runs/1/job/{id}") })
}

/// The runs of one time a workflow ran, as GraphQL tells about them: which ones fail, and the last ones.
fn suite(workflow: Option<u32>, runs: &[(usize, &str, &str)]) -> Value {
    let node = |&(id, name, conclusion): &(usize, &str, &str)| json!({ "databaseId": id, "name": name, "conclusion": conclusion, "url": format!("https://github.com/a/b/runs/{id}") });
    let bad: Vec<_> = runs.iter().filter(|r| !["SUCCESS", "NEUTRAL", "SKIPPED", ""].contains(&r.2)).map(node).collect();
    json!({
        "app": { "databaseId": 15368 },
        "workflowRun": workflow.map(|w| json!({ "event": "pull_request", "workflow": { "databaseId": w } })),
        "bad": { "totalCount": bad.len(), "nodes": bad },
        "last": { "nodes": runs.iter().map(node).collect::<Vec<_>>() },
    })
}

/// What GitHub answers when asked for the checks that fail.
fn failing_is(fake: &Fake, suites: &[Value], statuses: &[(String, &str)]) {
    let contexts: Vec<_> = statuses.iter().map(|(context, state)| json!({ "context": context, "state": state.to_uppercase() })).collect();
    let commit = json!({ "checkSuites": { "totalCount": suites.len(), "nodes": suites }, "status": { "contexts": contexts } });
    fake.set("failing.json", &json!({ "data": { "repository": { "object": commit } } }).to_string());
}

/// `n` check runs, newest first as GitHub gives them. The ones at these places fail, counted from 1.
fn many_runs(fake: &Fake, n: usize, bad: &[usize]) {
    let name = |i: usize| if bad.contains(&i) { format!("broken {i}") } else { format!("fine {i}") };
    let ends = |i: usize| if bad.contains(&i) { "failure" } else { "success" };
    let all: Vec<_> = (1..=n).map(|i| run(9000 - i, &name(i), ends(i))).collect();
    fake.set("check-runs.json", &json!({ "total_count": n, "check_runs": all[..n.min(100)] }).to_string());
    let suites: Vec<_> = bad.iter().map(|&i| suite(Some(i as u32), &[(9000 - i, &name(i), "FAILURE")])).collect();
    failing_is(fake, &suites, &[]);
}

/// `n` statuses, where the ones at these places fail.
fn many_statuses(fake: &Fake, n: usize, bad: &[usize]) {
    let all: Vec<_> = (1..=n).map(|i| if bad.contains(&i) { (format!("broken {i}"), "error") } else { (format!("fine {i}"), "success") }).collect();
    let page: Vec<_> = all.iter().take(100).map(|(context, state)| json!({ "context": context, "state": state })).collect();
    fake.set("status.json", &json!({ "total_count": n, "statuses": page }).to_string());
    failing_is(fake, &[], &all);
}

/// Opens #4 with its checks failing. Returns the window's state on the tab of the checks, and how many calls that took.
fn red(fake: &Fake) -> (App, usize) {
    let (mut s, i) = with(fake, 4, |p| p.ci = Ci::Fail);
    let before = fake.calls().len();
    s.hear(read_pull(fake, i.pulls.iter().find(|p| p.number == 4).unwrap()));
    let calls = fake.calls().len() - before;
    let tab = s.tabs().into_iter().find(|&t| s.pr().evidence[t].name() == "Checks").unwrap();
    s.show(tab);
    (s, calls)
}

const UNREAD: &str = "Twoup couldn't read all the checks that fail";

#[test]
fn every_check_that_fails_is_named_however_many_there_are() {
    // How many there are, which ones fail, and the calls that takes.
    let cases: [(usize, &[usize], usize); 5] = [(99, &[99], 6), (100, &[100], 7), (101, &[101], 7), (288, &[3, 100, 101, 250], 7), (100, &[1], 7)];
    for (kind, fill) in [("runs", many_runs as fn(&Fake, usize, &[usize])), ("statuses", many_statuses as fn(&Fake, usize, &[usize]))] {
        for (n, bad, calls) in cases {
            let fake = Fake::new(&format!("checks-{kind}-{n}-{}", bad[0]));
            fake.set("check-runs.json", r#"{"total_count":0,"check_runs":[]}"#);
            fill(&fake, n, bad);
            let (mut s, asked) = red(&fake);
            let names: Vec<_> = bad.iter().map(|i| format!("broken {i}")).collect();
            assert_eq!(s.failed(s.sel), names, "{kind} {n}");
            assert_eq!(asked, calls, "{kind} {n}");
            s.start_request();
            assert_eq!(s.note.text.to_string(), format!("Fix the failing checks: {}.", names.join(", ")));
            s.composing = false;
            let mut rt = window(s, (1440.0, 900.0));
            let said = words(&mut rt);
            assert!(!said.contains(UNREAD), "{said}");
            for name in names {
                assert!(rt.presented(&format!("why-{name}")).is_some(), "{kind} {n}: {name}");
            }
        }
    }
}

#[test]
fn a_check_that_passed_when_it_ran_again_does_not_fail() {
    let fake = Fake::new("checks-again");
    // The first page has the failure too: GitHub counts it while the commit is the same.
    let mut page: Vec<_> = (1..=99).map(|i| run(9000 - i, &format!("fine {i}"), "success")).collect();
    page.push(run(50, "again", "failure"));
    fake.set("check-runs.json", &json!({ "total_count": 104, "check_runs": page }).to_string());
    let again = suite(Some(1), &[(60, "again", "SUCCESS"), (61, "still", "FAILURE"), (62, "runs now", "")]);
    let first = suite(Some(1), &[(50, "again", "FAILURE"), (51, "still", "FAILURE"), (52, "runs now", "FAILURE"), (53, "only then", "CANCELLED")]);
    // Another workflow may use the same name, and so may two jobs of one.
    let other = suite(Some(2), &[(40, "again", "FAILURE")]);
    let twins = suite(Some(3), &[(30, "twin", "FAILURE"), (31, "twin", "SKIPPED")]);
    // Without a workflow there is no telling whether it is the same check.
    let (app, app_later) = (suite(None, &[(20, "app", "FAILURE")]), suite(None, &[(21, "app", "SUCCESS")]));
    failing_is(&fake, &[first.clone(), again, other, twins, app, app_later], &[]);
    let (s, _) = red(&fake);
    let mut failed = s.failed(s.sel);
    failed.sort_unstable();
    assert_eq!(failed, ["again", "app", "only then", "still", "twin"]);
    let d = &s.github.details[&s.sel];
    assert_eq!(d.checks.iter().find(|c| c.name == "again" && c.passed == Some(false)).unwrap().url.as_deref(), Some("https://github.com/a/b/runs/40"));

    // Run again after the newer one, the older one is the last.
    let late = suite(Some(1), &[(70, "again", "FAILURE")]);
    failing_is(&fake, &[late, suite(Some(1), &[(60, "again", "SUCCESS")])], &[]);
    let (s, _) = red(&fake);
    assert_eq!(s.failed(s.sel), ["again"]);

    // With nothing left that fails, the tab says why GitHub still does, also if nothing is left to list.
    let failed: Vec<_> = (1..=100).map(|i| run(i, &format!("again {i}"), "failure")).collect();
    fake.set("check-runs.json", &json!({ "total_count": 200, "check_runs": failed }).to_string());
    failing_is(&fake, &[suite(Some(1), &[(50, "again", "FAILURE")]), suite(Some(1), &[(60, "again", "SUCCESS")])], &[]);
    let (mut s, _) = red(&fake);
    assert!(s.failed(s.sel).is_empty());
    s.start_request();
    assert_eq!(s.note.text.to_string(), "Fix the failing checks.");
    s.composing = false;
    assert!(words(&mut window(s, (960.0, 600.0))).contains("GitHub still counts a check that failed before and was run again"));
}

#[test]
fn failing_checks_that_cant_be_read_are_said() {
    let wrong = r#"{"data":{"repository":null},"errors":[{"message":"Something went wrong"}]}"#;
    let fake = Fake::new("checks-cut");
    many_runs(&fake, 150, &[2, 120]);
    let good = fs::read_to_string(fake.0.join("failing.json")).unwrap();
    fake.set("failing.json", wrong);
    let (s, _) = red(&fake);
    assert_eq!(s.failed(s.sel), ["broken 2"], "what the first page has");
    assert!(words(&mut window(s, (960.0, 600.0))).contains(UNREAD));

    // It is asked for again, and what an older version kept is completed without waiting for a change.
    let p = Pull { ci: Ci::Fail, ..fake.inbox().pulls.remove(0) };
    let names = |k: &Kept| k.detail().checks.iter().filter(|c| c.passed == Some(false)).map(|c| c.name.clone()).collect::<Vec<_>>();
    let mut k = Kept::default();
    fake.files_of(&p.head_sha);
    assert_eq!(k.refresh(&fake.gh(), &p).2, Some(Trouble::Other("Something went wrong".into())));
    assert_eq!((k.old(&p), k.detail().missed), ((false, true), Missed::Unread));
    fake.set("failing.json", &good);
    assert_eq!(k.refresh(&fake.gh(), &p), (true, None, None));
    assert_eq!((k.old(&p), k.detail().missed, names(&k)), ((false, false), Missed::Nothing, vec!["broken 2".into(), "broken 120".into()]));
    let mut old = serde_json::to_value(&k).unwrap();
    old.as_object_mut().unwrap().retain(|k, _| k != "failing" && k != "unnamed");
    old["statuses"]["body"].as_object_mut().unwrap().remove("total_count");
    let mut k: Kept = serde_json::from_value(old).unwrap();
    assert_eq!((k.old(&p), k.detail().missed), ((false, true), Missed::Unread));
    assert_eq!(k.refresh(&fake.gh(), &p), (true, None, None));
    assert_eq!((k.old(&p), names(&k).len()), ((false, false), 2));

    // Nothing is asked without a reason: they pass now, or it is another commit.
    let before = fake.calls().len();
    assert_eq!(k.refresh(&fake.gh(), &Pull { ci: Ci::Pass, ..p.clone() }).2, None);
    assert!(fake.calls()[before..].iter().all(|c| !c.contains("query failing")));
    assert_eq!(k.detail().missed, Missed::Nothing);

    // More than one answer holds: of one workflow, of workflows, or of statuses.
    let whole: Value = serde_json::from_str(&good).unwrap();
    for (at, v) in [("/checkSuites/totalCount", json!(101)), ("/checkSuites/nodes/0/bad/totalCount", json!(101)), ("/checkSuites/nodes/1", Value::Null)] {
        let mut cut = whole.clone();
        *cut.pointer_mut(&format!("/data/repository/object{at}")).unwrap() = v;
        fake.set("failing.json", &cut.to_string());
        let mut k = Kept::default();
        // A null is something GitHub could not work out this time, so it is asked again.
        let again = at.ends_with("nodes/1");
        assert_eq!(k.refresh(&fake.gh(), &p).2.is_some(), again, "{at}");
        assert_eq!((k.detail().missed, names(&k)[0].as_str(), k.old(&p).1), (Missed::Unread, "broken 2", again), "{at}");
    }

    // What was known stays when it can't be read again, next to what the first page says now.
    fake.set("failing.json", &good);
    let mut k = Kept::default();
    assert_eq!(k.refresh(&fake.gh(), &p).2, None);
    many_runs(&fake, 150, &[2, 5]);
    fake.set("failing.json", wrong);
    k.ci = None;
    assert!(k.refresh(&fake.gh(), &p).2.is_some());
    assert_eq!((k.detail().missed, names(&k)), (Missed::Unread, vec!["broken 5".into(), "broken 2".into(), "broken 120".into()]));

    // Half an answer: a run it left null, one that ran again, and another job with the name of one that fails.
    let page: Vec<_> = (1..=97).map(|i| run(9000 - i, &format!("fine {i}"), "success")).chain([run(50, "again", "failure"), run(51, "build", "failure"), run(52, "build", "failure")]).collect();
    fake.set("check-runs.json", &json!({ "total_count": 150, "check_runs": page }).to_string());
    let mut half = suite(Some(1), &[(50, "again", "FAILURE"), (51, "build", "FAILURE")]);
    half["bad"] = json!({ "totalCount": 3, "nodes": [half["bad"]["nodes"][0], half["bad"]["nodes"][1], null] });
    failing_is(&fake, &[half, suite(Some(1), &[(60, "again", "SUCCESS")])], &[]);
    let (s, _) = red(&fake);
    assert_eq!(s.failed(s.sel), ["build", "build"]);
    let mut rt = window(s, (960.0, 600.0));
    assert!(words(&mut rt).contains(UNREAD) && rt.presented("checks-again").is_some());

    many_statuses(&fake, 150, &[2]);
    let mut cut: Value = serde_json::from_str(&fs::read_to_string(fake.0.join("failing.json")).unwrap()).unwrap();
    cut["data"]["repository"]["object"]["status"]["contexts"].as_array_mut().unwrap().truncate(100);
    fake.set("failing.json", &cut.to_string());
    let mut k = Kept::default();
    assert_eq!(k.refresh(&fake.gh(), &p).2, None);
    assert_eq!(k.detail().missed, Missed::Unread);
}

#[test]
fn looking_never_writes() {
    let fake = Fake::new("reads");
    let p = fake.inbox().pulls.remove(0);
    Kept::default().refresh(&fake.gh(), &p);
    let calls = fake.calls();
    assert_eq!(calls.len(), 7);
    for c in calls {
        let get = c.contains(" --method GET repos/SebastianV75/twoup/");
        assert!(get || c.contains(" graphql --raw-field query=query {"), "{c}");
        assert!(!c.contains("mutation"));
    }
    // A name that would change the address is refused before asking.
    let odd = Pull { repo: "a/../../user".into(), ..p };
    assert!(Kept::default().refresh(&fake.gh(), &odd).2.is_some());
    assert_eq!(fake.calls().len(), 7);
}

#[test]
fn the_last_tenth_of_the_allowance_is_left_alone() {
    let fake = Fake::new("limit");
    fake.set("left", "501");
    assert_eq!(fake.gh().inbox().unwrap().1, None);
    fake.set("left", "500");
    let until = fake.gh().inbox().unwrap().1;
    assert_eq!(until, Some(4_102_444_800));
    let p = Pace { tried: 1000, until, ..Pace::default() };
    assert_eq!(p.wait(1000), Some(3600));
}

#[test]
fn it_looks_less_the_less_there_is_to_see() {
    assert_eq!([0, 1, 2, 3, 4, 40].map(pace), [60, 120, 240, 480, 900, 900]);
    let mut p = Pace { tried: 1000, quiet: 9, ..Pace::default() };
    assert_eq!(p.wait(1000), Some(900));
    p.running = true;
    assert_eq!(p.wait(1000), Some(120));
    p.hear(Look::Aside);
    assert_eq!(p.wait(1000), Some(300));
    p.hear(Look::Away);
    assert_eq!(p.wait(9000), None);

    // Coming back looks at once, unless it was a moment ago.
    p.hear(Look::Here);
    assert_eq!((p.wait(1020), p.wait(9000)), (Some(40), Some(0)));
    // The clock was set back.
    assert_eq!(p.wait(10), Some(60));
    // After a failure it tries again right away, but only when coming back.
    p.failed = true;
    p.hear(Look::Here);
    assert_eq!(p.wait(1020), Some(40));
    p.hear(Look::Aside);
    p.hear(Look::Here);
    assert_eq!(p.wait(1020), Some(0));
}

/// Makes what is on disk old enough to be read again.
fn age(fake: &Fake) {
    let dir = fake.0.join("github");
    let i: Inbox = read(&dir.join("inbox.json")).unwrap();
    keep(&dir, "inbox.json", &Inbox { read: i.read - 3600, ..i }).unwrap();
}

#[test]
fn nothing_is_asked_without_a_reason() {
    let fake = Fake::new("idle");
    let start = || {
        let bin = fake.0.join("gh");
        watch(&fake.0, move || Some(Gh::at(bin.clone())), Arc::new(|| {}))
    };
    let still = |line: &Line, calls: usize| {
        assert!(line.news.recv_timeout(Duration::from_millis(700)).is_err());
        assert_eq!(fake.calls().len(), calls);
    };
    let line = start();
    let News::Inbox(i) = next(&line.news) else { panic!("no list") };
    line.want.send(i.pulls[0].clone()).unwrap();
    next(&line.news);
    assert_eq!(fake.calls().len(), 7);
    // The same PR again, as after each look at the list.
    line.want.send(i.pulls[0].clone()).unwrap();
    still(&line, 7);
    drop(line);

    // Closed and opened again: all of it comes from disk.
    let line = start();
    next(&line.news);
    line.want.send(i.pulls[0].clone()).unwrap();
    assert!(matches!(next(&line.news), News::Pull { detail: Some(_), trouble: None, .. }));
    still(&line, 7);
    drop(line);

    // An hour later it is read again, and not while nobody sees the window.
    age(&fake);
    let line = start();
    next(&line.news);
    assert!(matches!(next(&line.news), News::Inbox(_)));
    line.look.send(Look::Away).unwrap();
    still(&line, 8);
}

#[test]
fn the_window_says_when_it_is_looked_at() {
    let fake = Fake::new("look");
    let (want, _wanted) = channel();
    let (look, looks) = channel();
    let (_news, news) = channel();
    let mut s = fake.app();
    s.github.line = Some(Line { want, look, news });
    let mut rt = window(s, (1440.0, 900.0));
    let said = || looks.try_iter().collect::<Vec<_>>();
    said();
    rt.window_focus(false);
    settled(&mut rt);
    assert_eq!(said(), [Look::Aside]);
    rt.set_live_visible(false);
    settled(&mut rt);
    assert_eq!(said(), [Look::Away]);
    rt.set_live_visible(true);
    settled(&mut rt);
    rt.window_focus(true);
    settled(&mut rt);
    assert_eq!(said(), [Look::Aside, Look::Here]);
    press(&mut rt, "j");
    assert_eq!(said(), [Look::Here], "opening a PR counts as using the window");
}

/// Waits for the background to say something.
fn next(rx: &Receiver<News>) -> News {
    rx.recv_timeout(Duration::from_secs(20)).expect("news")
}

#[test]
fn it_opens_from_disk_without_network() {
    let fake = Fake::new("disk");
    let start = || {
        let bin = fake.0.join("gh");
        watch(&fake.0, move || Some(Gh::at(bin.clone())), Arc::new(|| {}))
    };
    let Line { want, news: rx, look } = start();
    let News::Inbox(i) = next(&rx) else { panic!("no list") };
    want.send(i.pulls[0].clone()).unwrap();
    assert!(matches!(next(&rx), News::Pull { detail: Some(_), trouble: None, .. }));
    drop((want, rx, look));

    age(&fake);
    fake.set("mode", "offline");
    let Line { want, news: rx, look: _look } = start();
    let mut s = fake.app();
    s.github.connecting = true;
    let mut seen = Vec::new();
    for _ in 0..2 {
        let n = next(&rx);
        seen.push(matches!(n, News::Inbox(_)));
        s.hear(n);
    }
    assert_eq!(seen, [true, false], "what is on disk comes before the network");
    assert_eq!(s.count(None), 3);
    want.send(i.pulls[0].clone()).unwrap();
    s.hear(next(&rx));
    let at = row(&s, 4);
    assert_eq!(s.diffs[at].files().len(), 2);
    let mut rt = window(s, (1440.0, 900.0));
    let said = words(&mut rt);
    assert!(said.contains("Can't reach GitHub. Read 1h ago") && !said.contains("Sample data"), "{said}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(fake.0.join("github")).unwrap().permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn what_was_kept_goes_when_the_pr_does() {
    let fake = Fake::new("forget");
    let i = fake.inbox();
    let (gone, open) = (i.pulls[0].file(&fake.0), i.pulls[1].file(&fake.0));
    for f in [&gone, &open, &fake.0.join("inbox.json")] {
        fs::write(f, "{}").unwrap();
    }
    forget(&fake.0, &Inbox { pulls: vec![i.pulls[1].clone()], ..Inbox::default() });
    assert!(!gone.exists() && open.exists() && fake.0.join("inbox.json").exists() && fake.0.join("gh").exists());
}

#[test]
fn without_gh_the_samples_stay_and_the_window_says_why() {
    for (t, says) in [(Trouble::Missing, "Install GitHub CLI"), (Trouble::SignedOut, "gh auth login"), (Trouble::Offline, "Can't reach GitHub")] {
        let mut s = App::new();
        s.github.connecting = true;
        s.show_samples(false);
        assert_eq!(s.count(None), 0);
        let mut rt = window(s, (960.0, 600.0));
        assert!(words(&mut rt).contains("Reading GitHub"));
        rt.update(|s, _| {
            s.hear(News::Trouble(t.clone()));
        });
        assert!(words(&mut rt).contains(says));
        assert_eq!(rt.state.count(None), PRS.len());
        press(&mut rt, "j");
        press(&mut rt, "m");
    }
}

#[test]
fn without_github_the_samples_are_marked_and_go_after_real_ones() {
    for trouble in [None, Some(Trouble::SignedOut)] {
        let fake = Fake::new(if trouble.is_some() { "mixed-signed-out" } else { "mixed-off" });
        let mut s = fake.app();
        if let Some(t) = trouble {
            s.github.connecting = true;
            s.show_samples(false);
            s.hear(News::Trouble(t));
        }
        let mut rt = window(s, (960.0, 600.0));
        // Alone, they are as they were.
        assert!(!words(&mut rt).contains("Sample, "));
        let alone = rt.state.shown(Some(Group::Decide), None);
        crate::cli::add(&["--repo", "acme/shop", "--pr", "12", "--title", "Show the total", "--metric", "Page load,840,310,ms"].map(str::to_owned), &fake.0).unwrap();
        rt.update(|s, _| {
            s.receive(crate::inbox::load_all(&fake.0));
        });
        let said = words(&mut rt);
        let s = &rt.state;
        assert_eq!(s.prs[s.visible()[0]].id, 12);
        assert!(s.visible()[1..].iter().all(|&i| s.sample(i)));
        assert_eq!((alone, s.shown(Some(Group::Decide), None), s.shown(Some(Group::Waiting), None)), (PRS.len() - 1, 1, 0));
        // Only a sample waits: a "0" over it would say otherwise.
        assert!(!said.contains("Waiting, 0"));
        assert!(said.contains("Sample, To decide, harbor-web #482") && !said.contains("Sample, To decide, acme/shop"));
        assert!(rt.presented(&format!("sample-{}", rt.state.prs[0].key())).is_some());
        // With the last real one decided, the samples elsewhere are not said to be pull requests.
        rt.update(|s, _| {
            s.repo = Some("acme/shop");
            s.settle_selection();
        });
        settled(&mut rt);
        press(&mut rt, "a");
        let said = words(&mut rt);
        assert!(said.contains("Only samples are left in other repositories.") && !said.contains("waiting in other repositories"));
        assert!(rt.presented("show-all").is_some());
        // Nor is the one that waits.
        rt.click("show-all");
        rt.update(|s, _| (0..PRS.len()).filter(|&i| s.group(i) == Some(Group::Decide)).collect::<Vec<_>>().into_iter().for_each(|i| s.status[i] = Status::Merged));
        rt.update(|s, _| s.settle_selection());
        let said = words(&mut rt);
        assert!(said.contains("Only samples are waiting.") && !said.contains("1 pull request is waiting"));
    }
}

/// Presses a button and lets what it started come to rest.
fn click(rt: &mut Rt, key: &str) {
    rt.click(key);
    settled(rt);
}

#[test]
fn every_trouble_with_github_has_a_way_out() {
    for (t, ways) in [
        (Trouble::Missing, &["get-gh", "try-again"][..]),
        (Trouble::SignedOut, &["copy-login", "try-again"]),
        (Trouble::Offline, &["try-again"]),
        (Trouble::Refused(403, "no".into()), &["try-again"]),
        // It goes on by itself, and says when.
        (Trouble::Limited(now() + 600), &[]),
    ] {
        for size in [(960.0, 600.0), (1440.0, 900.0)] {
            let mut s = App::new();
            s.hear(News::Trouble(t.clone()));
            let rt = window(s, size);
            for key in ["get-gh", "copy-login", "try-again"] {
                assert_eq!(rt.presented(key).is_some(), ways.contains(&key), "{t:?}: {key} at {size:?}");
            }
        }
    }
}

#[test]
fn asking_again_reads_github_at_once_and_says_how_it_went() {
    let fake = Fake::new("again");
    fake.set("mode", "signed-out");
    let bin = fake.0.join("gh");
    let line = watch(&fake.0, move || Some(Gh::at(bin.clone())), Arc::new(|| {}));
    let mut s = fake.app();
    s.hear(next(&line.news));
    assert_eq!(s.github.trouble, Some(Trouble::SignedOut));
    s.github.line = Some(line);
    let mut rt = window(s, (1440.0, 900.0));
    let wait = |rt: &mut Rt| {
        for _ in 0..400 {
            settled(rt);
            if !rt.state.github.trying {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no answer");
    };
    click(&mut rt, "try-again");
    wait(&mut rt);
    assert!(rt.state.news.as_deref().is_some_and(|n| n.starts_with("Tried again. ")), "the same trouble must not look like nothing happened");
    // Signed in from a terminal in the meantime.
    fake.set("mode", "ok");
    click(&mut rt, "try-again");
    wait(&mut rt);
    assert_eq!((rt.state.github.trouble.clone(), rt.state.count(None)), (None, 3));
    assert!(rt.presented("try-again").is_none());
}

#[test]
fn asking_again_about_one_pull_request_answers_too() {
    let fake = Fake::new("again-one");
    fake.set("check-runs.json", "not json");
    let bin = fake.0.join("gh");
    let mut s = fake.app();
    s.github.line = Some(watch(&fake.0, move || Some(Gh::at(bin.clone())), Arc::new(|| {})));
    let mut rt = window(s, (1440.0, 900.0));
    let wait = |rt: &mut Rt, done: &dyn Fn(&App) -> bool| {
        for _ in 0..400 {
            settled(rt);
            if done(&rt.state) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no answer");
    };
    let failed = |s: &App| s.github.details.get(&s.sel).is_some_and(|d| d.trouble.is_some());
    wait(&mut rt, &failed);
    rt.update(|s, _| s.try_again());
    assert!(rt.state.trying());
    wait(&mut rt, &|s| !s.trying());
    assert!(rt.state.news.as_deref().is_some_and(|n| n.starts_with("Tried again. ")), "{:?}", rt.state.news);
    assert!(failed(&rt.state));

    // The one it was about is gone: there is nothing left to wait for.
    rt.update(|s, _| {
        s.try_again();
        s.hear(News::Inbox(Inbox { login: "me".into(), ..Inbox::default() }));
    });
    assert!(!rt.state.trying());

    // GitHub's limit: nothing is read until then, so it says so instead of trying forever.
    rt.update(|s, _| {
        s.hear(News::Trouble(Trouble::Limited(now() + 600)));
        s.news = None;
        s.try_again();
    });
    assert_eq!((rt.state.trying(), rt.state.news.clone()), (false, Some(Trouble::Limited(now() + 600).say())));
}

#[test]
fn the_empty_page_fits_whoever_it_is_for() {
    let fake = Fake::new("long-login");
    let mut s = fake.app();
    s.hear(News::Inbox(Inbox { login: "a-very-long-company-name-robot-account".into(), ..Inbox::default() }));
    let rt = window(s, (960.0, 600.0));
    let [x, _, w, h] = rt.presented("empty-said").unwrap().0;
    assert!(x > 260.0 && x + w <= 960.0 - 24.0 && h > 30.0, "{x} {w} {h}");
}

#[test]
fn the_examples_give_way_to_evidence_from_an_agent() {
    let fake = Fake::new("examples-evidence");
    let mut s = fake.app();
    s.hear(News::Inbox(Inbox { login: "me".into(), ..Inbox::default() }));
    s.examples(true);
    let after = fake.0.join("after.png");
    fs::write(&after, rune::encode_png_rgba8(2, 2, &[255; 16]).unwrap()).unwrap();
    crate::cli::add(&["--repo", "acme/shop", "--pr", "9", "--title", "Move it", "--after", &after.to_string_lossy()].map(str::to_owned), &fake.0).unwrap();
    s.receive(crate::inbox::load_all(&fake.0));
    assert_eq!((s.samples, s.count(None), s.pr().id), (false, 1, 9));
}

#[test]
fn asking_again_waits_for_the_limit_of_github() {
    let mut p = Pace { tried: 1000, until: Some(1500), ..Pace::default() };
    p.hear(Look::Again);
    assert_eq!(p.wait(1000), Some(500));
    p.until = None;
    assert_eq!(p.wait(1000), Some(0));
}

#[test]
fn an_empty_inbox_offers_the_examples_and_gives_way_to_real_ones() {
    let fake = Fake::new("nothing");
    let mut s = fake.app();
    s.hear(News::Inbox(Inbox { login: "me".into(), ..Inbox::default() }));
    let mut rt = window(s, (960.0, 600.0));
    assert!(rt.presented("copy-guide").is_some() && rt.presented("check-now").is_some());
    click(&mut rt, "examples");
    assert_eq!((rt.state.samples, rt.state.listed()), (true, true));
    // Reading GitHub again with nothing new leaves them.
    rt.update(|s, _| {
        s.hear(News::Inbox(Inbox { login: "me".into(), ..Inbox::default() }));
    });
    assert!(rt.state.samples);
    click(&mut rt, "hide-examples");
    assert_eq!((rt.state.samples, rt.state.count(None)), (false, 0));
    click(&mut rt, "examples");
    rt.update(|s, _| {
        s.hear(News::Inbox(fake.inbox()));
    });
    settled(&mut rt);
    assert_eq!((rt.state.samples, rt.state.count(None)), (false, 3));

    // Whoever has used it before is told that it is empty, and no more.
    let mut s = fake.app();
    s.known.insert("acme/shop-1".into(), crate::Seen::new(None, 1, now()));
    s.hear(News::Inbox(Inbox { login: "me".into(), ..Inbox::default() }));
    let rt = window(s, (960.0, 600.0));
    assert!(rt.presented("examples").is_none() && rt.presented("check-now").is_some());
}

#[test]
fn the_checks_that_fail_are_named_and_say_why() {
    let fake = Fake::new("why");
    let i = fake.inbox();
    let red = i.pulls.iter().find(|p| p.ci == Ci::Fail).unwrap().clone();
    let check = |name: &str, passed, url: Option<&str>| Check { name: name.into(), passed, url: url.map(str::to_owned) };
    let mut s = fake.app();
    s.hear(News::Inbox(i));
    s.hear(News::Pull {
        pull: Box::new(red.clone()),
        detail: Some(Detail {
            head: red.head_sha.clone(),
            checked: red.head_sha.clone(),
            files: Vec::new(),
            checks: vec![check("build", Some(true), None), check("lint", Some(false), Some("https://github.com/a/b/runs/1")), check("types", Some(false), None), check("e2e", Some(false), None), check("deploy", Some(false), None)],
            notes: Vec::new(),
            unseen: Unseen::Nothing,
            missed: Missed::Nothing,
        }),
        trouble: None,
    });
    let at = row(&s, red.number);
    s.open(at);
    let mut rt = window(s, (960.0, 600.0));
    assert!(words(&mut rt).contains("Checks fail: lint, types and 2 more"));
    assert!(rt.presented("why-lint").is_some() && rt.presented("why-types").is_some() && rt.presented("why-build").is_none());
}

#[test]
fn real_prs_replace_the_samples_each_in_its_group() {
    let fake = Fake::new("groups");
    let mut s = fake.app();
    s.hear(News::Inbox(fake.inbox()));
    assert_eq!((s.count(None), s.samples), (3, false));
    assert_eq!([4, 6, 7].map(|n| s.status[row(&s, n)]), [Status::Ready, Status::Decision, Status::New]);
    assert_eq!(s.repos(), ["SebastianV75/twoup", "acme/shop"]);
    assert_eq!(s.pr().github.unwrap().head_sha.len(), 40);
    assert_eq!([4, 6, 7].map(|n| facts(s.prs[row(&s, n)])), ["Checks pass. No captures.", "Checks are running. No captures.", "Checks fail. No captures."]);

    // An empty inbox is good news, not a reason to show samples.
    s.hear(News::Inbox(Inbox { login: "me".into(), ..Inbox::default() }));
    assert_eq!((s.count(None), s.samples), (0, false));
    // Reopened: back in the same place.
    let rows = s.prs.len();
    s.hear(News::Inbox(fake.inbox()));
    assert_eq!((s.count(None), s.prs.len()), (3, rows));
}

#[test]
fn only_what_is_green_is_ready() {
    let fake = Fake::new("green");
    let p = fake.inbox().pulls.remove(0);
    for (p, facts) in [
        (Pull { draft: true, ..p.clone() }, "Draft. Checks pass. No captures."),
        (Pull { ci: Ci::None, ..p.clone() }, "No checks. No captures."),
        (Pull { fits: Fits::Conflicts, ..p.clone() }, "Has conflicts. Checks pass. No captures."),
        (Pull { fits: Fits::Unknown, ..p.clone() }, "Checks pass. No captures."),
        (Pull { review: Review::Changes, ..p.clone() }, "Changes requested. Checks pass. No captures."),
        (Pull { review: Review::Needed, ..p.clone() }, "Needs a review. Checks pass. No captures."),
    ] {
        assert_eq!(self::facts(&p.dress(p.blank())), facts);
        assert_eq!(crate::standing(false, None, Some(&p)), Status::Decision, "{facts}");
    }
    // While GitHub works it out again, what it said about the same commit stands.
    let last = Inbox { pulls: vec![p.clone()], ..Inbox::default() };
    let mut i = Inbox { pulls: vec![Pull { fits: Fits::Unknown, ..p.clone() }, Pull { fits: Fits::Unknown, head_sha: "f00".into(), ..p }], ..Inbox::default() };
    settle(&mut i, Some(&last));
    assert_eq!([i.pulls[0].fits, i.pulls[1].fits], [Fits::Yes, Fits::Unknown]);
}

#[test]
fn a_pr_without_findings_is_told_in_facts() {
    let s = App::new();
    for p in s.prs.iter().filter(|p| p.findings.is_empty()) {
        assert_eq!(facts(p), if p.id == 322 { "Checks pass. No captures." } else { "Checks pass. Has captures." });
    }
    let mut rt = window(s, (1440.0, 900.0));
    assert!(!words(&mut rt).contains("Does what you asked"));
}

#[test]
fn a_real_pr_shows_its_code_and_offers_what_can_be_done() {
    let fake = Fake::new("page");
    let i = fake.inbox();
    for size in [(1440.0, 900.0), (960.0, 600.0)] {
        let mut s = fake.app();
        s.hear(News::Inbox(i.clone()));
        let at = row(&s, 7);
        s.open(at);
        let mut rt = window(s, size);
        assert!(rt.presented("code").is_none(), "the code waits to be asked for");
        press(&mut rt, "1");
        assert!(words(&mut rt).contains("Reading the code from GitHub"));
        rt.update(|s, _| {
            s.hear(read_pull(&fake, &i.pulls[2]));
        });
        let said = words(&mut rt);
        assert!(said.contains("Open on GitHub") && said.contains("Comments") && said.contains("Approve") && said.contains("Ask for a fix") && !said.contains("Reading the code"), "{said}");
        assert!(rt.presented("code").is_some());
        rt.update(move |s, _| s.open(at));
        press(&mut rt, "o");
        assert!(rt.state.problem.is_none());
        settled(&mut rt);
        let found = rt.a11y_audit_with(&rune::A11yAuditOptions::default().enable(rune::A11yAuditRule::DanglingControls));
        assert!(found.is_empty(), "{:?}", found.iter().map(|i| (&i.rule, &i.key, &i.detail)).collect::<Vec<_>>());
    }
}

/// Sends a story the way an agent does in a checkout of the repository of these tests.
pub fn send(fake: &Fake, repo: &str, pr: &str) {
    let args = ["--repo", repo, "--pr", pr, "--title", "From the agent", "--agent", "Ada", "--metric", "Load,900,300,ms"];
    crate::cli::add_from(&args.map(String::from), &fake.0, Some("SebastianV75/twoup"), &mut io::sink()).unwrap();
}

#[test]
fn evidence_joins_the_pr_it_is_about_whichever_comes_first() {
    for story_first in [true, false] {
        let fake = Fake::new(if story_first { "join-a" } else { "join-b" });
        send(&fake, "twoup", "4");
        let mut s = fake.app();
        let stories = |s: &mut App| s.receive(inbox::load_all(&fake.0));
        if story_first {
            stories(&mut s);
            s.hear(News::Inbox(fake.inbox()));
        } else {
            s.hear(News::Inbox(fake.inbox()));
            stories(&mut s);
        }
        assert_eq!(s.count(None), 3, "one row for both");
        let at = row(&s, 4);
        let p = s.prs[at];
        assert_eq!((p.repo, p.agent, s.status[at]), ("SebastianV75/twoup", "Ada", Status::New));
        assert_eq!(p.evidence.iter().map(Evidence::name).collect::<Vec<_>>(), ["Performance", "Code", "Checks", "Comments"]);
        assert_eq!(facts(p), "Checks pass. New measurements.");

        // It can't be merged yet, so approving is about the evidence and only tells the agent.
        let mut i = fake.inbox();
        i.pulls[0].draft = true;
        s.hear(News::Inbox(i));
        s.open(at);
        s.merge();
        assert_eq!(s.status[at], Status::Decision);
        assert_eq!(s.undo.as_ref().unwrap().said, "Approved #4 here, not on GitHub");
        s.undo();
        assert_eq!(s.status[at], Status::New);

        // It left the list, which alone doesn't say why: the story goes on by itself.
        let mut i = fake.inbox();
        i.pulls.remove(0);
        s.hear(News::Inbox(i.clone()));
        assert!(s.on_github(at).is_none() && s.status[at] == Status::New && s.pr().evidence.len() == 1);
        assert_eq!(s.group(at), Some(Group::Decide));

        // Merged there: there is nothing left to decide, and its evidence can still be read.
        let dir = inbox::folder(&fake.0, "twoup", 4);
        inbox::keep_there(&dir, &There { repo: "SebastianV75/twoup".into(), state: State::Merged, since: now() }).unwrap();
        s.hear(News::Inbox(i));
        assert!(s.group(at) == Some(Group::Waiting) && !s.decidable() && s.pr().evidence.len() == 1);
    }
}

#[test]
fn evidence_that_could_be_about_two_prs_joins_neither() {
    let fake = Fake::new("two");
    send(&fake, "twoup", "4");
    let mut i = fake.inbox();
    i.pulls.push(Pull { repo: "someone/twoup".into(), ..i.pulls[0].clone() });
    for story_first in [true, false] {
        let mut s = fake.app();
        if story_first {
            s.receive(inbox::load_all(&fake.0));
        }
        s.hear(News::Inbox(i.clone()));
        s.receive(inbox::load_all(&fake.0));
        assert_eq!(s.count(None), 5);
        assert!(s.stories.len() == 1 && (0..s.prs.len()).all(|at| s.story(at).is_none() || s.on_github(at).is_none()));
    }
}

#[test]
fn a_short_name_joins_nothing_when_one_of_two_is_taken() {
    let fake = Fake::new("taken");
    send(&fake, "SebastianV75/twoup", "4");
    let mut i = fake.inbox();
    i.pulls.push(Pull { repo: "someone/twoup".into(), ..i.pulls[0].clone() });
    let mut s = fake.app();
    s.hear(News::Inbox(i));
    s.receive(inbox::load_all(&fake.0));
    let at = row(&s, 4);
    assert!(s.story(at).is_some());
    send_from(&fake, None, "Load,900,300,ms");
    s.receive(inbox::load_all(&fake.0));
    assert_eq!((s.stories.len(), s.count(None)), (2, 5), "it could be about the other one");
}

/// The same, from a checkout of `owner`.
fn send_from(fake: &Fake, owner: Option<&str>, load: &str) {
    let args = ["--repo", "twoup", "--pr", "4", "--title", "From the agent", "--agent", "Ada", "--metric", load];
    crate::cli::add_from(&args.map(String::from), &fake.0, owner, &mut io::sink()).unwrap();
}

/// The recorded list, with #4 made from `from`.
fn from_fork(from: Option<&str>) -> String {
    let mut v: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
    v["data"]["mine"]["nodes"][0]["headRepository"] = from.map_or(Value::Null, |r| json!({ "nameWithOwner": r }));
    v.to_string()
}

#[test]
fn evidence_from_another_owner_stays_apart_and_from_a_fork_joins() {
    const HERE: &str = "SebastianV75/twoup";
    let cases = [
        // Sent from, made from, and whether they are the same.
        (Some("acme/twoup"), Some(HERE), false),
        (Some("acme/twoup"), Some("someone/twoup"), false),
        (Some("acme/twoup"), None, false),
        (Some(HERE), Some(HERE), true),
        (Some("sebastianv75/TWOUP"), Some(HERE), true),
        (Some("me/twoup"), Some("me/twoup"), true),
        (Some("Me/Twoup"), Some("me/twoup"), true),
        (Some(HERE), Some("me/twoup"), true),
        // From before Twoup wrote down where it was sent from: it may be of anyone's.
        (None, Some(HERE), false),
        (None, Some("me/twoup"), false),
        (None, None, false),
    ];
    for (n, (owner, from, joins)) in cases.into_iter().enumerate() {
        for story_first in [true, false] {
            let what = format!("{owner:?} {from:?} {story_first}");
            let fake = Fake::new(&format!("owner-{n}-{story_first}"));
            fake.set("inbox.json", &from_fork(from));
            send_from(&fake, owner, "Load,900,300,ms");
            let mut s = fake.app();
            if story_first {
                s.receive(inbox::load_all(&fake.0));
            }
            look(&fake, &mut s);
            s.receive(inbox::load_all(&fake.0));
            assert_eq!((s.count(None), s.story(row(&s, 4)).is_some()), (if joins { 3 } else { 4 }, joins), "{what}");

            // It leaves the list, which is when the window writes down whose it was.
            let mut left: Value = serde_json::from_str(&from_fork(from)).unwrap();
            left["data"]["mine"]["nodes"].as_array_mut().unwrap().remove(0);
            fake.set("inbox.json", &left.to_string());
            fake.set("states.json", r#"{"data":{"p0":{"pullRequest":{"state":"MERGED"}}}}"#);
            look(&fake, &mut s);
            let there = inbox::there(&inbox::folder(&fake.0, "twoup", 4)).map(|t| (t.repo, t.state));
            assert_eq!(there, joins.then(|| (HERE.to_owned(), State::Merged)), "{what}");
        }
    }
}

#[test]
fn with_two_of_that_name_evidence_joins_the_one_it_was_sent_from() {
    let fake = Fake::new("two-owned");
    send_from(&fake, Some("someone/twoup"), "Load,900,300,ms");
    let mut i = fake.inbox();
    i.pulls.push(Pull { repo: "someone/twoup".into(), from: Some("someone/twoup".into()), ..i.pulls[0].clone() });
    let mut s = opened(&fake);
    s.hear(News::Inbox(i));
    let with: Vec<_> = (0..s.prs.len()).filter(|&at| s.story(at).is_some()).map(|at| s.prs[at].repo).collect();
    assert_eq!((with, s.count(None)), (vec!["someone/twoup"], 4));
}

/// A checkout of `origin`, and of `upstream` if it is a fork.
fn checkout(fake: &Fake, origin: &str, upstream: Option<&str>) -> PathBuf {
    let at = fake.0.join("checkout").join(origin);
    fs::create_dir_all(&at).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&at).args(args).status().unwrap().success());
    git(&["init", "-q"]);
    for (name, repo) in [("origin", Some(origin)), ("upstream", upstream)] {
        if let Some(repo) = repo {
            git(&["remote", "add", name, &format!("https://github.com/{repo}.git")]);
        }
    }
    at
}

/// Sends evidence for #4 from the folder `at`, naming the repository only if `repo` does.
fn send_in(fake: &Fake, at: &Path, repo: Option<&str>) -> Result<String, String> {
    let named = repo.map(|r| format!("--repo={r}"));
    let args = named.into_iter().chain(["--pr=4", "--title=From the agent", "--metric=Load,900,300,ms"].map(String::from)).collect::<Vec<_>>();
    crate::cli::add_here(&args, &fake.0, at, &mut io::sink())
}

fn reply_in(fake: &Fake, at: &Path, repo: Option<&str>) -> Result<String, String> {
    let named = repo.map(|r| format!("--repo={r}"));
    let args = named.into_iter().chain(["--pr=4".to_owned()]).collect::<Vec<_>>();
    let mut out = Vec::new();
    crate::cli::reply_here(&args, &fake.0, at, &mut out, &mut io::sink()).map(|_| String::from_utf8(out).unwrap().trim_end().to_owned())
}

/// Keeps a list with #4 of each of these, made from the other repository named, and nothing else.
fn list_4(fake: &Fake, pulls: &[(&str, &str)]) -> Inbox {
    let i = fake.inbox();
    let pulls = pulls.iter().map(|&(repo, from)| Pull { repo: repo.into(), from: Some(from.into()), ..i.pulls[0].clone() }).collect();
    let i = Inbox { pulls, forks: true, read: now(), ..i };
    fs::create_dir_all(fake.0.join("github")).unwrap();
    keep(&fake.0.join("github"), "inbox.json", &i).unwrap();
    i
}

/// The repositories whose #4 shows evidence, once the window has that list.
fn joined(fake: &Fake, i: &Inbox) -> Vec<&'static str> {
    let mut s = opened(fake);
    s.hear(News::Inbox(i.clone()));
    (0..s.prs.len()).filter(|&at| s.on_github(at).is_some() && s.story(at).is_some()).map(|at| s.prs[at].repo).collect()
}

#[test]
fn evidence_from_inside_a_fork_never_joins_the_original() {
    let (mine, original) = ("me/app", "acme/app");
    for repo in [Some("app"), None] {
        // Both have a #4: it asks, and saves nothing until it is told.
        let fake = Fake::new(&format!("inside-both-{}", repo.is_some()));
        let at = checkout(&fake, mine, Some(original));
        let i = list_4(&fake, &[(original, original), (mine, mine)]);
        let e = send_in(&fake, &at, repo).unwrap_err();
        assert!(e.contains("--repo acme/app or --repo me/app"), "{e}");
        assert!(inbox::load_all(&fake.0).is_empty());
        send_in(&fake, &at, Some(mine)).unwrap();
        assert_eq!(joined(&fake, &i), [mine]);
        assert_eq!(reply_in(&fake, &at, repo).unwrap(), "waiting");

        // The list doesn't have the one of the fork yet: only that of the original, made by somebody else.
        let fake = Fake::new(&format!("inside-late-{}", repo.is_some()));
        let at = checkout(&fake, mine, Some(original));
        send_in(&fake, &at, repo).unwrap();
        let i = list_4(&fake, &[(original, "bob/app")]);
        assert!(joined(&fake, &i).is_empty());
        assert!(send_in(&fake, &at, repo).unwrap_err().contains("--repo acme/app"));
        assert_eq!(reply_in(&fake, &at, repo).unwrap(), "waiting");
        let i = list_4(&fake, &[(original, "bob/app"), (mine, mine)]);
        assert_eq!(joined(&fake, &i), [mine]);
    }
}

#[test]
fn a_list_with_only_the_one_of_the_fork_does_not_say_it_is_that_one() {
    let (mine, original) = ("me/app", "acme/app");
    for repo in [Some("app"), None] {
        // The one just opened in the original, from this fork, is not in the list yet.
        let fake = Fake::new(&format!("stale-{}", repo.is_some()));
        let at = checkout(&fake, mine, Some(original));
        let i = list_4(&fake, &[(mine, mine)]);
        assert!(send_in(&fake, &at, repo).is_err_and(|e| e.contains("--repo acme/app or --repo me/app")), "{repo:?}");
        assert!(joined(&fake, &i).is_empty());
        send_in(&fake, &at, Some(original)).unwrap();
        assert!(joined(&fake, &i).is_empty());
        assert_eq!(joined(&fake, &list_4(&fake, &[(mine, mine), (original, mine)])), [original]);

        // The same once the fork has evidence of its own, under either name: nothing is written over it.
        for (n, (first, listed)) in [(Some("app"), true), (Some(mine), true), (Some(mine), false)].into_iter().enumerate() {
            let what = format!("{repo:?} {first:?} {listed}");
            let fake = Fake::new(&format!("stale-own-{n}-{}", repo.is_some()));
            let at = checkout(&fake, mine, Some(original));
            send_in(&fake, &at, first).unwrap();
            if listed {
                list_4(&fake, &[(mine, mine)]);
            }
            let args = repo.map(|r| format!("--repo={r}")).into_iter().chain(["--pr=4".into(), "--metric=Load,900,1,ms".into()]).collect::<Vec<_>>();
            let done = crate::cli::add_here(&args, &fake.0, &at, &mut io::sink());
            assert!(done.is_err_and(|e| e.contains("--repo acme/app or --repo me/app")), "{what}");
            // Told that it is that one, it goes on.
            let args = ["--repo=me/app", "--pr=4", "--metric=Load,900,1,ms"].map(String::from);
            assert!(crate::cli::add_here(&args, &fake.0, &at, &mut io::sink()).unwrap().contains("revision 2"), "{what}");
        }
    }
}

#[test]
fn evidence_from_a_fork_still_joins_the_original_it_made_a_pull_request_in() {
    let (mine, original) = ("me/app", "acme/app");
    for repo in [Some("app"), None] {
        for listed_first in [true, false] {
            let what = format!("{repo:?} {listed_first}");
            let fake = Fake::new(&format!("outside-{}-{listed_first}", repo.is_some()));
            let at = checkout(&fake, mine, Some(original));
            if listed_first {
                list_4(&fake, &[(original, mine)]);
            }
            send_in(&fake, &at, repo).unwrap();
            let i = list_4(&fake, &[(original, mine)]);
            assert_eq!(joined(&fake, &i), [original], "{what}");
            // The same one goes on, also by its whole name.
            for (n, again) in [repo, Some(original)].into_iter().enumerate() {
                let load = format!("--metric=Load,900,{n},ms");
                let args = again.map(|r| format!("--repo={r}")).into_iter().chain(["--pr=4".into(), load]).collect::<Vec<_>>();
                let said = crate::cli::add_here(&args, &fake.0, &at, &mut io::sink()).unwrap();
                assert!(said.contains(&format!("revision {}", n + 2)), "{what}: {said}");
                assert_eq!(reply_in(&fake, &at, again).unwrap(), "waiting", "{what}");
            }
            // It left the list, and its answer is still found.
            let story = inbox::load_all(&fake.0).remove(0);
            let dir = inbox::folder(&fake.0, &story.repo, 4);
            inbox::keep_there(&dir, &There { repo: original.into(), state: State::Merged, since: now() }).unwrap();
            list_4(&fake, &[]);
            assert_eq!(reply_in(&fake, &at, repo).unwrap(), "merged", "{what}");
        }
    }
}

#[test]
fn a_short_name_is_refused_where_nothing_says_whose_it_is() {
    let fake = Fake::new("whose");
    let i = list_4(&fake, &[("beta/app", "beta/app")]);
    let outside = fake.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let other = checkout(&fake, "acme/other", None);
    for at in [&outside, &other] {
        let e = send_in(&fake, at, Some("app")).unwrap_err();
        assert!(e.contains("--repo OWNER/app"), "{e}");
        assert!(inbox::load_all(&fake.0).is_empty());
    }
    send_in(&fake, &other, Some("beta/app")).unwrap();
    assert_eq!(joined(&fake, &i), ["beta/app"]);
}

#[test]
fn saved_evidence_that_says_nobody_stays_apart_with_its_answer() {
    let fake = Fake::new("nobodys");
    crate::cli::add(&["--repo=app", "--pr=4", "--title=T", "--metric=Load,900,300,ms"].map(String::from), &fake.0).unwrap();
    let i = list_4(&fake, &[("beta/app", "beta/app")]);
    assert!(joined(&fake, &i).is_empty());
    let mut s = opened(&fake);
    s.hear(News::Inbox(i.clone()));
    let at = (0..s.prs.len()).find(|&at| s.story(at).is_some()).unwrap();
    assert_eq!((s.group(at), s.count(None)), (Some(Group::Decide), 2), "it can still be answered");
    s.open(at);
    write_request(&mut s, "Bigger");
    s.send();
    let here = checkout(&fake, "beta/app", None);
    assert_eq!(reply_in(&fake, &here, Some("app")).unwrap(), "changes\nBigger");
    // Sending again from a checkout says how to put it with its own.
    let args = ["--repo=app", "--pr=4", "--metric=Load,900,200,ms"].map(String::from);
    let said = crate::cli::add_here(&args, &fake.0, &here, &mut io::sink()).unwrap();
    assert!(said.contains("revision 2") && said.contains("--repo beta/app to put it"), "{said}");
    assert!(joined(&fake, &i).is_empty());
    send_in(&fake, &here, Some("beta/app")).unwrap();
    assert_eq!(joined(&fake, &i), ["beta/app"]);
    assert_eq!(inbox::load_all(&fake.0).len(), 2);
}

/// The list as an earlier version kept it, with what it can't say.
fn older(i: &Inbox) -> Inbox {
    let pulls = i.pulls.iter().map(|p| Pull { from: None, ..p.clone() }).collect();
    Inbox { pulls, forks: false, ..i.clone() }
}

/// The list with #4 made from the fork `me/twoup`.
fn from_me(fake: &Fake) -> Inbox {
    let mut i = fake.inbox();
    i.pulls[0].from = Some("me/twoup".into());
    i
}

fn write_request(s: &mut App, words: &str) {
    s.start_request();
    s.note = rune::TextEdit::new(words.to_owned());
}

#[test]
fn evidence_from_a_fork_joins_once_an_older_list_is_read_again() {
    // What the person does with it in between.
    for (n, act) in ["", "write", "write and leave", "ask"].into_iter().enumerate() {
        for story_first in [true, false] {
            let fake = Fake::new(&format!("older-list-{n}-{story_first}"));
            send_from(&fake, Some("me/twoup"), "Load,900,300,ms");
            let i = from_me(&fake);
            let mut s = fake.app();
            if story_first {
                s.receive(inbox::load_all(&fake.0));
            }
            s.hear(News::Inbox(older(&i)));
            s.receive(inbox::load_all(&fake.0));
            // One row, so there is one place to answer.
            let at = numbered(&s, 4);
            let rows = |s: &App| (PRS.len()..s.prs.len()).filter(|&at| s.prs[at].id == 4 && s.group(at).is_some()).collect::<Vec<_>>();
            let at = if s.story(at).is_some() { at } else { *rows(&s).last().unwrap() };
            assert_eq!((rows(&s), s.on_github(at).is_none()), (vec![at], true), "{act}");
            s.open(at);
            if !act.is_empty() {
                write_request(&mut s, "Bigger");
            }
            match act {
                "write and leave" => s.put_away(),
                "ask" => s.send(),
                _ => {}
            }
            s.waiting_open = true;
            for _ in 0..2 {
                s.hear(News::Inbox(i.clone()));
                assert_eq!((rows(&s), s.on_github(at).is_some(), s.story(at).is_some()), (vec![at], true, true), "{act}");
            }
            match act {
                "write" => assert!(s.composing && s.sel == at && s.note.text.to_string() == "Bigger"),
                "write and leave" => {
                    s.open(at);
                    s.start_request();
                    assert_eq!(s.note.text.to_string(), "Bigger");
                }
                "ask" => {
                    assert_eq!((s.status[at], s.asked[at].clone()), (Status::Agent, vec!["Bigger".to_owned()]));
                    let mut out = Vec::new();
                    crate::cli::hand_over_from(&["--repo", "twoup", "--pr", "4"].map(String::from), &fake.0, Some("me/twoup"), &mut out, &mut io::sink()).unwrap();
                    assert_eq!(String::from_utf8(out).unwrap().trim_end(), "changes\nBigger");
                }
                _ => {}
            }
        }
    }
}

#[test]
fn what_was_being_written_is_offered_again_once_the_evidence_joins() {
    let fake = Fake::new("older-draft");
    send_from(&fake, Some("me/twoup"), "Load,900,300,ms");
    let i = from_me(&fake);
    // Closed while it was apart, and opened with the new list.
    let mut s = opened(&fake);
    s.hear(News::Inbox(older(&i)));
    let at = numbered(&s, 4);
    s.open(at);
    write_request(&mut s, "Bigger");
    s.closing();
    let mut s = opened(&fake);
    s.hear(News::Inbox(i));
    s.open(row(&s, 4));
    s.start_request();
    assert_eq!(s.note.text.to_string(), "Bigger");
}

#[test]
fn an_older_list_takes_away_no_row_that_is_being_answered() {
    let fake = Fake::new("older-busy");
    let i = from_me(&fake);
    let mut s = fake.app();
    s.hear(News::Inbox(older(&i)));
    let at = row(&s, 4);
    s.open(at);
    write_request(&mut s, "Bigger");
    // The evidence comes from the fork while the person writes.
    send_from(&fake, Some("me/twoup"), "Load,900,300,ms");
    s.receive(inbox::load_all(&fake.0));
    s.hear(News::Inbox(i));
    assert!(s.on_github(at).is_some() && s.composing && s.sel == at && s.note.text.to_string() == "Bigger");
}

#[test]
fn evidence_that_stays_apart_hears_how_its_pull_request_ended() {
    let pr = |state: &str, closed: &str, from: &str| json!({ "state": state, "closedAt": closed, "headRepository": { "nameWithOwner": from } });
    let (late, early) = ("2099-01-01T00:00:00Z", "2016-01-01T00:00:00Z");
    let none = Value::Null;
    let cases = [
        // Asked by its old name, GitHub answers with the new one.
        ("renamed", json!({ "nameWithOwner": "new/twoup", "pullRequest": pr("MERGED", late, "x/y"), "parent": none }), Some(("new/twoup", State::Merged))),
        ("open", json!({ "nameWithOwner": "new/twoup", "pullRequest": { "state": "OPEN", "closedAt": none }, "parent": none }), Some(("new/twoup", State::Open))),
        ("fork", json!({ "nameWithOwner": "Me/twoup", "pullRequest": none, "parent": { "nameWithOwner": "acme/twoup", "pullRequest": pr("CLOSED", late, "me/twoup") } }), Some(("acme/twoup", State::Closed))),
        // Made from another fork, or there are two it could be.
        ("other-fork", json!({ "nameWithOwner": "me/twoup", "pullRequest": none, "parent": { "nameWithOwner": "acme/twoup", "pullRequest": pr("MERGED", late, "bob/twoup") } }), None),
        ("both", json!({ "nameWithOwner": "me/twoup", "pullRequest": pr("MERGED", late, "me/twoup"), "parent": { "nameWithOwner": "acme/twoup", "pullRequest": pr("MERGED", late, "me/twoup") } }), None),
        // It was over long before the evidence was sent.
        ("before", json!({ "nameWithOwner": "new/twoup", "pullRequest": pr("MERGED", early, "x/y"), "parent": none }), None),
        // It has another short name now, so it couldn't be found by the one it was sent with.
        ("other-name", json!({ "nameWithOwner": "new/other", "pullRequest": pr("MERGED", late, "x/y"), "parent": none }), None),
        ("gone", none, None),
    ];
    for (name, said, expected) in cases {
        for upgraded in [false, true] {
            let fake = Fake::new(&format!("ended-{name}-{upgraded}"));
            send_from(&fake, Some("me/twoup"), "Load,900,300,ms");
            if upgraded {
                fs::create_dir_all(fake.0.join("github")).unwrap();
                keep(&fake.0.join("github"), "inbox.json", &older(&from_me(&fake))).unwrap();
            }
            let mut left: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
            left["data"]["mine"]["nodes"].as_array_mut().unwrap().remove(0);
            fake.set("inbox.json", &left.to_string());
            fake.set("states.json", &json!({ "data": { "o0": said } }).to_string());
            let mut s = opened(&fake);
            look(&fake, &mut s);
            let there = inbox::there(&inbox::folder(&fake.0, "twoup", 4)).map(|t| (t.repo, t.state));
            assert_eq!(there, expected.map(|(r, s)| (r.to_owned(), s)), "{name} {upgraded}");
            let over = expected.is_some_and(|(_, s)| s != State::Open);
            assert_eq!(s.group(numbered(&s, 4)), Some(if over { Group::Waiting } else { Group::Decide }), "{name}");
            let word = match expected { Some((_, State::Merged)) => "merged", Some((_, State::Closed)) => "closed", _ => "waiting" };
            assert_eq!(crate::cli::reply(&["--repo", "twoup", "--pr", "4"].map(String::from), &fake.0).unwrap().1, word, "{name}");
        }
    }
}

/// Reads the list `times` in the same window, an hour apart. `between` runs after each, with how many there were.
fn read_times(fake: &Fake, times: usize, between: impl Fn(usize)) {
    let (look, looks) = channel();
    let (bin, read) = (fake.0.join("gh"), std::cell::Cell::new(0));
    watch_list(&fake.0.join("github"), || Some(Gh::at(bin.clone())), &looks, |news| {
        if matches!(news, News::Inbox(_)) {
            read.set(read.get() + 1);
            between(read.get());
            inbox::LATER.set(inbox::LATER.get() + 3600);
            look.send(Look::Again).unwrap();
        }
        read.get() < times
    });
}

#[test]
fn evidence_that_stays_apart_asks_github_again_only_when_something_changed() {
    let open = json!({ "state": "OPEN", "closedAt": null });
    let theirs = json!({ "nameWithOwner": "SebastianV75/twoup", "pullRequest": { "state": "OPEN", "closedAt": null, "headRepository": { "nameWithOwner": "bob/twoup" } } });
    let cases = [
        // Sent with the old remote of a transferred repository: GitHub answers with the new name, which is in the list.
        ("transferred", json!({ "nameWithOwner": "SebastianV75/twoup", "pullRequest": open, "parent": null })),
        // From somebody else's fork, renamed, or not there at all: nothing certain comes back.
        ("other-fork", json!({ "nameWithOwner": "old/twoup", "pullRequest": null, "parent": theirs })),
        ("other-name", json!({ "nameWithOwner": "old/other", "pullRequest": open, "parent": null })),
        ("gone", Value::Null),
    ];
    for (name, said) in cases {
        let fake = Fake::new(&format!("apart-asks-{name}"));
        send_from(&fake, Some("old/twoup"), "Load,900,300,ms");
        fake.set("states.json", &json!({ "data": { "o0": said, "p0": { "pullRequest": { "state": "OPEN" } } } }).to_string());
        read_times(&fake, 4, |_| {});
        let asked = || fake.calls().iter().filter(|c| c.contains("query states")).count();
        assert_eq!(asked(), 1, "{name}");
        // Its pull request is over, and leaves the list.
        let mut left: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
        left["data"]["mine"]["nodes"].as_array_mut().unwrap().remove(0);
        let over = json!({ "state": "MERGED", "closedAt": "2099-01-01T00:00:00Z" });
        fake.set("states.json", &json!({ "data": { "o0": { "nameWithOwner": "SebastianV75/twoup", "pullRequest": over, "parent": null }, "p0": { "pullRequest": over } } }).to_string());
        read_times(&fake, 4, |n| {
            if n == 2 {
                fake.set("inbox.json", &left.to_string());
            }
        });
        let there = inbox::there(&inbox::folder(&fake.0, "twoup", 4)).map(|t| t.state);
        assert_eq!(there, Some(State::Merged), "{name}");
    }
}

#[test]
fn evidence_under_an_old_name_asks_github_once_while_the_list_has_it_under_the_new_one() {
    let here = include_str!("fixtures/github/inbox.json");
    let says = |state: &str| {
        let pr = json!({ "state": state, "closedAt": null });
        json!({ "data": { "o0": { "nameWithOwner": "SebastianV75/twoup", "pullRequest": pr, "parent": null }, "p0": { "nameWithOwner": "SebastianV75/twoup", "pullRequest": pr } } }).to_string()
    };
    // Sent with the whole old name, or with the short one while the list still had the old name.
    for (name, repo, listed_before) in [("whole", "old/twoup", false), ("short", "twoup", true)] {
        let fake = Fake::new(&format!("apart-moved-{name}"));
        fake.set("states.json", &says("OPEN"));
        if listed_before {
            fake.set("inbox.json", &here.replace("SebastianV75/twoup", "old/twoup"));
        }
        let args = ["--repo", repo, "--pr", "4", "--title", "From the agent", "--agent", "Ada", "--metric", "Load,900,300,ms"];
        crate::cli::add_from(&args.map(String::from), &fake.0, Some("old/twoup"), &mut io::sink()).unwrap();
        let asked = || fake.calls().iter().filter(|c| c.contains("query states")).count();
        if listed_before {
            read_times(&fake, 1, |_| {});
            assert_eq!(asked(), 0, "{name}");
            fake.set("inbox.json", here);
        }
        read_times(&fake, 6, |_| {});
        assert_eq!(asked(), 1, "{name}");
        // Its pull request is over, and leaves the list.
        let mut left: Value = serde_json::from_str(here).unwrap();
        left["data"]["mine"]["nodes"].as_array_mut().unwrap().remove(0);
        fake.set("states.json", &says("MERGED"));
        read_times(&fake, 4, |n| {
            if n == 2 {
                fake.set("inbox.json", &left.to_string());
            }
        });
        assert_eq!(inbox::over(&fake.0, repo, 4).map(|t| t.state), Some(State::Merged), "{name}");
    }
}

#[test]
fn evidence_sent_with_a_whole_name_github_cannot_find_is_asked_about_once() {
    let none = |said: Value, kind: &str| json!({ "data": { "p0": said }, "errors": [{ "type": kind, "message": "Could not resolve", "path": ["p0", "pullRequest"] }] }).to_string();
    let no_pull = json!({ "nameWithOwner": "bob/twoup", "pullRequest": null });
    let cases = [
        // A fork named by hand when the pull request is in the original, a repository that isn't there, and an error.
        ("fork", "bob/twoup", none(no_pull.clone(), "NOT_FOUND"), 1),
        ("gone", "gone/twoup", none(Value::Null, "NOT_FOUND"), 1),
        ("broken", "bob/twoup", none(no_pull, "INTERNAL"), 6),
    ];
    for (name, repo, said, asks) in cases {
        let fake = Fake::new(&format!("apart-whole-{name}"));
        fake.set("states.json", &said);
        let args = ["--repo", repo, "--pr", "4", "--title", "From the agent", "--agent", "Ada", "--metric", "Load,900,300,ms"];
        crate::cli::add_from(&args.map(String::from), &fake.0, Some(repo), &mut io::sink()).unwrap();
        let asked = || fake.calls().iter().filter(|c| c.contains("query states")).count();
        read_times(&fake, 6, |_| {});
        assert_eq!(asked(), asks, "{name}");
        // It asks again once the list changes.
        let mut other: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
        other["data"]["mine"]["nodes"].as_array_mut().unwrap().remove(0);
        read_times(&fake, 2, |n| {
            if n == 1 {
                fake.set("inbox.json", &other.to_string());
            }
        });
        assert!(asked() > asks, "{name}");
    }
}

#[test]
fn evidence_that_stays_apart_is_asked_about_again_after_github_could_not_answer() {
    let over = json!({ "data": { "o0": { "nameWithOwner": "SebastianV75/twoup", "pullRequest": { "state": "MERGED", "closedAt": "2099-01-01T00:00:00Z" }, "parent": null } } });
    let wrong = "Something went wrong while executing your query.";
    let cases = [
        ("limited", json!({ "errors": [{ "type": "RATE_LIMITED", "message": "API rate limit exceeded" }] }), 2),
        ("broken", json!({ "data": { "o0": null }, "errors": [{ "message": wrong, "path": ["o0"] }] }), 2),
        ("part", json!({ "data": { "o0": { "nameWithOwner": "old/twoup", "pullRequest": null, "parent": null } }, "errors": [{ "message": wrong, "path": ["o0", "pullRequest"] }] }), 2),
        ("nothing", json!({ "data": null, "errors": [{ "message": wrong }] }), 2),
        // That it isn't there is an answer.
        ("not-found", json!({ "data": { "o0": null }, "errors": [{ "type": "NOT_FOUND", "message": "Could not resolve to a Repository.", "path": ["o0"] }] }), 1),
    ];
    for (name, said, asks) in cases {
        let fake = Fake::new(&format!("apart-error-{name}"));
        send_from(&fake, Some("old/twoup"), "Load,900,300,ms");
        let mut left: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
        left["data"]["mine"]["nodes"].as_array_mut().unwrap().remove(0);
        fake.set("inbox.json", &left.to_string());
        fake.set("states.json", &said.to_string());
        read_times(&fake, 8, |n| {
            if n == 1 {
                fake.set("states.json", &over.to_string());
            }
        });
        assert_eq!(fake.calls().iter().filter(|c| c.contains("query states")).count(), asks, "{name}");
        let there = inbox::there(&inbox::folder(&fake.0, "twoup", 4)).map(|t| t.state);
        let word = crate::cli::reply(&["--repo", "twoup", "--pr", "4"].map(String::from), &fake.0).unwrap().1;
        assert_eq!((there, word.as_str()), if asks == 2 { (Some(State::Merged), "merged") } else { (None, "waiting") }, "{name}");
    }
}

#[test]
fn a_pull_request_keeps_the_fork_it_came_from_after_that_is_deleted() {
    let fake = Fake::new("fork-gone");
    send_from(&fake, Some("me/twoup"), "Load,900,300,ms");
    fake.set("inbox.json", &from_fork(Some("me/twoup")));
    look(&fake, &mut opened(&fake));
    fake.set("inbox.json", &from_fork(None));
    look(&fake, &mut opened(&fake));
    let mut s = opened(&fake);
    look(&fake, &mut s);
    assert!(s.story(row(&s, 4)).is_some());
}

#[test]
fn a_short_name_that_comes_back_from_another_owner_leaves_the_row_it_had() {
    for between in [true, false] {
        let fake = Fake::new(&format!("comes-back-{between}"));
        send_from(&fake, Some("SebastianV75/twoup"), "Load,900,300,ms");
        let mut s = opened(&fake);
        s.hear(News::Inbox(fake.inbox()));
        assert!(s.story(row(&s, 4)).is_some());
        fs::remove_dir_all(inbox::folder(&fake.0, "twoup", 4)).unwrap();
        if between {
            s.receive(inbox::load_all(&fake.0));
        }
        send_from(&fake, Some("acme/twoup"), "Load,8,3,ms");
        s.receive(inbox::load_all(&fake.0));
        assert_eq!((s.story(row(&s, 4)).is_none(), s.count(None)), (true, 4), "{between}");
    }
}

#[test]
fn an_answer_goes_to_the_story_that_is_shown() {
    let fake = Fake::new("answer");
    let mut s = fake.app();
    s.hear(News::Inbox(fake.inbox()));
    send(&fake, "SebastianV75/twoup", "4");
    let mut now = inbox::load_all(&fake.0);
    s.receive(now.clone());
    s.receive(Vec::new());
    (now[0].repo, now[0].owner) = ("twoup".into(), Some("SebastianV75/twoup".into()));
    s.receive(now);
    let at = row(&s, 4);
    assert_eq!((s.stories.len(), s.story(at).unwrap().repo.as_str()), (2, "twoup"));
    let mut i = fake.inbox();
    i.pulls[0].draft = true;
    s.hear(News::Inbox(i));
    s.open(at);
    // The folder of that name is the one it writes to.
    fs::create_dir_all(inbox::folder(&fake.0, "twoup", 4)).unwrap();
    s.story(at).unwrap().save(&fake.0).unwrap();
    s.merge();
    assert_eq!(s.problem, None);
    assert!(s.story(at).unwrap().decision(&fake.0).is_some());
    assert!(inbox::load_all(&fake.0).iter().find(|t| t.repo != "twoup").unwrap().decision(&fake.0).is_none());
}

#[test]
fn what_is_kept_is_only_for_who_read_it() {
    // A file where the folder should be: nothing is written.
    let fake = Fake::new("private");
    fake.set("github", "");
    assert!(private(&fake.0.join("github")).is_err());

    let p = |repo: &str| Pull { repo: repo.into(), ..fake.inbox().pulls.remove(0) }.file(&fake.0);
    assert_ne!(p("acme/ui.kit"), p("acme/ui_kit"));
    assert!(p("acme/ui.kit").ends_with("acme,ui.kit-4.json"));

    // Someone else signed in.
    let fake = Fake::new("account");
    let bin = fake.0.join("gh");
    let dir = fake.0.join("github");
    let i = fake.inbox();
    private(&dir).unwrap();
    keep(&dir, "inbox.json", &Inbox { login: "octocat".into(), read: 0, ..i.clone() }).unwrap();
    let theirs = i.pulls[0].file(&dir);
    fs::write(&theirs, "{}").unwrap();
    let line = watch(&fake.0, move || Some(Gh::at(bin.clone())), Arc::new(|| {}));
    next(&line.news);
    next(&line.news);
    assert!(!theirs.exists());
}

#[test]
fn a_moved_base_leaves_open_whether_it_fits() {
    let fake = Fake::new("base");
    let old = fake.inbox();
    let mut new = old.clone();
    new.pulls[0].fits = Fits::Unknown;
    let mut moved = new.clone();
    settle(&mut new, Some(&old));
    assert_eq!(new.pulls[0].fits, old.pulls[0].fits);
    moved.pulls[0].base_sha = "abc".into();
    settle(&mut moved, Some(&old));
    assert_eq!(moved.pulls[0].fits, Fits::Unknown);
}

#[test]
fn news_never_moves_what_is_being_read() {
    let fake = Fake::new("still");
    let mut s = fake.app();
    s.hear(News::Inbox(fake.inbox()));
    let at = row(&s, 6);
    s.open(at);
    let mut i = fake.inbox();
    i.pulls[1].head_sha = "abc".into();
    i.pulls.insert(0, Pull { number: 9, ..i.pulls[0].clone() });
    s.hear(News::Inbox(i.clone()));
    assert_eq!((s.sel, s.count(None), s.news.as_deref()), (at, 4, Some("New commits on #6")));
    i.pulls.remove(2);
    s.hear(News::Inbox(i));
    assert!(s.sel != at && s.news.as_deref() == Some("#6 left your GitHub list"));
}

#[test]
fn dates_and_odd_files_are_read_right() {
    assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(seconds("2024-02-29T12:30:05Z"), Some(1_709_209_805));
    assert_eq!(seconds("2026-12-22T04:09:35Z"), Some(1_797_912_575));
    assert_eq!((seconds("soon"), seconds("2024-13-01T00:00:00Z")), (None, None));
    let raw = |name: &str, status: &str, patch: Option<&str>| RawFile { filename: name.into(), previous_filename: None, status: status.into(), patch: patch.map(Into::into), contents_url: String::new() };
    let f = file(&raw("a b/ü.ts", "added", Some("@@ -0,0 +1,2 @@\n+--- a/x\n+two")));
    assert_eq!((f.old_path.as_deref(), f.new_path.as_deref(), f.additions()), (None, Some("a b/ü.ts"), 2));
    // A picture has no lines to show.
    let f = file(&raw("logo.png", "removed", None));
    assert_eq!((f.old_path.as_deref(), f.new_path.as_deref(), f.hunks.len()), (Some("logo.png"), None, 0));
    let f = file(&RawFile { previous_filename: Some("old.rs".into()), ..raw("new.rs", "renamed", None) });
    assert_eq!((f.old_path.as_deref(), f.new_path.as_deref(), f.status), (Some("old.rs"), Some("new.rs"), FileStatus::Renamed));
}

/// The list of the recorded answer, with one PR as `change` leaves it, open.
fn with(fake: &Fake, number: u32, change: impl Fn(&mut Pull)) -> (App, Inbox) {
    let mut i = fake.inbox();
    change(i.pulls.iter_mut().find(|p| p.number == number).unwrap());
    let mut s = fake.app();
    s.hear(News::Inbox(i.clone()));
    let at = row(&s, number);
    s.open(at);
    (s, i)
}

#[test]
fn each_state_has_its_group_its_reason_and_one_step() {
    let fake = Fake::new("states");
    type Case = (fn(&mut Pull), Group, Tone, &'static str, (Step, Option<Step>));
    let cases: [Case; 8] = [
        (|_| (), Group::Decide, Tone::Good, "Checks pass.", (Step::Merge, Some(Step::Request))),
        (|p| p.ci = Ci::Running, Group::Waiting, Tone::Waiting, "Checks are running.", (Step::Merge, Some(Step::Request))),
        (|p| p.ci = Ci::Fail, Group::Decide, Tone::Problem, "Checks fail.", (Step::Fix, Some(Step::Merge))),
        (|p| p.fits = Fits::Conflicts, Group::Decide, Tone::Problem, "Has conflicts.", (Step::Fix, Some(Step::Open))),
        // A conflict doesn't go away when the checks end.
        (|p| (p.fits, p.ci) = (Fits::Conflicts, Ci::Running), Group::Decide, Tone::Problem, "Has conflicts.", (Step::Fix, Some(Step::Open))),
        (|p| (p.draft, p.ci) = (true, Ci::Fail), Group::Waiting, Tone::Waiting, "Draft.", (Step::Fix, Some(Step::Open))),
        (|p| p.review = Review::Changes, Group::Decide, Tone::Problem, "Changes requested.", (Step::Fix, Some(Step::Merge))),
        (|p| p.mine = false, Group::Decide, Tone::Plain, "Checks pass.", (Step::Approve, Some(Step::Request))),
    ];
    for (change, group, tone, why, steps) in cases {
        let (s, _) = with(&fake, 4, change);
        assert_eq!((s.group(s.sel), s.tone(s.sel), s.steps()), (Some(group), tone, steps), "{why}");
        assert!(facts(s.pr()).starts_with(why), "{} {why}", facts(s.pr()));
        let mut rt = window(s, (1440.0, 900.0));
        let said = words(&mut rt);
        assert!(said.contains(why) && said.contains("No captures.") && !said.contains("Does what you asked"));
        let first = match steps.0 {
            Step::Fix => "Ask for a fix",
            Step::Merge => "Merge",
            _ => "Approve",
        };
        assert!(said.contains(first) && said.contains("Open on GitHub"), "{first} {why}");
        assert_eq!(rt.presented("later").is_some(), group == Group::Decide);
    }
}

#[test]
fn what_waits_is_folded_and_one_key_away() {
    let fake = Fake::new("fold");
    let mut s = fake.app();
    s.hear(News::Inbox(fake.inbox()));
    let mut rt = window(s, (1440.0, 900.0));
    let key = |s: &App, n| format!("pr-{}", s.prs[row(s, n)].key());
    let running = key(&rt.state, 6);
    assert_eq!((rt.state.count(Some(Group::Decide)), rt.state.count(Some(Group::Waiting))), (2, 1));
    assert!(rt.presented(running.as_str()).is_none() && rt.presented("waiting").is_some());
    press(&mut rt, "w");
    assert!(rt.presented(running.as_str()).is_some());
    for _ in 0..3 {
        press(&mut rt, "j");
    }
    assert_eq!(rt.state.pr().id, 6);
    press(&mut rt, "w");
    assert!(rt.state.pr().id != 6 && rt.state.listed() && rt.presented(running.as_str()).is_none());
}

#[test]
fn a_new_push_brings_a_pr_back_and_says_what_changed() {
    let fake = Fake::new("since");
    let (s, mut i) = with(&fake, 4, |_| ());
    let at = s.sel;
    let mut rt = window(s, (1440.0, 900.0));
    settled(&mut rt);
    assert!(rt.state.known.contains_key(&rt.state.prs[at].key()), "a second in front of someone is a look");

    // It changes while another one is open, which stays.
    let other = row(&rt.state, 7);
    rt.update(move |s, _| s.open(other));
    settled(&mut rt);
    (i.pulls[0].head_sha, i.pulls[0].ci) = ("abc1".into(), Ci::Fail);
    let now = i.clone();
    rt.update(move |s, _| {
        s.hear(News::Inbox(now.clone()));
    });
    assert_eq!((rt.state.sel, rt.state.since(at)), (other, vec!["New commits".to_owned(), "Checks fail now".into()]));
    assert!(words(&mut rt).contains("New commits. Checks fail."));
    rt.update(move |s, _| s.open(at));
    settled(&mut rt);
    settled(&mut rt);
    assert!(words(&mut rt).contains("Since you last looked: New commits. Checks fail now."), "it stays while it is read");
    rt.update(move |s, _| s.open(other));
    assert!(rt.state.since(at).is_empty());

    // Its checks run again while it is open: it waits now, and stays where it is until it is left.
    rt.update(move |s, _| s.open(at));
    i.pulls[0].ci = Ci::Running;
    rt.update(move |s, _| {
        s.hear(News::Inbox(i.clone()));
    });
    settled(&mut rt);
    assert_eq!((rt.state.sel, rt.state.group(at), rt.state.listed()), (at, Some(Group::Waiting), true));
    rt.update(move |s, _| s.open(other));
    assert!(!rt.state.visible().contains(&at));
}

#[test]
fn a_fix_is_asked_for_here_and_a_push_answers_it() {
    let fake = Fake::new("fix");
    let (mut s, mut i) = with(&fake, 4, |p| (p.fits, p.ci) = (Fits::Conflicts, Ci::Fail));
    let at = s.sel;
    s.github.details.entry(at).or_default().checked = i.pulls[0].head_sha.clone();
    s.github.details.get_mut(&at).unwrap().checks = vec![Check { name: "lint".into(), passed: Some(false), url: None }, Check { name: "test".into(), passed: Some(true), url: None }];
    let reply = |repo: &str| crate::cli::reply(&["--repo", repo, "--pr", "4"].map(String::from), &fake.0);
    assert!(reply("twoup").is_err());
    let mut rt = window(s, (1440.0, 900.0));
    assert!(words(&mut rt).contains("Checks fail: lint. Has conflicts."));
    press(&mut rt, "r");
    assert_eq!(rt.state.note.text.to_string(), "Resolve the conflicts with the base branch. Fix the failing checks: lint.");
    assert!(words(&mut rt).contains("not on GitHub"));
    let mut send = KeyEvent::from(Key::Enter);
    (send.mods.cmd, send.mods.ctrl) = (true, true);
    rt.key(send);
    settled(&mut rt);
    assert_eq!((rt.state.status[at], rt.state.group(at)), (Status::Agent, Some(Group::Waiting)));
    assert!(rt.state.sel != at && rt.state.undo.as_ref().unwrap().said.ends_with("not on GitHub"));
    let said = "changes\nResolve the conflicts with the base branch. Fix the failing checks: lint.";
    for repo in ["twoup", "SebastianV75/twoup"] {
        assert_eq!(reply(repo).unwrap(), (0, said.into()));
    }
    assert!(reply("someone/twoup").is_err());

    // Opening the app again remembers it, and it can be taken back.
    let start = |i: &Inbox| {
        let mut s = fake.app();
        s.hear(News::Inbox(i.clone()));
        s
    };
    let mut again = start(&i);
    let at = row(&again, 4);
    assert_eq!((again.status[at], again.asked[at].len()), (Status::Agent, 1));
    again.open(at);
    assert_eq!(again.steps(), (Step::Copy, None));
    // The agent reads it, and then a push may have done it.
    assert_eq!(hand_4(&fake), (0, said.into()));
    i.pulls[0].head_sha = "abc1".into();
    again.hear(News::Inbox(i.clone()));
    assert_eq!((again.group(at), again.asked[at].len()), (Some(Group::Decide), 0));
    i.pulls[0].head_sha = fake.inbox().pulls[0].head_sha.clone();
    again.hear(News::Inbox(i.clone()));
    assert_eq!(again.status[at], Status::Agent);
    again.decide_again();
    assert_eq!((again.group(at), again.sel), (Some(Group::Decide), at));
    assert!(reply("twoup").is_err());
}

#[test]
fn postponing_lasts_a_day_or_until_there_is_something_new() {
    let fake = Fake::new("later");
    let (mut s, mut i) = with(&fake, 4, |_| ());
    s.prefs = Some(fake.0.clone());
    let at = s.sel;
    let mut rt = window(s, (1440.0, 900.0));
    press(&mut rt, "h");
    assert!(rt.state.sel != at && !rt.state.visible().contains(&at));
    press(&mut rt, "z");
    assert_eq!((rt.state.sel, rt.state.group(at)), (at, Some(Group::Decide)));
    press(&mut rt, "h");
    press(&mut rt, "w");
    assert!(words(&mut rt).contains("Postponed, back in 2"), "it can be seen");
    rt.update(move |s, _| s.open(at));
    settled(&mut rt);
    assert!(words(&mut rt).contains("Bring it back"));
    press(&mut rt, "h");
    assert_eq!((rt.state.sel, rt.state.group(at)), (at, Some(Group::Decide)));
    press(&mut rt, "h");

    // Remembered, until the day is over or somebody pushes.
    let start = |i: &Inbox| {
        let mut s = fake.app();
        s.known = inbox::seen(&fake.0);
        s.hear(News::Inbox(i.clone()));
        s
    };
    let s = start(&i);
    assert_eq!(s.group(row(&s, 4)), Some(Group::Waiting));
    inbox::LATER.set(flow::LATER + 60);
    let s = start(&i);
    assert_eq!(s.group(row(&s, 4)), Some(Group::Decide));
    rt.advance_wall_time(Duration::from_secs(flow::LATER + 60));
    settled(&mut rt);
    assert_eq!(rt.state.group(at), Some(Group::Decide), "it comes back by itself");
    inbox::LATER.set(0);
    i.pulls[0].head_sha = "abc1".into();
    let s = start(&i);
    assert_eq!(s.group(row(&s, 4)), Some(Group::Decide));
}

#[test]
fn an_empty_inbox_and_no_network_are_calm_and_clear() {
    let fake = Fake::new("calm");
    let mut s = fake.app();
    s.hear(News::Inbox(Inbox { login: "me".into(), read: inbox::now(), ..Inbox::default() }));
    s.hear(News::Trouble(Trouble::Offline));
    let mut rt = window(s, (960.0, 600.0));
    let said = words(&mut rt);
    assert!(said.contains("Nothing to decide") && said.contains("Can't reach GitHub. Read just now") && !said.contains("Sample data"));
    for k in ["j", "a", "m", "r", "h", "o", "w", "1", "n"] {
        press(&mut rt, k);
    }
    assert!(!rt.state.composing && rt.state.undo.is_none() && rt.state.problem.is_none());
}

#[test]
fn a_warning_about_security_is_never_behind_a_tab() {
    for (who, line, yes) in [
        ("socket-security", "Alert: a new install script", true),
        ("octocat", "Security: the token ends up in the log", true),
        ("dependabot", "Fixes CVE-2026-1234", true),
        ("snyk-bot", "No issues found", false),
        ("coderabbitai", "No security problems found", false),
        ("octocat", "Looks good", false),
        ("snyk-bot", "Found 10 vulnerabilities", true),
        ("octocat", "20 security issues found", true),
        ("octocat", "0 vulnerabilities, 0 security issues", false),
        ("snyk-bot", "No new security vulnerabilities", false),
        ("snyk-bot", "No issues with style, but a critical CVE-2026-1 here", true),
        ("octocat", "No issues in style - critical CVE-2026-1", true),
        ("octocat", "No security issues in npm and a vulnerability in pip", true),
        ("snyk-bot", "No issues in npm; 3 critical issues in pip", true),
        ("gitguardian", "No secrets in history, but 2 hardcoded passwords here", true),
        ("octocat", "No security check on this endpoint", true),
        ("octocat", "Security scan: no issues found", false),
        ("semgrep-app", "Vulnerability scan: 0 vulnerabilities", false),
        ("snyk-bot", "\u{130} \u{1f512} \u{2014}", true),
        ("snyk-bot", "", false),
        ("octocat", "No security review yet. This leaks a token: CVE-2026-1", true),
    ] {
        assert_eq!(alarm(who, line), yes, "{who}: {line}");
    }
    let fake = Fake::new("alarm");
    let (mut s, _) = with(&fake, 4, |_| ());
    let note = |who: &str, said: &str, alarm| Note { who: who.into(), said: said.into(), place: String::new(), alarm, at: 0 };
    s.github.details.entry(s.sel).or_default().notes = vec![note("octocat", "Nice", false), note("octocat", "Security: it logs the token", true)];
    let mut rt = window(s, (960.0, 600.0));
    let said = words(&mut rt);
    assert!(rt.state.evidence().name() == "Code" && said.contains("it logs the token") && !said.contains("Nice"));
    press(&mut rt, "2");
    assert!(words(&mut rt).contains("Nice"));
    let found = rt.a11y_audit_with(&rune::A11yAuditOptions::default().enable(rune::A11yAuditRule::DanglingControls));
    assert!(found.is_empty(), "{:?}", found.iter().map(|i| (&i.rule, &i.key, &i.detail)).collect::<Vec<_>>());
}

fn tempfile(f: &Fake) -> File {
    File::options().create(true).truncate(false).read(true).write(true).open(f.0.join("outbox.lock")).unwrap()
}

#[test]
fn a_script_just_written_starts_while_other_tests_start_programs() {
    let f = Fake::new("starts");
    let over = std::sync::atomic::AtomicBool::new(false);
    thread::scope(|t| {
        for _ in 0..8 {
            t.spawn(|| {
                while !over.load(std::sync::atomic::Ordering::Relaxed) {
                    Command::new("true").status().unwrap();
                }
            });
        }
        // A long one takes longer to write, so more programs start meanwhile.
        let script = format!("#!/bin/sh\nexit\n#{}\n", "x".repeat(100_000));
        // Every one is tried before saying which failed, or the others would never end.
        let started: Vec<_> = (0..200)
            .map(|i| {
                let bin = f.0.join(format!("script-{i}"));
                write_program(&bin, &script);
                Command::new(&bin).status().map(|s| s.success()).map_err(|e| e.to_string())
            })
            .collect();
        over.store(true, std::sync::atomic::Ordering::Relaxed);
        let bad: Vec<_> = started.iter().filter(|s| **s != Ok(true)).collect();
        assert!(bad.is_empty(), "{} of 200: {:?}", bad.len(), bad[0]);
    });
}

/// If Twoup is killed while it sends, `gh` goes on alone.
#[test]
fn what_is_still_being_sent_keeps_the_next_one_waiting() {
    let f = Fake::new("holds");
    let bin = f.0.join("orphan");
    // What it leaves behind has nothing of Twoup's but where errors go.
    write_program(&bin, "#!/bin/sh\ncat >/dev/null\nsleep 1 >/dev/null </dev/null &\necho 'gh: no (HTTP 403)' >&2\nprintf 'HTTP/2.0 403 No\\r\\n\\r\\n{\"message\":\"No.\"}'\nexit 1\n");
    let p = f.inbox().pulls.remove(0);
    let hold = tempfile(&f);
    hold.lock().unwrap();
    assert!(matches!(Gh { bin }.review(&p, "COMMENT", "x", &hold), Err(Trouble::Refused(403, _))));
    drop(hold);
    let next = tempfile(&f);
    assert!(matches!(next.try_lock(), Err(fs::TryLockError::WouldBlock)));
    next.lock().unwrap();
    assert_eq!(next.metadata().unwrap().len(), 0, "what gh said stays nowhere");
}

#[test]
fn a_gh_that_stops_reading_does_not_hold_up_the_rest() {
    let f = Fake::new("deaf");
    let bin = f.0.join("deaf");
    write_program(&bin, "#!/bin/sh\nexec sleep 60\n");
    let gh = Gh { bin };
    let p = f.inbox().pulls.remove(0);
    let hold = tempfile(&f);
    let start = std::time::Instant::now();
    assert_eq!(gh.review(&p, "COMMENT", &"x".repeat(1 << 20), &hold), Err(Trouble::Offline));
    assert!(start.elapsed() < LIMIT * 3);
}

/// Your PR 4, with evidence from an agent that was approved.
fn approved_here(fake: &Fake) -> (App, Inbox, usize) {
    crate::cli::add_from(&["--repo", "twoup", "--pr", "4", "--title", "T", "--ask", "A", "--agent", "G", "--metric", "Load,2,1,ms"].map(String::from), &fake.0, Some("SebastianV75/twoup"), &mut io::sink()).unwrap();
    let mut s = fake.app();
    // A draft can't be merged, so yes is only about the evidence.
    let mut i = fake.inbox();
    i.pulls[0].draft = true;
    s.receive(inbox::load_all(&fake.0));
    s.hear(News::Inbox(i.clone()));
    let at = row(&s, 4);
    s.open(at);
    s.merge();
    s.open(at);
    assert_eq!(s.status[at], Status::Decision);
    (s, i, at)
}

#[test]
fn undo_gives_back_the_answer_there_was() {
    let fake = Fake::new("was");
    let (mut s, mut i, at) = approved_here(&fake);
    let reply = || crate::cli::reply(&["--repo", "twoup", "--pr", "4"].map(String::from), &fake.0).unwrap().1;
    s.start_request();
    s.note = rune::TextEdit::new("Again".to_owned());
    s.send();
    assert_eq!(reply(), "changes\nAgain");
    s.undo();
    assert_eq!((reply().as_str(), s.status[at], s.asked[at].len()), ("approved", Status::Decision, 0));

    // A push ends what was put off, and there is nothing left to undo.
    i.pulls[0].draft = false;
    s.hear(News::Inbox(i.clone()));
    s.postpone();
    assert!(s.undo.is_some());
    (i.pulls[0].head_sha, i.pulls[0].ci) = ("abc1".into(), Ci::Running);
    s.hear(News::Inbox(i));
    assert!(s.undo.is_none() && s.later.is_empty());
    s.undo();
    assert_eq!((reply().as_str(), s.status[at]), ("approved", Status::Decision));
}

#[test]
fn undo_never_brings_back_one_that_was_closed() {
    for put_off in [false, true] {
        let fake = Fake::new(if put_off { "closed-later" } else { "closed" });
        let (mut s, mut i) = with(&fake, 4, |p| p.fits = Fits::Conflicts);
        let at = s.sel;
        if put_off {
            s.postpone();
        } else {
            s.start_request();
            s.send();
        }
        assert!(s.undo.is_some());
        i.pulls.retain(|p| p.number != 4);
        s.hear(News::Inbox(i));
        s.undo();
        assert!(s.undo.is_none() && s.status[at] == Status::Merged && !s.visible().contains(&at) && s.listed());
    }
}

#[test]
fn a_request_can_be_waited_for_and_ends_with_a_push() {
    let fake = Fake::new("ends");
    let (mut s, mut i) = with(&fake, 4, |p| p.fits = Fits::Conflicts);
    let list = |i: &Inbox| {
        std::fs::create_dir_all(fake.0.join("github")).unwrap();
        inbox::keep(&fake.0.join("github"), "inbox.json", i).unwrap();
    };
    let reply = |pr: &str| crate::cli::reply(&["--repo", "twoup", "--pr", pr].map(String::from), &fake.0);
    list(&i);
    assert_eq!(reply("4").unwrap().0, 2, "nobody asked yet");
    assert!(reply("999").is_err());
    let at = s.sel;
    s.start_request();
    s.note = rune::TextEdit::new("My words".to_owned());
    s.send();
    assert_eq!(reply("4").unwrap().1, "changes\nMy words");
    // Another repository with the same short name takes nothing from it.
    let mut two = i.clone();
    two.pulls.insert(0, Pull { repo: "other/twoup".into(), head_sha: "abc2".into(), ..i.pulls.iter().find(|p| p.number == 4).unwrap().clone() });
    list(&two);
    assert_eq!(reply("4").unwrap().1, "changes\nMy words");
    list(&i);
    s.open(at);
    s.decide_again();
    s.start_request();
    assert_eq!(s.note.text.to_string(), "My words");
    s.send();
    assert_eq!(hand_4(&fake).1, "changes\nMy words");
    i.pulls[0].head_sha = "abc1".into();
    list(&i);
    assert_eq!(reply("4").unwrap(), (2, "waiting".into()));
    i.pulls.retain(|p| p.number != 4);
    list(&i);
    assert!(reply("4").unwrap().0 == 2);
}

#[test]
fn two_windows_keep_what_each_other_saw() {
    let fake = Fake::new("two");
    let window = || {
        let (mut s, _) = with(&fake, 4, |_| ());
        s.prefs = Some(fake.0.clone());
        s
    };
    let (mut a, mut b) = (window(), window());
    a.postpone();
    let other = row(&b, 7);
    b.open(other);
    b.postpone();
    let kept = inbox::seen(&fake.0);
    assert_eq!(kept.values().filter(|s| s.later.is_some()).count(), 2);
}

#[test]
fn a_pull_request_without_captures_opens_what_tells_the_most() {
    let fake = Fake::new("start");
    let open = |s: &App| (!s.shut).then(|| s.evidence().name());
    let (mut s, mut i) = with(&fake, 4, |p| p.ci = Ci::Fail);
    assert_eq!(open(&s), Some("Checks"));
    let mut rt = window(s, (960.0, 600.0));
    // Before the names of the checks are here, it says so.
    assert!(words(&mut rt).contains("Reading the checks from GitHub"));
    let found = rt.a11y_audit_with(&rune::A11yAuditOptions::default().enable(rune::A11yAuditRule::DanglingControls));
    assert!(found.is_empty(), "{:?}", found.iter().map(|i| (&i.rule, &i.key, &i.detail)).collect::<Vec<_>>());

    // What the person closed or chose stays when GitHub is read again.
    let again = |rt: &mut Rt, i: &mut Inbox| {
        let p = i.pulls.iter_mut().find(|p| p.number == 4).unwrap();
        p.updated += 1;
        rt.update(|s, _| {
            s.hear(News::Inbox(i.clone()));
        });
    };
    press(&mut rt, "2");
    assert_eq!(open(&rt.state), None);
    again(&mut rt, &mut i);
    assert_eq!(open(&rt.state), None);
    press(&mut rt, "1");
    again(&mut rt, &mut i);
    assert_eq!(open(&rt.state), Some("Code"));

    (s, _) = with(&fake, 4, |p| p.ci = Ci::Pass);
    assert_eq!(open(&s), Some("Code"));
}

#[test]
fn a_closed_panel_survives_when_there_is_less_evidence() {
    let fake = Fake::new("shrink");
    let args = ["--repo", "acme/shop", "--pr", "7", "--title", "T", "--ask", "A", "--agent", "G", "--metric", "Load,2,1,ms"].map(String::from);
    crate::cli::add(&args, &fake.0).unwrap();
    for (kind, story_goes) in [(1, false), (2, false), (3, false), (3, true)] {
        let mut s = fake.app();
        s.receive(inbox::load_all(&fake.0));
        let mut i = fake.inbox();
        s.hear(News::Inbox(i.clone()));
        let at = row(&s, 7);
        s.open(at);
        s.flip_tab(kind);
        s.flip_tab(kind);
        assert!(s.shut);
        if story_goes {
            s.receive(Vec::new());
        } else {
            i.pulls.retain(|p| p.number != 7);
            s.hear(News::Inbox(i));
        }
        s.evidence();
        let _ = window(s, (960.0, 600.0));
    }
}

#[test]
fn failing_checks_keep_their_tab_when_closed_early() {
    let fake = Fake::new("early");
    let (s, _) = with(&fake, 4, |p| p.ci = Ci::Fail);
    let mut rt = window(s, (960.0, 600.0));
    press(&mut rt, "2");
    assert!(rt.state.shut);
    press(&mut rt, "2");
    assert_eq!((rt.state.shut, rt.state.evidence().name()), (false, "Checks"));
}

#[test]
fn long_words_never_push_the_evidence_out() {
    let fake = Fake::new("long");
    let (s, _) = with(&fake, 4, |p| {
        p.body = "A long story about what this does. ".repeat(50);
        p.base = "release/".to_owned() + &"very-long-branch-name-".repeat(6);
    });
    let mut rt = window(s, (960.0, 600.0));
    let at = |rt: &Rt, key: &str| rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0;
    assert!(at(&rt, "tab-0")[1] < 420.0, "{:?}", at(&rt, "tab-0"));
    let [x, _, w, _] = at(&rt, "detail-meta");
    assert!(x + w <= 960.0 - 24.0, "{x} {w}");
    rt.click("description-more");
    settled(&mut rt);
    assert!(rt.state.whole && words(&mut rt).contains("Show less"));
}

#[test]
fn a_request_of_many_short_lines_is_held_too() {
    let list: &'static str = "- one thing\n".repeat(25).leak();
    for (ask, held) in [(list, true), ("Дата выходит за край. ".repeat(12).leak(), false), ("日期超出了右边缘。".repeat(40).leak(), true)] {
        let mut s = App::new();
        s.prs[s.sel] = Box::leak(Box::new(crate::data::Pr { prompt: vec![(ask, true)].leak(), ..*s.prs[s.sel] }));
        let mut rt = window(s, (960.0, 600.0));
        assert_eq!(rt.presented("request-more").is_some(), held, "{ask}");
        let tab = |rt: &Rt| rt.presented("tab-0").expect("no tab-0").0[1];
        let before = tab(&rt);
        assert!(before < 420.0, "{before}");
        if held {
            rt.click("request-more");
            settled(&mut rt);
            // The button always has something to show.
            assert!(tab(&rt) > before + 10.0, "{ask}");
        }
    }
}

/// A PR at this commit that changes these files, given by path and patch.
fn code_of(p: &mut Pull, head: &str, files: &[(&str, &str)]) -> News {
    (p.head_sha, p.files) = (head.into(), files.len() as u32);
    let raw = |(name, patch): &(&str, &str)| RawFile { filename: (*name).into(), status: "modified".into(), patch: Some((*patch).into()), ..RawFile::default() };
    let kept = Kept { head: head.into(), checked: head.into(), files: Page { etag: None, body: files.iter().map(raw).collect() }, ..Kept::default() };
    News::Pull { pull: Box::new(p.clone()), detail: Some(kept.detail()), trouble: None }
}

#[test]
fn the_second_time_only_the_new_code_can_be_read() {
    let fake = Fake::new("reread");
    let (mut s, mut i) = with(&fake, 4, |_| ());
    s.prefs = Some(fake.0.clone());
    let (at, mine) = (s.sel, i.pulls.iter().position(|p| p.number == 4).unwrap());
    let a = "@@ -1,2 +1,3 @@\n one\n+seen\n two";
    let first = code_of(&mut i.pulls[mine], "aaa1", &[("a.rs", a), ("b.rs", "@@ -1 +1 @@\n-old\n+put back later")]);
    s.hear(News::Inbox(i.clone()));
    s.hear(first);
    let tab = s.pr().evidence.iter().position(|e| matches!(e, Evidence::Code)).unwrap();
    let other = row(&s, 7);
    let mut rt = window(s, (1440.0, 900.0));
    rt.update(move |s, _| s.show(tab));
    settled(&mut rt);
    settled(&mut rt);
    assert!(rt.state.reread.is_none(), "there is nothing to compare the first time with");
    assert!(!rt.state.toggle_new_code());

    // It is pushed to while another one is open.
    rt.update(move |s, _| s.open(other));
    let push = code_of(&mut i.pulls[mine], "bbb2", &[("a.rs", "@@ -1,2 +1,4 @@\n one\n+seen\n+only now\n two")]);
    let list = i.clone();
    rt.update(move |s, _| {
        s.hear(News::Inbox(list.clone()));
    });
    rt.update(move |s, _| s.open(at));
    rt.update(|s, _| s.show(tab));
    let push = std::cell::RefCell::new(Some(push));
    rt.update(move |s, _| {
        s.hear(push.borrow_mut().take().unwrap());
    });
    let said = words(&mut rt);
    assert!(said.contains("New since you last looked at the code: 1 line added. 2 changes you saw are gone."), "{said}");
    let texts = |s: &App| s.code().files().iter().flat_map(|f| &f.hunks).flat_map(|h| &h.lines).map(|l| (l.kind, l.text.clone())).collect::<Vec<_>>();
    assert!(texts(&rt.state).contains(&(LineKind::Added, "seen".into())), "all the code is there until it is asked for");
    press(&mut rt, "l");
    assert!(texts(&rt.state).contains(&(LineKind::Context, "seen".into())) && texts(&rt.state).contains(&(LineKind::Added, "only now".into())));
    assert!(words(&mut rt).contains("Show all the code"));
    rt.click("code-new");
    settled(&mut rt);
    assert!(texts(&rt.state).contains(&(LineKind::Added, "seen".into())));

    // It stays while it is open, and has been seen the time after.
    settled(&mut rt);
    assert!(rt.state.reread.is_some());
    rt.update(move |s, _| s.open(other));
    rt.update(move |s, _| s.open(at));
    assert!(rt.state.reread.is_none());
}

#[test]
fn the_page_keys_also_read_only_the_new_code() {
    let fake = Fake::new("reread-keys");
    let (mut s, mut i) = with(&fake, 4, |_| ());
    s.prefs = Some(fake.0.clone());
    let (at, mine) = (s.sel, i.pulls.iter().position(|p| p.number == 4).unwrap());
    let first = code_of(&mut i.pulls[mine], "aaa1", &[("a.rs", "@@ -1 +1,2 @@\n one\n+seen")]);
    s.hear(News::Inbox(i.clone()));
    s.hear(first);
    let tab = s.pr().evidence.iter().position(|e| matches!(e, Evidence::Code)).unwrap();
    let other = row(&s, 7);
    let mut rt = window(s, (960.0, 600.0));
    rt.update(move |s, _| s.show(tab));
    settled(&mut rt);
    settled(&mut rt);
    rt.update(move |s, _| s.open(other));
    let long = format!("@@ -1 +1,202 @@\n one\n+seen{}", "\n+only now".repeat(200));
    let push = std::cell::RefCell::new(Some(code_of(&mut i.pulls[mine], "bbb2", &[("a.rs", &long)])));
    rt.update(move |s, _| {
        s.hear(News::Inbox(i.clone()));
    });
    rt.update(move |s, _| s.open(at));
    rt.update(move |s, _| s.show(tab));
    rt.update(move |s, _| {
        s.hear(push.borrow_mut().take().unwrap());
    });
    settled(&mut rt);
    let page = format!("page-{}", rt.state.pr().key());
    let to = |rt: &mut Runtime<App>, k: Key| {
        rt.key(KeyEvent::from(k));
        settled(rt);
        rt.presented(&page).unwrap().0[1]
    };
    // With L nothing has the focus, and with the button it does.
    for from in ["l", "code-new"] {
        if from == "l" { press(&mut rt, "l") } else { rt.click(from) }
        settled(&mut rt);
        if !rt.state.reread.as_ref().unwrap().only {
            rt.click("code-new");
            settled(&mut rt);
        }
        let top = to(&mut rt, Key::Home);
        let down = to(&mut rt, Key::PageDown);
        assert!(down < top - 100.0, "{from}: {top} {down}");
        assert_eq!(to(&mut rt, Key::PageUp), top, "{from}");
        // The code sits in a panel of its own, so one page can already be the end.
        let end = to(&mut rt, Key::End);
        assert!(end <= down, "{from}: {down} {end}");
        assert_eq!(to(&mut rt, Key::PageDown), end, "{from}: there is nothing after End");
        assert_eq!(to(&mut rt, Key::Home), top, "{from}");
        assert!(rt.state.sel == at && rt.state.reread.as_ref().unwrap().only, "{from}");
    }
}

#[test]
fn code_nobody_opened_is_not_taken_as_seen() {
    let fake = Fake::new("unread");
    let (mut s, mut i) = with(&fake, 4, |p| p.ci = Ci::Fail);
    s.prefs = Some(fake.0.clone());
    let mine = i.pulls.iter().position(|p| p.number == 4).unwrap();
    let first = code_of(&mut i.pulls[mine], "aaa1", &[("a.rs", "@@ -1 +1 @@\n-a\n+b")]);
    s.hear(News::Inbox(i.clone()));
    s.hear(first);
    let checks = s.pr().evidence.iter().position(|e| matches!(e, Evidence::Checks)).unwrap();
    s.show(checks);
    let p = i.pulls[mine].clone();
    let mut rt = window(s, (1440.0, 900.0));
    settled(&mut rt);
    settled(&mut rt);
    assert!(crate::reread::Code::load(&fake.0, &p).is_none());
    let code = rt.state.pr().evidence.iter().position(|e| matches!(e, Evidence::Code)).unwrap();
    rt.update(move |s, _| s.show(code));
    settled(&mut rt);
    settled(&mut rt);
    let kept = p.file(&fake.0.join("github")).with_extension("code");
    assert!(crate::reread::Code::load(&fake.0, &p).is_some() && kept.exists());
    forget(&fake.0.join("github"), &Inbox::default());
    assert!(!kept.exists());
}

#[test]
fn what_was_asked_is_forgotten_with_its_pull_request() {
    let fake = Fake::new("forget-asked");
    let (dir, mut i) = (fake.0.join("github"), fake.inbox());
    let files: Vec<PathBuf> = i.pulls.iter().map(|p| p.file(&dir).with_extension("asked")).collect();
    for p in &i.pulls {
        crate::request::ask(&dir, &fake.gh(), p, &mut 0);
    }
    assert!(files.iter().all(|f| f.exists()));
    i.pulls.remove(0);
    forget(&dir, &i);
    assert!(!files[0].exists() && files[1..].iter().all(|f| f.exists()));
}

/// Reads from the real GitHub the pull requests in the list of `TWOUP_LIVE`, and keeps them there.
/// The scenes `github-1` and on can then be drawn with `TWOUP_DIR` set to it.
#[test]
#[ignore = "uses the network and the account of gh"]
fn live() {
    let dir = PathBuf::from(std::env::var("TWOUP_LIVE").unwrap()).join("github");
    let list: Inbox = read(&dir.join("inbox.json")).unwrap();
    for p in &list.pulls {
        let mut kept = Kept::default();
        let start = Instant::now();
        let (_, _, trouble) = kept.refresh(&find().unwrap(), p);
        println!("#{} in {:?}: trouble {trouble:?}", p.number, start.elapsed());
        keep(&dir, p.file(&dir).file_name().unwrap().to_str().unwrap(), &kept).unwrap();
        let start = Instant::now();
        let told = crate::request::ask(&dir, &find().unwrap(), p, &mut 0);
        println!("    {:?} linked issues in {:?}, trouble {:?}", told.request.map(|r| r.issues.len()), start.elapsed(), told.trouble);
    }
}

/// Reads the real list once, and says what each pull request touches. It writes nothing anywhere.
#[test]
#[ignore = "uses the network and the account of gh"]
fn live_list() {
    let start = Instant::now();
    let (i, until) = find().unwrap().inbox().unwrap();
    println!("{} pull requests in {:?}, until {until:?}, refused {:?}", i.pulls.len(), start.elapsed(), i.refused);
    for p in &i.pulls {
        println!("{}#{} with {} files: {:?}", p.repo, p.number, p.files, p.touched);
    }
}

/// Reads the list once more as the window does, with PR 4 no longer in it and `state` as its own.
fn gone(fake: &Fake, s: &mut App, state: &str) {
    let mut v: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
    v["data"]["mine"]["nodes"].as_array_mut().unwrap().retain(|p| state == "listed" || p["number"] != 4);
    fake.set("inbox.json", &v.to_string());
    fake.set("states.json", &json!({ "data": { "p0": { "pullRequest": { "state": state } } } }).to_string());
    look(fake, s);
}

/// Opens the line to GitHub and takes in what was kept, if anything, and what is read now.
fn look(fake: &Fake, s: &mut App) {
    let kept = fake.0.join("github/inbox.json").exists();
    if kept {
        age(fake);
    }
    let bin = fake.0.join("gh");
    let line = watch(&fake.0, move || Some(Gh::at(bin.clone())), Arc::new(|| {}));
    for _ in 0..1 + usize::from(kept) {
        s.hear(next(&line.news));
    }
}

/// An app that opens now, with what is in the folder.
fn opened(fake: &Fake) -> App {
    let mut s = fake.app();
    s.receive(inbox::load_all(&fake.0));
    s
}

fn numbered(s: &App, n: u32) -> usize {
    (PRS.len()..s.prs.len()).find(|&at| s.prs[at].id == n).unwrap()
}

#[test]
fn evidence_of_a_pr_merged_or_closed_on_github_says_so() {
    for (state, said, word) in [("MERGED", "Merged on GitHub", "merged"), ("CLOSED", "Closed on GitHub", "closed")] {
        for repo in ["twoup", "SebastianV75/twoup"] {
            let fake = Fake::new(&format!("over-{word}-{}", repo.len()));
            let reply = || crate::cli::reply(&["--repo", repo, "--pr", "4"].map(String::from), &fake.0).unwrap();
            send(&fake, repo, "4");
            let mut s = opened(&fake);
            look(&fake, &mut s);
            let at = row(&s, 4);
            s.open(at);
            assert_eq!((s.group(at), reply()), (Some(Group::Decide), (2, "waiting".into())));

            // It ends while it is being read, and stays there to be read.
            s.start_request();
            gone(&fake, &mut s, state);
            assert_eq!((s.sel, s.group(at), s.composing, s.decidable()), (at, Some(Group::Waiting), false, false));
            assert_eq!((s.steps(), reply()), ((Step::Open, None), (0, word.into())));
            let mut rt = window(s, (1440.0, 900.0));
            let all = words(&mut rt);
            assert!(all.contains(said) && all.contains("Open on GitHub") && !all.contains("Request changes"), "{all}");
            for k in ["a", "m", "r", "h"] {
                press(&mut rt, k);
            }
            assert_eq!((rt.state.group(at), reply()), (Some(Group::Waiting), (0, word.into())), "nothing decides it anymore");

            // The same after opening the window again, and with GitHub out of reach.
            fake.set("mode", "offline");
            let mut s = opened(&fake);
            look(&fake, &mut s);
            let at = numbered(&s, 4);
            assert_eq!(s.group(at), Some(Group::Waiting));
            s.open(at);
            s.waiting_open = true;
            assert!(words(&mut window(s, (960.0, 600.0))).contains(said));
            fake.set("mode", "");

            // It is not kept in sight forever.
            inbox::LATER.set(flow::LATER + 60);
            assert_eq!(opened(&fake).group(at), None);
            assert_eq!(reply(), (0, word.into()));
            inbox::LATER.set(0);

            if state == "CLOSED" {
                // Opened again there: it is to be decided again.
                let mut s = opened(&fake);
                gone(&fake, &mut s, "listed");
                assert_eq!((s.group(row(&s, 4)), reply()), (Some(Group::Decide), (2, "waiting".into())));
            }
        }
    }
}

#[test]
fn leaving_the_list_is_not_taken_for_being_closed() {
    let fake = Fake::new("still-open");
    let reply = || crate::cli::reply(&["--repo", "twoup", "--pr", "4"].map(String::from), &fake.0).unwrap();
    send(&fake, "twoup", "4");
    let mut s = opened(&fake);
    look(&fake, &mut s);
    let at = row(&s, 4);
    // Open there, or GitHub doesn't say.
    for state in ["OPEN", ""] {
        gone(&fake, &mut s, state);
        assert_eq!((s.group(at), s.status[at], reply()), (Some(Group::Decide), Status::New, (2, "waiting".into())), "{state}");
    }
    // The agent left the owner out, and the list that knew it is long gone. It is found out all the same.
    let mut s = opened(&fake);
    gone(&fake, &mut s, "MERGED");
    assert_eq!((s.group(numbered(&s, 4)), reply().1), (Some(Group::Waiting), "merged".into()));
}

#[test]
fn a_request_nobody_can_answer_anymore_says_the_pr_ended() {
    let fake = Fake::new("asked-ended");
    let reply = || crate::cli::reply(&["--repo", "twoup", "--pr", "4"].map(String::from), &fake.0).unwrap();
    let mut s = fake.app();
    look(&fake, &mut s);
    let at = row(&s, 4);
    s.open(at);
    s.start_request();
    s.note = rune::TextEdit::new("My words".to_owned());
    s.send();
    assert_eq!(reply(), (0, "changes\nMy words".into()));
    gone(&fake, &mut s, "CLOSED");
    assert_eq!((s.group(at), reply()), (None, (0, "closed".into())));
}

/// Reads the list again as GitHub gives it now: #4 with these checks, this fit, and this commit.
fn reads(fake: &Fake, s: &mut App, ci: &str, fits: &str, sha: &str) {
    let mut v: Value = serde_json::from_str(include_str!("fixtures/github/inbox.json")).unwrap();
    let p = &mut v["data"]["mine"]["nodes"][0];
    p["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"] = ci.into();
    (p["mergeable"], p["headRefOid"]) = (fits.into(), sha.into());
    fake.set("inbox.json", &v.to_string());
    look(fake, s);
}

const SHA: &str = "8abb6d5e8866b2bf7c26886b873765e17d4b16c0";

/// Asks for a fix of #4 in the window, with the words it offers and `more`. Returns its row.
fn ask_fix(s: &mut App, more: &str) -> usize {
    let at = numbered(s, 4);
    s.open(at);
    s.start_request();
    let said = format!("{}{more}", s.note.text);
    s.note = rune::TextEdit::new(said);
    s.send();
    assert_eq!((s.status[at], s.group(at)), (Status::Agent, Some(Group::Waiting)));
    at
}

fn reply_4(fake: &Fake) -> (i32, String) {
    crate::cli::reply(&["--repo", "SebastianV75/twoup", "--pr", "4"].map(String::from), &fake.0).unwrap()
}

/// The same as an agent runs it: from here on it has the answer.
fn hand_4(fake: &Fake) -> (i32, String) {
    let mut out = Vec::new();
    let code = crate::cli::hand_over(&["--repo", "SebastianV75/twoup", "--pr", "4"].map(String::from), &fake.0, &mut out).unwrap();
    (code, String::from_utf8(out).unwrap().trim_end().to_owned())
}

/// Evidence for #4 from an agent.
fn evidence_4(fake: &Fake) {
    add_4(fake).unwrap();
}

fn add_4(fake: &Fake) -> Result<String, String> {
    let args = ["--repo", "SebastianV75/twoup", "--pr", "4", "--title", "Zoom", "--metric", "Load,8,3,ms"];
    crate::cli::add(&args.map(String::from), &fake.0)
}

#[test]
fn a_request_solved_without_a_push_comes_back_and_says_so() {
    let cases = [("checks", "FAILURE", "MERGEABLE", "Fix the failing checks.", "Checks pass now"), ("conflicts", "SUCCESS", "CONFLICTING", "Resolve the conflicts with the base branch.", "Conflicts solved")];
    for (name, ci, fits, asked, changed) in cases {
        for evidence in [false, true] {
            let fake = Fake::new(&format!("solved-{name}-{evidence}"));
            if evidence {
                evidence_4(&fake);
            }
            let mut s = opened(&fake);
            reads(&fake, &mut s, ci, fits, SHA);
            let at = ask_fix(&mut s, "");
            assert_eq!(reply_4(&fake), (0, format!("changes\n{asked}")));
            // Nothing new: it still waits.
            reads(&fake, &mut s, ci, fits, SHA);
            assert_eq!(s.group(at), Some(Group::Waiting));

            reads(&fake, &mut s, "SUCCESS", "MERGEABLE", SHA);
            assert_eq!(s.group(at), Some(Group::Decide), "{name}, evidence {evidence}");
            assert!(s.asked[at].is_empty() && s.undo.is_none());
            assert_eq!(s.since(at), [changed]);
            assert_eq!(reply_4(&fake), (2, "waiting".into()), "the agent isn't asked for what is done");
            // Nothing was decided for the person.
            assert!(!fake.0.join("sent").exists() && s.outbox.orders.is_empty());

            // Closed and opened again it is the same.
            let mut again = opened(&fake);
            look(&fake, &mut again);
            let row = numbered(&again, 4);
            assert_eq!(again.group(row), Some(Group::Decide));
            // It breaks again: that is news, and not the old request coming back.
            reads(&fake, &mut again, ci, fits, SHA);
            assert_eq!((again.group(row), reply_4(&fake).0), (Some(Group::Decide), 2));
            // Asking for the same again counts.
            ask_fix(&mut again, "");
            assert_eq!(reply_4(&fake).0, 0);
            let mut rt = window(s, (1440.0, 900.0));
            assert!(words(&mut rt).contains(changed));
        }
    }
}

#[test]
fn a_request_waits_until_github_says_it_is_solved() {
    let fake = Fake::new("unsolved");
    let mut s = opened(&fake);
    reads(&fake, &mut s, "FAILURE", "CONFLICTING", SHA);
    let at = ask_fix(&mut s, "");
    // Half of it, still running, or not known yet.
    for (ci, fits) in [("SUCCESS", "CONFLICTING"), ("FAILURE", "MERGEABLE"), ("PENDING", "MERGEABLE"), ("EXPECTED", "MERGEABLE"), ("SUCCESS", "UNKNOWN")] {
        reads(&fake, &mut s, ci, fits, SHA);
        assert_eq!((s.group(at), reply_4(&fake).0), (Some(Group::Waiting), 0), "{ci} {fits}");
    }
    // No checks at all is not that they pass, and GitHub out of reach says nothing.
    let mut g = s.on_github(at).unwrap().clone();
    (g.ci, g.fits) = (Ci::None, Fits::Yes);
    s.place(at, Some(&g));
    assert_eq!(s.group(at), Some(Group::Waiting));
    fake.set("mode", "offline");
    look(&fake, &mut s);
    assert!(s.github.trouble.is_some());
    assert_eq!((s.group(at), reply_4(&fake).0), (Some(Group::Waiting), 0));
    fake.set("mode", "");
    reads(&fake, &mut s, "SUCCESS", "MERGEABLE", SHA);
    assert_eq!((s.group(at), reply_4(&fake).0), (Some(Group::Decide), 2));
}

#[test]
fn a_request_for_anything_else_waits_for_a_push() {
    for evidence in [false, true] {
        let fake = Fake::new(&format!("words-{evidence}"));
        if evidence {
            evidence_4(&fake);
        }
        let mut s = opened(&fake);
        reads(&fake, &mut s, "FAILURE", "MERGEABLE", SHA);
        let at = ask_fix(&mut s, " Rename the button.");
        reads(&fake, &mut s, "SUCCESS", "MERGEABLE", SHA);
        assert_eq!((s.group(at), s.asked[at].len(), reply_4(&fake).0), (Some(Group::Waiting), 1, 0));
        let mut again = opened(&fake);
        look(&fake, &mut again);
        assert_eq!(again.group(numbered(&again, 4)), Some(Group::Waiting));
        // Once the agent has it, new commits bring it back.
        assert_eq!(hand_4(&fake).0, 0);
        reads(&fake, &mut s, "SUCCESS", "MERGEABLE", "abc1");
        assert_eq!((s.group(at), s.since(at)), (Some(Group::Decide), vec!["New commits".to_owned(), "Checks pass now".into()]));
    }
}

#[test]
fn an_answer_from_an_older_twoup_waits_for_a_push() {
    let fake = Fake::new("older");
    let dir = inbox::folder(&fake.0, "SebastianV75/twoup", 4);
    std::fs::create_dir_all(&dir).unwrap();
    // As 0.1.0 wrote it.
    let old = format!(r#"{{"revision":0,"verdict":"changes","requests":["Fix the failing checks."],"head":"{SHA}","repo":"SebastianV75/twoup"}}"#);
    std::fs::write(dir.join("decision.json"), old).unwrap();
    let mut s = opened(&fake);
    reads(&fake, &mut s, "SUCCESS", "MERGEABLE", SHA);
    let at = numbered(&s, 4);
    assert_eq!((s.group(at), hand_4(&fake).1.as_str()), (Some(Group::Waiting), "changes\nFix the failing checks."));
    reads(&fake, &mut s, "SUCCESS", "MERGEABLE", "abc1");
    assert_eq!(s.group(at), Some(Group::Decide));
}

#[test]
fn only_the_words_twoup_offers_can_be_solved_by_github() {
    use flow::Fault::{Checks, Conflicts};
    let fake = Fake::new("only");
    let g = Pull { ci: Ci::Fail, fits: Fits::Conflicts, ..fake.inbox().pulls[0].clone() };
    let only = |g: &Pull, said: &[&str]| flow::only(g, &["lint", "test"], &said.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let (fits, checks) = ("Resolve the conflicts with the base branch.", "Fix the failing checks: lint, test.");
    assert_eq!(only(&g, &[&format!("{fits} {checks}")]), [Conflicts, Checks]);
    // One of the two was erased, or the names came later than the words.
    assert_eq!((only(&g, &[fits]), only(&g, &[checks]), only(&g, &["Fix the failing checks."])), (vec![Conflicts], vec![Checks], vec![Checks]));
    // Anything else is for a person to judge.
    for said in ["Fix the failing checks: lint.", "Fix the failing checks: lint, test. Rename the button.", "Fix the failing checks, and rename the button.", "Rename the button."] {
        assert_eq!(only(&g, &[said]), [], "{said}");
    }
    assert_eq!(only(&g, &["The label is cut.", checks]), []);
    let g = Pull { review: Review::Changes, ..g };
    assert_eq!(only(&g, &[&flow::fix(&g, &["lint", "test"])]), [], "GitHub can't tell that a review was attended");
    assert_eq!(only(&Pull { ci: Ci::Running, ..g }, &[checks]), []);
}

#[test]
fn a_request_solved_while_it_is_still_open_says_what_changed() {
    for (ci, fits, changed) in [(Ci::Fail, Fits::Yes, "Checks pass now"), (Ci::Pass, Fits::Conflicts, "Conflicts solved")] {
        let fake = Fake::new(&format!("still-open-{changed}"));
        let mut i = fake.inbox();
        // Nothing else to decide, so it stays open after asking.
        i.pulls.retain(|p| p.number == 4);
        let mut s = fake.app();
        let mut now = |s: &mut App, ci, fits| {
            (i.pulls[0].ci, i.pulls[0].fits) = (ci, fits);
            s.hear(News::Inbox(i.clone()));
        };
        now(&mut s, Ci::Pass, Fits::Yes);
        let at = numbered(&s, 4);
        s.open(at);
        s.mark(at).unwrap();
        now(&mut s, ci, fits);
        s.start_request();
        s.send();
        assert_eq!((s.sel, s.group(at)), (at, Some(Group::Waiting)));
        now(&mut s, Ci::Pass, Fits::Yes);
        assert_eq!(s.since(at), [changed]);
    }
}

#[test]
fn a_list_asked_for_before_the_request_does_not_solve_it() {
    let fake = Fake::new("in-flight");
    let mut s = opened(&fake);
    reads(&fake, &mut s, "FAILURE", "MERGEABLE", SHA);
    // This one is on its way, with passing checks, when the person asks.
    let (before, passing) = (asked(&fake.0), fake.inbox());
    let at = ask_fix(&mut s, "");
    let passing = Inbox { pulls: passing.pulls.into_iter().map(|p| Pull { ci: Ci::Pass, ..p }).collect(), ..passing };
    take_solved(&fake.0, &before, &passing);
    s.hear(News::Inbox(passing.clone()));
    assert_eq!((s.group(at), reply_4(&fake).0), (Some(Group::Waiting), 0));
    // The next one says the same, and now it counts.
    take_solved(&fake.0, &asked(&fake.0), &passing);
    s.hear(News::Inbox(passing));
    assert_eq!((s.group(at), s.since(at), reply_4(&fake).0), (Some(Group::Decide), vec!["Checks pass now".to_owned()], 2));
}

#[test]
fn a_newer_answer_from_another_window_is_never_taken_back() {
    let fake = Fake::new("another-window");
    let mut s = opened(&fake);
    reads(&fake, &mut s, "FAILURE", "MERGEABLE", SHA);
    ask_fix(&mut s, "");
    let dir = inbox::folder(&fake.0, "SebastianV75/twoup", 4);
    let old: Decision = read(&dir.join("decision.json")).unwrap();
    let newer = Decision { requests: vec!["Rename the button.".into()], only: Vec::new(), ..old.clone() };
    // The other window is in the middle of writing it.
    let turn = inbox::lock(&fake.0, "answers.lock").unwrap();
    thread::scope(|t| {
        let taken = t.spawn(|| inbox::retire(&dir, &old));
        thread::sleep(Duration::from_millis(100));
        assert!(!taken.is_finished() && dir.join("decision.json").exists());
        keep(&dir, "decision.json", &newer).unwrap();
        drop(turn);
        taken.join().unwrap().unwrap();
    });
    assert_eq!(reply_4(&fake), (0, "changes\nRename the button.".into()));
}

#[cfg(unix)]
#[test]
fn a_solved_request_that_cannot_be_taken_back_waits_until_it_can() {
    use std::os::unix::fs::PermissionsExt;
    let fake = Fake::new("kept-back");
    let mut s = opened(&fake);
    reads(&fake, &mut s, "FAILURE", "MERGEABLE", SHA);
    let at = ask_fix(&mut s, "");
    let dir = inbox::folder(&fake.0, "SebastianV75/twoup", 4);
    let lock = |mode| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
    lock(0o500);
    // The window and the agent say the same all along, also when the checks fail again.
    for ci in ["SUCCESS", "FAILURE"] {
        reads(&fake, &mut s, ci, "MERGEABLE", SHA);
        assert_eq!((s.group(at), reply_4(&fake).0), (Some(Group::Waiting), 0), "{ci}");
    }
    lock(0o700);
    reads(&fake, &mut s, "SUCCESS", "MERGEABLE", SHA);
    assert_eq!((s.group(at), reply_4(&fake).0), (Some(Group::Decide), 2));
}

/// Every way a request can meet a push: with and without evidence, read or not, open or not.
#[test]
fn a_request_reaches_the_agent_whatever_was_pushed_before_it_was_read() {
    const ASKED: &str = "changes\nChange the title";
    for n in 0..24 {
        let (evidence, pushed, read, state) = (n & 1 > 0, n & 2 > 0, n & 4 > 0, ["OPEN", "CLOSED", "MERGED"][n / 8]);
        let case = format!("evidence {evidence}, pushed {pushed}, read {read}, {state}");
        let fake = Fake::new(&format!("table-{n}"));
        if evidence {
            evidence_4(&fake);
        }
        let mut s = opened(&fake);
        reads(&fake, &mut s, "SUCCESS", "MERGEABLE", SHA);
        let at = numbered(&s, 4);
        s.open(at);
        s.start_request();
        s.note = rune::TextEdit::new("Change the title".to_owned());
        s.send();
        if read {
            hand_4(&fake);
        }
        if pushed {
            reads(&fake, &mut s, "SUCCESS", "MERGEABLE", "abc1");
        }
        if state != "OPEN" {
            gone(&fake, &mut s, state);
            assert_eq!(hand_4(&fake), (0, state.to_lowercase()), "{case}");
            continue;
        }
        let waits = if pushed && read { Group::Decide } else { Group::Waiting };
        assert_eq!((s.group(at), s.asked[at].len()), (Some(waits), usize::from(waits == Group::Waiting)), "{case}");
        // One that opens now says the same.
        let mut again = opened(&fake);
        look(&fake, &mut again);
        assert_eq!(again.group(numbered(&again, 4)), Some(waits), "{case}");
        if !read {
            let refused = add_4(&fake).unwrap_err();
            assert!(refused.contains("Change the title") && refused.contains("twoup reply --repo SebastianV75/twoup --pr 4"), "{case}: {refused}");
            assert_eq!(hand_4(&fake), (0, ASKED.into()), "{case}");
        }
        // It has it now. Without evidence, a push is what answers it.
        let then = if pushed && read && !evidence { (2, "waiting".into()) } else { (0, ASKED.into()) };
        assert_eq!(hand_4(&fake), then, "{case}");
        // The window hears it from the folder, without reading GitHub again.
        s.hear_told(crate::wake::told(&fake.0));
        assert_eq!(s.group(at), Some(waits), "{case}");
        // What was pushed before it got the request isn't its answer. What is pushed after is.
        if pushed && !read {
            reads(&fake, &mut s, "SUCCESS", "MERGEABLE", "abc2");
            assert_eq!(s.group(at), Some(Group::Decide), "{case}");
            let after = if evidence { (0, ASKED.into()) } else { (2, "waiting".into()) };
            assert_eq!(hand_4(&fake), after, "{case}");
        }
        assert!(add_4(&fake).is_ok(), "{case}");
    }
}

#[test]
fn a_push_that_solves_a_request_nobody_read_ends_it_for_good() {
    for evidence in [false, true] {
        let fake = Fake::new(&format!("solved-by-push-{evidence}"));
        if evidence {
            evidence_4(&fake);
        }
        let mut s = opened(&fake);
        reads(&fake, &mut s, "FAILURE", "MERGEABLE", SHA);
        let at = ask_fix(&mut s, "");
        // Pushed, and its checks still run: nobody knows yet.
        reads(&fake, &mut s, "PENDING", "MERGEABLE", "abc1");
        assert_eq!((s.group(at), reply_4(&fake).0), (Some(Group::Waiting), 0));
        reads(&fake, &mut s, "SUCCESS", "MERGEABLE", "abc1");
        assert_eq!((s.group(at), reply_4(&fake)), (Some(Group::Decide), (2, "waiting".into())));
        // They fail again later: that is not what was asked for.
        reads(&fake, &mut s, "FAILURE", "MERGEABLE", "abc2");
        assert_eq!((s.group(at), reply_4(&fake)), (Some(Group::Decide), (2, "waiting".into())));
        assert!(add_4(&fake).is_ok());
    }
}

#[test]
fn a_review_of_somebody_elses_pr_comes_back_with_a_push() {
    let fake = Fake::new("theirs-pushed");
    let mut i = fake.inbox();
    let at = i.pulls.iter().position(|p| !p.mine).unwrap();
    let p = i.pulls[at].clone();
    let list = |i: &Inbox| {
        std::fs::create_dir_all(fake.0.join("github")).unwrap();
        inbox::keep(&fake.0.join("github"), "inbox.json", i).unwrap();
    };
    let reply = || crate::cli::reply(&["--repo", &p.repo, "--pr", &p.number.to_string()].map(String::from), &fake.0).unwrap();
    let d = Decision { revision: 0, verdict: Verdict::Changes, requests: vec!["Smaller".into()], head: Some(p.head_sha.clone()), repo: Some(p.repo.clone()), merged: false, only: Vec::new() };
    inbox::answer(&inbox::folder(&fake.0, &p.repo, p.number), Some(&d)).unwrap();
    list(&i);
    let mut s = fake.app();
    s.hear(News::Inbox(i.clone()));
    assert_eq!((s.status[numbered(&s, p.number)], reply()), (Status::Agent, (0, "changes\nSmaller".into())));
    // The request is on GitHub, so the person looks again. `reply` still has it if nobody read it here.
    i.pulls[at].head_sha = "abc1".into();
    list(&i);
    s.hear(News::Inbox(i));
    assert_eq!((s.status[numbered(&s, p.number)], reply()), (Status::New, (0, "changes\nSmaller".into())));
    // An agent that works on it here doesn't cover it with new evidence either.
    let add = || crate::cli::add(&["--repo", &p.repo, "--pr", &p.number.to_string(), "--title", "T", "--metric", "Load,2,1,ms"].map(String::from), &fake.0);
    assert!(add().unwrap_err().contains("has a request you haven't read"));
    let mut out = Vec::new();
    crate::cli::hand_over(&["--repo", &p.repo, "--pr", &p.number.to_string()].map(String::from), &fake.0, &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap().trim_end(), "changes\nSmaller");
    // Once read, the push answers it.
    assert_eq!(reply(), (2, "waiting".into()));
    assert!(add().is_ok());
}

#[test]
fn approving_somebody_elses_pr_without_evidence_survives_it_leaving_the_list() {
    let fake = Fake::new("theirs-approved-gone");
    let mut i = fake.inbox();
    let p = i.pulls.iter().find(|p| !p.mine).unwrap().clone();
    let list = |i: &Inbox| {
        std::fs::create_dir_all(fake.0.join("github")).unwrap();
        inbox::keep(&fake.0.join("github"), "inbox.json", i).unwrap();
    };
    let reply = || crate::cli::reply(&["--repo", &p.repo, "--pr", &p.number.to_string()].map(String::from), &fake.0).unwrap();
    let d = Decision { revision: 0, verdict: Verdict::Approved, requests: Vec::new(), head: Some(p.head_sha.clone()), repo: Some(p.repo.clone()), merged: false, only: Vec::new() };
    inbox::answer(&inbox::folder(&fake.0, &p.repo, p.number), Some(&d)).unwrap();
    list(&i);
    let mut s = opened(&fake);
    s.hear(News::Inbox(i.clone()));
    let at = numbered(&s, p.number);
    assert_eq!((s.status[at], reply()), (Status::Merged, (0, "approved".into())));

    // GitHub only lists it while a review is asked for, so a complete list no longer has it.
    i.pulls.retain(|q| q.number != p.number);
    list(&i);
    s.hear(News::Inbox(i));
    assert_eq!((s.status[at], reply()), (Status::Merged, (0, "approved".into())));
}

#[test]
fn a_push_after_approving_somebody_elses_pr_clears_it_for_window_and_reply() {
    for evidence in [false, true] {
        let fake = Fake::new(&format!("theirs-approved-{evidence}"));
        let mut i = fake.inbox();
        let idx = i.pulls.iter().position(|p| !p.mine).unwrap();
        let p = i.pulls[idx].clone();
        let list = |i: &Inbox| {
            std::fs::create_dir_all(fake.0.join("github")).unwrap();
            inbox::keep(&fake.0.join("github"), "inbox.json", i).unwrap();
        };
        let reply = |repo: &str| crate::cli::reply(&["--repo", repo, "--pr", &p.number.to_string()].map(String::from), &fake.0).unwrap();

        if evidence {
            crate::cli::add(&["--repo", &p.repo, "--pr", &p.number.to_string(), "--title", "T", "--ask", "A", "--agent", "G", "--metric", "Load,2,1,ms"].map(String::from), &fake.0).unwrap();
        }
        let d = Decision {
            revision: u32::from(evidence),
            verdict: Verdict::Approved,
            requests: Vec::new(),
            head: Some(p.head_sha.clone()),
            repo: (!evidence).then(|| p.repo.clone()),
            merged: false,
            only: Vec::new(),
        };
        inbox::answer(&inbox::folder(&fake.0, &p.repo, p.number), Some(&d)).unwrap();
        list(&i);

        let mut s = opened(&fake);
        s.hear(News::Inbox(i.clone()));
        let at = numbered(&s, p.number);
        assert_eq!((s.group(at), s.status[at], reply(&p.repo)), (None, Status::Merged, (0, "approved".into())), "evidence {evidence}: before push");

        // A new commit takes the approval away in both the window and `twoup reply`.
        i.pulls[idx].head_sha = "abc1".into();
        list(&i);
        s.hear(News::Inbox(i.clone()));
        assert_eq!((s.group(at), s.status[at], reply(&p.repo)), (Some(Group::Decide), Status::New, (2, "waiting".into())), "evidence {evidence}: after push");

        // Without knowing the commit (no list, or an incomplete one without this PR), nothing is dropped.
        let mut partial = i.clone();
        partial.pulls.retain(|q| q.number != p.number);
        partial.more = 1;
        list(&partial);
        assert_eq!(reply(&p.repo), (0, "approved".into()), "evidence {evidence}: incomplete list");
        std::fs::remove_file(fake.0.join("github/inbox.json")).unwrap();
        assert_eq!(reply(&p.repo), (0, "approved".into()), "evidence {evidence}: no list (gh off / offline)");
        if evidence {
            let offline = opened(&fake);
            let off_at = numbered(&offline, p.number);
            assert_eq!(offline.status[off_at], Status::Merged, "window offline keeps approval");
        }
    }

    // With a short repository name, one match clears it and two matching repositories leave it alone.
    let fake = Fake::new("theirs-approved-short");
    let mut i = fake.inbox();
    let idx = i.pulls.iter().position(|p| !p.mine).unwrap();
    let p = i.pulls[idx].clone();
    let short = p.repo.rsplit('/').next().unwrap();
    crate::cli::add_from(&["--repo", short, "--pr", &p.number.to_string(), "--title", "T", "--ask", "A", "--agent", "G", "--metric", "Load,2,1,ms"].map(String::from), &fake.0, Some(&p.repo), &mut io::sink()).unwrap();
    let d = Decision { revision: 1, verdict: Verdict::Approved, requests: Vec::new(), head: Some(p.head_sha.clone()), repo: None, merged: false, only: Vec::new() };
    inbox::answer(&inbox::folder(&fake.0, short, p.number), Some(&d)).unwrap();
    i.pulls[idx].head_sha = "abc1".into();
    std::fs::create_dir_all(fake.0.join("github")).unwrap();
    inbox::keep(&fake.0.join("github"), "inbox.json", &i).unwrap();
    assert_eq!(crate::cli::reply(&["--repo", short, "--pr", &p.number.to_string()].map(String::from), &fake.0).unwrap(), (2, "waiting".into()));
    let mut two = i.clone();
    two.pulls.push(Pull { repo: format!("other/{short}"), ..i.pulls[idx].clone() });
    inbox::keep(&fake.0.join("github"), "inbox.json", &two).unwrap();
    assert_eq!(crate::cli::reply(&["--repo", short, "--pr", &p.number.to_string()].map(String::from), &fake.0).unwrap(), (0, "approved".into()));

    // Your own PR keeps its approval across new commits, in both the window and `twoup reply`.
    let fake = Fake::new("mine-approved-pushed");
    let (mut s, mut i, at) = approved_here(&fake);
    let list = |i: &Inbox| {
        std::fs::create_dir_all(fake.0.join("github")).unwrap();
        inbox::keep(&fake.0.join("github"), "inbox.json", i).unwrap();
    };
    i.pulls[0].head_sha = "abc1".into();
    list(&i);
    s.hear(News::Inbox(i));
    let reply = crate::cli::reply(&["--repo", "twoup", "--pr", "4"].map(String::from), &fake.0).unwrap();
    assert_eq!((s.status[at], reply), (Status::Decision, (0, "approved".into())));
}

#[test]
fn own_and_others_prs_work_across_full_and_short_with_proof() {
    for mine in [true, false] {
        for (first_short, with_evidence) in [(false, true), (true, true), (false, false)] {
            let fake = Fake::new(&format!("either-proven-{mine}-{first_short}-{with_evidence}"));
            let mut i = fake.inbox();
            let idx = i.pulls.iter().position(|p| p.mine == mine).unwrap();
            let p = i.pulls[idx].clone();
            let short = p.repo.rsplit('/').next().unwrap().to_owned();
            let (first, second) = if first_short { (short.as_str(), p.repo.as_str()) } else { (p.repo.as_str(), short.as_str()) };
            let pr_num = p.number.to_string();
            let list = |i: &Inbox| {
                std::fs::create_dir_all(fake.0.join("github")).unwrap();
                inbox::keep(&fake.0.join("github"), "inbox.json", i).unwrap();
            };
            list(&i);
            let send = |owner: Option<&str>, repo: &str, metric: &str| {
                let mut err = Vec::new();
                crate::cli::add_from(&["--repo", repo, "--pr", &pr_num, "--title", "T", "--ask", "A", "--agent", "G", "--metric", metric].map(String::from), &fake.0, owner, &mut err)
            };
            let reply_and_mark = |repo: &str| {
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let code = crate::cli::hand_over_from(&["--repo", repo, "--pr", &pr_num].map(String::from), &fake.0, Some(&p.repo), &mut out, &mut err).unwrap();
                (code, String::from_utf8(out).unwrap().trim_end().to_owned())
            };

            if with_evidence {
                send(Some(&p.repo), first, "Load,2,1,ms").unwrap();
            }
            let d = Decision {
                revision: u32::from(with_evidence),
                verdict: Verdict::Changes,
                requests: vec!["Smaller".into()],
                head: Some(p.head_sha.clone()),
                repo: (!with_evidence).then(|| p.repo.clone()),
                merged: false,
                only: Vec::new(),
            };
            inbox::answer(&inbox::folder(&fake.0, first, p.number), Some(&d)).unwrap();

            // Even after a new commit on GitHub, an unread request still blocks `add` and is delivered by `reply` under the other name.
            i.pulls[idx].head_sha = "abc1".into();
            list(&i);
            let err = send(Some(&p.repo), second, "Load,2,0.5,ms").unwrap_err();
            assert!(err.contains("has a request you haven't read"), "mine={mine} first_short={first_short} ev={with_evidence}: {err}");
            assert_eq!(reply_and_mark(second), (0, "changes\nSmaller".into()), "mine={mine} first_short={first_short} ev={with_evidence}");
            assert!(send(Some(&p.repo), second, "Load,2,0.5,ms").is_ok(), "mine={mine} first_short={first_short} ev={with_evidence}");
            assert_eq!(inbox::load_all(&fake.0).len(), 1, "mine={mine} first_short={first_short} ev={with_evidence}");

            // Approval on the resulting revision: new commit clears it on somebody else's PR and keeps it on your own, under either name.
            let stored = inbox::load_all(&fake.0).remove(0);
            let approved = Decision { revision: stored.revision, verdict: Verdict::Approved, requests: Vec::new(), head: Some("abc1".into()), repo: None, merged: false, only: Vec::new() };
            inbox::answer(&inbox::folder(&fake.0, &stored.repo, p.number), Some(&approved)).unwrap();
            i.pulls[idx].head_sha = "abc2".into();
            list(&i);
            let expected = if mine { (0, "approved".to_owned()) } else { (2, "waiting".into()) };
            for name in [first, second] {
                assert_eq!(reply_and_mark(name), expected, "mine={mine} first_short={first_short} ev={with_evidence} name={name}");
            }
        }
    }
}
