//! Decisions on their way, against a stand-in for `gh`. Nothing here can reach GitHub.

use super::*;
use crate::data::Status;
use crate::flow::{Group, Step};
use crate::github::News;
use crate::github::tests::{Fake, Rt, press, read_pull, row, settled, window, words};
use rune::{Env, Key, KeyEvent};
use std::sync::Arc;
use std::time::Instant;

const MINE: &str = "PUT repos/SebastianV75/twoup/pulls/4/merge";
const THEIRS: &str = "POST repos/acme/shop/pulls/7/reviews";

/// What was written to the stand-in, one line for each time.
fn sent(f: &Fake) -> Vec<String> {
    fs::read_to_string(f.0.join("sent")).unwrap_or_default().lines().map(str::to_owned).collect()
}

/// The window as it is after everything was read, with a PR open and a real sender behind it.
fn app(f: &Fake, number: u32, change: impl Fn(&mut Pull)) -> App {
    let mut i = f.inbox();
    change(i.pulls.iter_mut().find(|p| p.number == number).unwrap());
    let mut s = f.app();
    let bin = f.0.clone();
    s.outbox.line = Some(watch(&f.0, move || Some(Gh::at(bin.join("gh"))), Arc::new(|| {})));
    s.hear(News::Inbox(i.clone()));
    for p in &i.pulls {
        if let News::Pull { pull, mut detail, trouble } = read_pull(f, p) {
            if let Some(d) = &mut detail {
                d.notes.clear();
            }
            s.hear(News::Pull { pull, detail, trouble });
        }
    }
    let at = row(&s, number);
    s.open(at);
    s
}

fn open(f: &Fake, number: u32) -> Rt {
    window(app(f, number, |_| ()), (1440.0, 900.0))
}

/// Longer than any countdown, to see that nothing happens.
fn wait(rt: &mut Rt) {
    for _ in 0..11 {
        settled(rt);
    }
}

/// Lets the countdown run out, and no longer: what it says afterwards is only up for a while.
fn leave(rt: &mut Rt) {
    for _ in 0..11 * 60 {
        if !rt.state.outbox.orders.iter().any(|o| o.stage == Stage::Waiting) {
            return;
        }
        rt.frame(1.0 / 60.0);
    }
}

/// Until nothing is being sent.
fn arrive(rt: &mut Rt) {
    let end = Instant::now() + Duration::from_secs(20);
    while rt.state.outbox.orders.iter().any(|o| o.stage == Stage::Sending) {
        assert!(Instant::now() < end, "it never arrived");
        thread::sleep(Duration::from_millis(5));
        rt.frame(1.0 / 60.0);
    }
}

fn send_all(rt: &mut Rt) {
    leave(rt);
    arrive(rt);
}

/// Waits until the stand-in has the request and is holding the answer back.
fn held(f: &Fake) {
    let end = Instant::now() + Duration::from_secs(20);
    while sent(f).is_empty() {
        assert!(Instant::now() < end, "the request never reached the stand-in");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Waits until the stand-in has answered, as GitHub would.
fn answered(f: &Fake) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f.0.join("review").exists() {
        assert!(Instant::now() < end, "the stand-in never answered");
        thread::sleep(Duration::from_millis(5));
    }
}

fn write_and_send(rt: &mut Rt, words: &str) {
    press(rt, "r");
    let words = words.to_owned();
    rt.update(move |s, _| s.note = rune::TextEdit::new(words.clone()));
    let mut send = KeyEvent::from(Key::Enter);
    (send.mods.cmd, send.mods.ctrl) = (true, true);
    rt.key(send);
    settled(rt);
}

fn reply(f: &Fake, repo: &str, pr: &str) -> String {
    crate::cli::reply(&["--repo", repo, "--pr", pr].map(String::from), &f.0).map_or_else(|e| e, |r| r.1)
}

/// Changes what GitHub says about a PR from now on.
fn there(f: &Fake, number: u32, was: &str, is: &str) {
    let name = format!("one-{number}.json");
    let now = fs::read_to_string(f.0.join(&name)).unwrap_or_else(|_| fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/fixtures/github").join(&name)).unwrap());
    assert!(now.contains(was), "{was}");
    f.set(&name, &now.replacen(was, is, 1));
}

fn why(rt: &Rt, at: usize) -> String {
    rt.state.outbox.returned.get(&at).map(|f| format!("{}. {}", f.what, f.why)).unwrap_or_default()
}

#[test]
fn a_green_pr_merges_with_one_key_ten_seconds_later() {
    let f = Fake::new("o-merge");
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    assert_eq!(rt.state.steps(), (Step::Merge, Some(Step::Request)));
    press(&mut rt, "m");
    assert_eq!((rt.state.group(at), rt.state.sel != at), (Some(Group::Waiting), true));
    let said = words(&mut rt);
    assert!(said.contains("Merging #4 on GitHub") && said.contains("Undo. Merging #4"), "{said}");
    for _ in 0..6 {
        settled(&mut rt);
    }
    assert!(sent(&f).is_empty() && !f.0.join("SebastianV75_twoup-4/decision.json").exists(), "nothing leaves before its time");
    send_all(&mut rt);
    assert_eq!(sent(&f), [format!(r#"{MINE} {{"merge_method":"squash","sha":"8abb6d5e8866b2bf7c26886b873765e17d4b16c0"}}"#)]);
    let said = words(&mut rt);
    assert!(said.contains("Merged #4 on GitHub") && !said.contains("Undo"), "{said}");
    assert_eq!((rt.state.status[at], reply(&f, "twoup", "4").as_str()), (Status::Merged, "merged"));
    // It is too late, and it says so.
    press(&mut rt, "z");
    assert!(words(&mut rt).contains("It can't be undone here"));
    assert_eq!(rt.state.status[at], Status::Merged);
    // The list may still have it for a while, also after starting again.
    let mut again = f.app();
    again.hear(News::Inbox(f.inbox()));
    let at = row(&again, 4);
    assert_eq!(again.group(at), None);
}

#[test]
fn undo_sends_nothing_with_the_key_the_card_or_the_page() {
    for way in ["z", "undo-1", "take-back"] {
        let f = Fake::new(&format!("o-undo-{way}"));
        let mut rt = open(&f, 4);
        let at = rt.state.sel;
        press(&mut rt, "m");
        if way == "take-back" {
            rt.update(move |s, _| s.open(at));
            settled(&mut rt);
            assert_eq!(rt.state.steps(), (Step::Undo, None));
        }
        if way == "z" { press(&mut rt, "z") } else { rt.click(way) }
        settled(&mut rt);
        assert_eq!((rt.state.sel, rt.state.group(at), rt.state.outbox.orders.len()), (at, Some(Group::Decide), 0), "{way}");
        assert!(words(&mut rt).contains("Nothing about #4 was sent"));
        wait(&mut rt);
        assert!(sent(&f).is_empty() && rt.state.outbox.orders.is_empty());
    }
}

#[test]
fn a_merge_can_be_undone_with_the_updates_open() {
    let f = Fake::new("o-undo-updates");
    let mut rt = open(&f, 4);
    press(&mut rt, "m");
    rt.update(|s, _| s.updates.open = true);
    settled(&mut rt);
    press(&mut rt, "z");
    assert!(!rt.state.updates.open && rt.state.outbox.orders.is_empty());
    assert!(words(&mut rt).contains("Nothing about #4 was sent"));
    wait(&mut rt);
    assert!(sent(&f).is_empty());
}

#[test]
fn closing_the_window_sends_nothing_then_or_later() {
    let f = Fake::new("o-close");
    let mut rt = open(&f, 4);
    press(&mut rt, "m");
    settled(&mut rt);
    rt.update(|s, _| s.outbox.close());
    wait(&mut rt);
    drop(rt);
    // Closed for real this time, without being told.
    let mut rt = open(&f, 4);
    press(&mut rt, "m");
    drop(rt);
    let mut rt = open(&f, 4);
    wait(&mut rt);
    assert!(sent(&f).is_empty() && rt.state.outbox.orders.is_empty());
    assert_eq!(rt.state.group(rt.state.sel), Some(Group::Decide));
}

#[test]
fn a_pr_that_changed_is_never_decided() {
    // What GitHub says when it is asked right before.
    let cases: [(&str, &str, &str); 8] = [
        ("8abb6d5e8866b2bf7c26886b873765e17d4b16c0", "abc123", "There are new commits"),
        ("\"OPEN\"", "\"CLOSED\"", "It was closed"),
        ("\"isDraft\": false", "\"isDraft\": true", "It's a draft now"),
        ("\"MERGEABLE\"", "\"CONFLICTING\"", "It has conflicts now"),
        ("\"SUCCESS\"", "\"FAILURE\"", "Checks fail now"),
        ("\"baseRefName\": \"main\"", "\"baseRefName\": \"release\"", "It goes into release now"),
        ("\"CLEAN\"", "\"BLOCKED\"", "The rules of main"),
        ("\"viewer\": {\"login\": \"", "\"viewer\": {\"login\": \"other", "gh is signed in as other"),
    ];
    thread::scope(|t| {
        for (i, (was, is, said)) in cases.into_iter().enumerate() {
            t.spawn(move || {
                let f = Fake::new(&format!("o-moved-{i}"));
                let mut rt = open(&f, 4);
                let at = rt.state.sel;
                press(&mut rt, "m");
                if is.contains("other") {
                    let all = include_str!("fixtures/github/one-4.json").replacen("\"login\": \"SebastianV75\"", "\"login\": \"other\"", 1);
                    f.set("one-4.json", &all);
                } else {
                    there(&f, 4, was, is);
                }
                send_all(&mut rt);
                assert!(sent(&f).is_empty(), "{is}");
                if is == "\"CLOSED\"" {
                    assert_eq!(rt.state.group(at), None);
                    assert!(words(&mut rt).contains(said));
                } else {
                    assert!(why(&rt, at).contains(said), "{is}: {}", why(&rt, at));
                    assert_eq!(rt.state.tone(at) == crate::flow::Tone::Problem, !is.contains("true"), "{is}");
                }
            });
        }
    });
}

#[test]
fn news_during_the_wait_takes_the_decision_back() {
    let f = Fake::new("o-news");
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    press(&mut rt, "m");
    let mut i = f.inbox();
    i.pulls[0].head_sha = "abc123".into();
    rt.update(move |s, _| {
        s.hear(News::Inbox(i.clone()));
    });
    settled(&mut rt);
    assert!(why(&rt, at).contains("There are new commits"));
    assert!(words(&mut rt).contains("#4: not merged. There are new commits"));
    wait(&mut rt);
    assert!(sent(&f).is_empty());
    // "Show" opens it, with the reason on its page.
    rt.click("show-1");
    settled(&mut rt);
    assert_eq!((rt.state.sel, rt.state.outbox.orders.len()), (at, 0));
    assert!(rt.presented("came-back").is_some());
}

#[test]
fn every_no_from_github_has_its_reason_and_can_be_tried_again() {
    let cases = [
        ("403", r#"{"message":"Resource not accessible by personal access token"}"#, "Your GitHub login isn't allowed to merge here"),
        ("404", r#"{"message":"Not Found"}"#, "Your GitHub login isn't allowed to merge here"),
        ("403", r#"{"message":"You have exceeded a secondary rate limit."}"#, "GitHub's limit is used up"),
        ("405", r#"{"message":"At least 1 approving review is required by reviewers with write access."}"#, "GitHub said no: At least 1 approving review"),
        ("409", r#"{"message":"Head branch was modified. Review and try the merge again."}"#, "There are new commits"),
        ("401", r#"{"message":"Bad credentials"}"#, "Run gh auth login"),
        ("lost", "{}", "GitHub gave no answer and doesn't show it"),
        ("502", "{}", "GitHub gave no answer and doesn't show it"),
    ];
    thread::scope(|t| {
        for (i, (how, body, said)) in cases.into_iter().enumerate() {
            t.spawn(move || {
                let f = Fake::new(&format!("o-no-{i}"));
                f.set("write", how);
                f.set("why", body);
                let mut rt = open(&f, 4);
                let at = rt.state.sel;
                press(&mut rt, "m");
                send_all(&mut rt);
                assert!(why(&rt, at).contains(said), "{how}: {}", why(&rt, at));
                assert_eq!((sent(&f).len(), rt.state.group(at)), (1, Some(Group::Decide)), "{how}");
                assert_eq!(reply(&f, "SebastianV75/twoup", "4"), "SebastianV75/twoup #4 is not in the inbox; send it first with twoup add");
                // Once that is solved, deciding again works.
                f.set("write", "");
                rt.update(move |s, _| s.open(at));
                settled(&mut rt);
                press(&mut rt, "m");
                send_all(&mut rt);
                assert_eq!((sent(&f).len(), rt.state.status[at]), (2, Status::Merged), "{how}: {}", why(&rt, at));
            });
        }
    });
}

#[test]
fn an_answer_that_got_lost_is_looked_up_and_never_sent_twice() {
    let f = Fake::new("o-cut");
    f.set("write", "cut");
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    press(&mut rt, "m");
    send_all(&mut rt);
    assert_eq!((sent(&f).len(), rt.state.status[at], reply(&f, "twoup", "4").as_str()), (1, Status::Merged, "merged"));

    // Nobody can tell until the network is back. Deciding again finds out instead of sending.
    for (number, key, line) in [(4, "m", MINE), (7, "a", THEIRS)] {
        let f = Fake::new(&format!("o-gone-{number}"));
        f.set("write", "gone");
        let mut rt = open(&f, number);
        let at = rt.state.sel;
        press(&mut rt, key);
        send_all(&mut rt);
        assert!(why(&rt, at).starts_with("Not confirmed. The connection was lost while"), "{}", why(&rt, at));
        assert!(rt.state.group(at).is_some());
        f.set("mode", "");
        rt.update(move |s, _| s.open(at));
        settled(&mut rt);
        press(&mut rt, key);
        send_all(&mut rt);
        assert_eq!((sent(&f).len(), rt.state.status[at]), (1, Status::Merged));
        assert!(sent(&f)[0].starts_with(line) && why(&rt, at).is_empty());
    }
}

#[test]
fn without_network_nothing_is_sent() {
    let f = Fake::new("o-offline");
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    press(&mut rt, "m");
    f.set("mode", "offline");
    send_all(&mut rt);
    assert!(why(&rt, at).contains("Can't reach GitHub, so nothing was sent"));
    assert!(sent(&f).is_empty());
}

#[test]
fn a_double_press_decides_once_and_never_the_next_one() {
    let f = Fake::new("o-double");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    // Both would take the same key.
    let mine = row(&rt.state, 4);
    rt.key(KeyEvent::from(Key::Text("a".into())));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.sel, mine);
    for k in ["a", "m"] {
        rt.key(KeyEvent::from(Key::Text(k.into())));
        rt.frame(1.0 / 60.0);
    }
    rt.click("merge");
    rt.update(move |s, _| s.open(at));
    settled(&mut rt);
    press(&mut rt, "a");
    assert_eq!(rt.state.outbox.orders.len(), 1);
    send_all(&mut rt);
    assert_eq!(sent(&f), [format!(r#"{THEIRS} {{"body":"","commit_id":"0000000000000000000000000000000000000007","event":"APPROVE"}}"#)]);
}

#[test]
fn a_question_is_not_answered_by_a_double_press() {
    let f = Fake::new("o-ask");
    let mut rt = window(app(&f, 4, |p| p.ci = Ci::Fail), (960.0, 600.0));
    let at = rt.state.sel;
    for _ in 0..2 {
        rt.key(KeyEvent::from(Key::Text("m".into())));
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.confirming && rt.state.outbox.orders.is_empty());
    assert!(words(&mut rt).contains("Checks fail. Merge anyway?"));
    // Something else is wrong by now: that has to be asked too.
    let mut i = f.inbox();
    (i.pulls[0].ci, i.pulls[0].review) = (Ci::Fail, Review::Changes);
    rt.update(move |s, _| {
        s.hear(News::Inbox(i.clone()));
    });
    settled(&mut rt);
    press(&mut rt, "m");
    assert!(rt.state.confirming && rt.state.outbox.orders.is_empty());
    assert!(words(&mut rt).contains("Checks fail. Changes requested. Merge anyway?"));
    press(&mut rt, "m");
    there(&f, 4, "\"SUCCESS\"", "\"FAILURE\"");
    send_all(&mut rt);
    assert_eq!((sent(&f).len(), rt.state.status[at]), (1, Status::Merged));
}

#[test]
fn what_is_not_green_asks_and_conflicts_are_not_offered() {
    let f = Fake::new("o-doubts");
    let cases: [(fn(&mut Pull), &str); 5] = [
        (|p| p.ci = Ci::Fail, "Checks fail"),
        (|p| p.ci = Ci::Running, "Checks are running"),
        (|p| p.ci = Ci::None, "No checks"),
        (|p| p.review = Review::Changes, "Changes requested"),
        (|p| p.fits = Fits::Unknown, "Conflicts not known yet"),
    ];
    for (change, said) in cases {
        let mut s = app(&f, 4, change);
        s.merge();
        assert!(s.confirming && s.outbox.orders.is_empty(), "{said}");
        assert_eq!(question("Merge", &s.doubts, 4).0, format!("{said}. Merge anyway?"));
    }
    // A warning in the comments, and what could not be read.
    let mut s = app(&f, 4, |_| ());
    let at = s.sel;
    s.github.details.get_mut(&at).unwrap().head = None;
    s.merge();
    assert_eq!((s.confirming, s.doubts.as_slice()), (true, &[Doubt::Unread][..]));

    for (change, said) in [(|p: &mut Pull| p.fits = Fits::Conflicts) as fn(&mut Pull), |p| p.draft = true, |p| p.review = Review::Needed].into_iter().zip(["conflicts", "draft", "review it"]) {
        let mut rt = window(app(&f, 4, change), (1440.0, 900.0));
        assert!(rt.presented("merge").is_none(), "{said}");
        press(&mut rt, "m");
        assert!(words(&mut rt).contains(said) && rt.state.outbox.orders.is_empty() && !rt.state.confirming);
    }
}

#[test]
fn both_provisional_rules_can_be_turned_around() {
    let f = Fake::new("o-rules");
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    assert_eq!((Rules::NOW.one_key, Rules::NOW.own_requests_there), (true, false));
    // As it is: only the agent hears about it.
    write_and_send(&mut rt, "Rename it");
    send_all(&mut rt);
    assert_eq!((sent(&f).len(), reply(&f, "twoup", "4").as_str()), (0, "changes\nRename it"));
    rt.update(move |s, _| {
        s.open(at);
        s.decide_again();
        s.outbox.rules = Rules { one_key: false, own_requests_there: true };
    });
    // The other way: it is a comment on GitHub too, and green asks as well.
    press(&mut rt, "m");
    assert!(rt.state.confirming && words(&mut rt).contains("Merge #4 on GitHub?"));
    rt.key(KeyEvent::from(Key::Escape));
    write_and_send(&mut rt, "Rename it");
    send_all(&mut rt);
    assert_eq!(sent(&f).len(), 1);
    assert!(sent(&f)[0].contains(r#""event":"COMMENT""#) && sent(&f)[0].contains("Rename it"));
    assert_eq!((rt.state.status[at], reply(&f, "twoup", "4").as_str()), (Status::Agent, "changes\nRename it"));
}

#[test]
fn somebody_elses_pr_is_reviewed_on_github() {
    let f = Fake::new("o-theirs");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    assert_eq!(rt.state.steps(), (Step::Fix, Some(Step::Approve)));
    press(&mut rt, "m");
    assert!(words(&mut rt).contains("Merging it is up to octocat") && rt.state.outbox.orders.is_empty());
    press(&mut rt, "r");
    assert!(words(&mut rt).contains("Goes to GitHub as a review by SebastianV75"));
    rt.key(KeyEvent::from(Key::Escape));
    write_and_send(&mut rt, "Say \"why\" & how\nplease");
    // Taken back, the words are still there.
    press(&mut rt, "z");
    press(&mut rt, "r");
    assert_eq!(rt.state.note.text.to_string(), "Say \"why\" & how\nplease");
    rt.key(KeyEvent::from(Key::Escape));
    write_and_send(&mut rt, "Say \"why\" & how\nplease");
    f.set("write", "cut");
    send_all(&mut rt);
    assert_eq!(sent(&f).len(), 1, "{:?}", sent(&f));
    assert!(sent(&f)[0].contains(r#""event":"REQUEST_CHANGES""#), "{:?}", sent(&f));
    assert_eq!((rt.state.status[at], rt.state.worker(at)), (Status::Agent, "octocat"));
    // Yours can't be approved.
    let mine = row(&rt.state, 4);
    rt.update(move |s, _| s.open(mine));
    settled(&mut rt);
    press(&mut rt, "a");
    assert!(words(&mut rt).contains("Press M to merge it") && rt.state.outbox.orders.iter().all(|o| o.at != mine));
}

#[test]
fn two_windows_send_it_once() {
    let f = Fake::new("o-two");
    f.set("slow", "0.2");
    let (mut one, mut two) = (open(&f, 4), open(&f, 4));
    let at = one.state.sel;
    press(&mut one, "m");
    press(&mut two, "m");
    leave(&mut one);
    leave(&mut two);
    arrive(&mut one);
    arrive(&mut two);
    assert_eq!(sent(&f).len(), 1);
    assert!(!f.0.join("overlap").exists());
    assert_eq!((one.state.status[at], two.state.status[at]), (Status::Merged, Status::Merged));

    // In one that is already open, the other one may have undone it: that sends nothing there.
    let f = Fake::new("o-two-undo");
    let (mut one, mut two) = (open(&f, 7), open(&f, 7));
    press(&mut one, "a");
    press(&mut two, "a");
    press(&mut one, "z");
    send_all(&mut two);
    wait(&mut one);
    assert_eq!(sent(&f).len(), 1);
}

#[test]
fn the_countdown_waits_for_the_pointer_and_does_not_outlive_a_sleep() {
    let mut o = Outbox::default();
    let f = Fake::new("o-clock");
    let mut s = app(&f, 4, |_| ());
    s.merge();
    o.orders.append(&mut s.outbox.orders);
    o.tick(100.0, 1000, false);
    assert_eq!(o.tick(101.5, 1001, false), (true, Some(102.0)));
    assert_eq!(o.tick(103.0, 1003, false), (true, Some(104.0)));
    assert_eq!(o.orders[0].seconds(), 7);
    o.tick(104.0, 1004, true);
    o.tick(120.0, 1020, true);
    assert!(o.paused && o.orders[0].seconds() == 7);
    o.tick(121.0, 1021, false);
    o.tick(121.5, 1021, false);
    assert_eq!(o.orders[0].left, 6.5);
    // A window that stalled gives back the time nobody could see.
    o.tick(141.5, 1041, false);
    assert_eq!((&o.orders[0].stage, o.orders[0].left), (&Stage::Waiting, 4.5));
    // The clock of the window may stand still while the computer sleeps.
    o.tick(142.0, 9000, false);
    assert!(matches!(&o.orders[0].stage, Stage::Failed(f) if f.why.contains("interrupted")));
}

#[test]
fn every_state_passes_the_audit_and_fits() {
    let options = rune::A11yAuditOptions::default().enable(rune::A11yAuditRule::DanglingControls);
    let f = Fake::new("o-audit");
    for (size, dark) in [((1440.0, 900.0), true), ((960.0, 600.0), true), ((960.0, 600.0), false)] {
        let mut rt = Rt::new(app(&f, 4, |_| ()), crate::view::view, size, Env::new(dark, 1.0));
        rt.state.dark = Some(dark);
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        settled(&mut rt);
        press(&mut rt, "m");
        press(&mut rt, "a");
        assert_eq!(rt.state.outbox.orders.len(), 2);
        let other = row(&rt.state, 6);
        let failed = Failure { what: "Not merged".into(), why: "GitHub said no: At least 1 approving review is required by reviewers with write access.".into() };
        let stages = [Stage::Waiting, Stage::Sending, Stage::Sent("Merged #4 on GitHub".into()), Stage::Failed(failed.clone())];
        for stage in stages {
            for composing in [false, true] {
                let (now, back) = (stage.clone(), failed.clone());
                rt.update(move |s, _| {
                    let at = s.outbox.orders[0].at;
                    (s.outbox.orders[0].stage, s.outbox.orders[0].left) = (now.clone(), WAIT);
                    s.outbox.orders[1].left = WAIT;
                    if matches!(now, Stage::Failed(_)) {
                        s.outbox.returned.insert(at, back.clone());
                        s.outbox.orders[0].stage = now.clone();
                        s.open(at);
                    }
                    if composing {
                        s.open(other);
                        s.start_request();
                    } else {
                        s.put_away();
                    }
                });
                settled(&mut rt);
                let at = format!("{stage:?} composing {composing} {size:?}");
                let found = rt.a11y_audit_with(&options);
                assert!(found.is_empty(), "{at}: {:?}", found.iter().map(|i| (&i.rule, &i.key, &i.detail)).collect::<Vec<_>>());
                let ([x, y, w, h], _) = rt.presented("outbox").unwrap_or_else(|| panic!("no cards: {at}"));
                assert!(x >= 0.0 && y >= 48.0 && x + w <= size.0 && y + h <= size.1, "{at}: {:?}", [x, y, w, h]);
                if let Some(c) = rt.presented("composer").filter(|_| composing) {
                    assert!(y + h <= c.0[1] + 0.5, "the cards cover the composer: {at}");
                }
            }
        }
    }
}

#[test]
fn a_warning_posted_during_the_wait_stops_the_merge() {
    let warns = |said: &str, at: u32| format!(r#"{{"author": {{"login": "octocat"}}, "body": "{said}", "createdAt": "2026-12-22T05:00:{at:02}Z", "comments": {{"nodes": []}}}}"#);
    let (said, comments) = ("\"said\": {\n     \"nodes\": []", "\"comments\": {\n     \"nodes\": []");
    let first = warns("Security: it logs the token", 1);
    for (was, is) in [
        (comments, format!("\"comments\": {{\"nodes\": [{first}]")),
        (said, format!("\"said\": {{\"nodes\": [{first}]")),
        (said, format!(r#""said": {{"nodes": [{{"author": null, "body": "", "comments": {{"nodes": [{first}]}}}}]"#)),
    ] {
        let f = Fake::new("o-warning");
        let mut rt = open(&f, 4);
        let at = rt.state.sel;
        let again = |rt: &mut Rt| {
            rt.update(move |s, _| s.open(at));
            settled(rt);
            press(rt, "m");
            assert!(rt.state.confirming && rt.state.doubts.contains(&Doubt::Alarm));
            press(rt, "m");
        };
        press(&mut rt, "m");
        there(&f, 4, was, &is);
        send_all(&mut rt);
        assert!(sent(&f).is_empty() && why(&rt, at).contains("from octocat: Security: it logs the token"), "{is}");
        // Knowing that one is not knowing the next.
        again(&mut rt);
        there(&f, 4, &first, &format!("{first}, {}", warns("Security: it logs the token", 2)));
        send_all(&mut rt);
        assert!(sent(&f).is_empty() && why(&rt, at).contains("new security warning"), "{is}");
        again(&mut rt);
        send_all(&mut rt);
        assert_eq!(sent(&f).len(), 1);
    }
    // Not knowing whether there is one is not the same as there being none.
    let f = Fake::new("o-warning-unread");
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    press(&mut rt, "m");
    there(&f, 4, comments, "\"comments\": {\"nodes\": null");
    send_all(&mut rt);
    assert!(sent(&f).is_empty() && why(&rt, at).contains("could not read its latest comments"));
}

#[test]
fn a_review_is_about_the_branch_it_goes_into() {
    let f = Fake::new("o-base");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    press(&mut rt, "a");
    there(&f, 7, r#""baseRefName": "main""#, r#""baseRefName": "release""#);
    send_all(&mut rt);
    assert!(sent(&f).is_empty() && why(&rt, at).contains("It goes into release now, not into main"), "{}", why(&rt, at));
}

#[test]
fn an_answer_that_comes_late_decides_nothing_newer() {
    let f = Fake::new("o-late");
    let add = |ask: &str| crate::cli::add_from(&["--repo", "shop", "--pr", "7", "--title", "T", "--ask", ask, "--agent", "G", "--metric", "Load,2,1,ms"].map(String::from), &f.0, Some(&f.inbox().pulls.iter().find(|p| p.number == 7).unwrap().repo), &mut std::io::sink()).unwrap();
    add("A");
    let mut s = app(&f, 7, |_| ());
    s.receive(inbox::load_all(&f.0));
    let mut rt = window(s, (1440.0, 900.0));
    settled(&mut rt);
    let at = row(&rt.state, 7);
    rt.update(move |s, _| s.open(at));
    settled(&mut rt);
    f.set("slow", "1");
    press(&mut rt, "a");
    leave(&mut rt);
    assert!(rt.state.outbox.orders.iter().any(|o| o.stage == Stage::Sending));
    // New evidence, answered in another window, while the first review is on its way.
    add("B");
    let story = inbox::load_all(&f.0).remove(0);
    let newer = Decision { revision: story.revision, verdict: Verdict::Changes, requests: vec!["No".into()], head: None, repo: None, merged: false, only: Vec::new() };
    let dir = inbox::folder(&f.0, "shop", 7);
    let all = inbox::load_all(&f.0);
    rt.update(move |s, _| {
        s.receive(all);
    });
    inbox::answer(&dir, Some(&newer)).unwrap();
    arrive(&mut rt);
    assert_eq!(sent(&f).len(), 1);
    assert_eq!(rt.state.status[at], Status::New);
    assert_eq!(story.decision(&f.0), Some(newer));
}

#[test]
fn the_next_one_is_not_decided_by_a_key_meant_for_one_that_left() {
    let f = Fake::new("o-left");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    press(&mut rt, "a");
    // It is looked at again while it is sent, and then it leaves.
    rt.update(move |s, _| s.open(at));
    there(&f, 7, r#""state": "OPEN""#, r#""state": "CLOSED""#);
    leave(&mut rt);
    for _ in 0..600 {
        if rt.state.sel != at {
            break;
        }
        rt.frame(1.0 / 60.0);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_ne!(rt.state.sel, at);
    for k in ["a", "m"] {
        rt.key(KeyEvent::from(Key::Text(k.into())));
    }
    settled(&mut rt);
    assert!(!rt.state.confirming && !rt.state.outbox.orders.iter().any(|o| o.active()));
}

#[test]
fn a_push_does_not_settle_what_may_have_arrived() {
    let f = Fake::new("o-unsure-push");
    f.set("write", "gone");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    press(&mut rt, "a");
    send_all(&mut rt);
    f.set("mode", "");
    push(&mut rt, &f, 7);
    assert!(why(&rt, at).starts_with("Not confirmed"));
}

/// The list says that there are new commits on a PR.
fn push(rt: &mut Rt, f: &Fake, number: u32) {
    let mut i = f.inbox();
    i.pulls.iter_mut().find(|p| p.number == number).unwrap().head_sha = "abc123".into();
    rt.update(move |s, _| {
        s.hear(News::Inbox(i.clone()));
    });
    settled(rt);
}

#[test]
fn a_review_is_never_about_commits_that_came_in_meanwhile() {
    let f = Fake::new("o-meanwhile");
    there(&f, 7, "0000000000000000000000000000000000000007", "abc123");
    let mut rt = open(&f, 7);
    press(&mut rt, "r");
    rt.update(|s, _| s.note = rune::TextEdit::new("Why?".to_owned()));
    push(&mut rt, &f, 7);
    let mut send = KeyEvent::from(Key::Enter);
    (send.mods.cmd, send.mods.ctrl) = (true, true);
    // Twice, as a double press would.
    rt.key(send.clone());
    rt.frame(1.0 / 60.0);
    rt.key(send);
    settled(&mut rt);
    // It says so where it is being written, and the words stay.
    assert!(rt.state.composing && rt.state.outbox.orders.is_empty());
    assert!(rt.presented("send-news").is_some() && words(&mut rt).contains("This changed while you were writing"));
    rt.key(KeyEvent::from(Key::Escape));
    settled(&mut rt);
    // Its code isn't here yet: approving asks.
    press(&mut rt, "a");
    assert!(rt.state.confirming && rt.state.outbox.orders.is_empty());
    assert!(words(&mut rt).contains("Not all of it is here to read. Approve anyway?"));
    press(&mut rt, "a");
    send_all(&mut rt);
    assert!(sent(&f).len() == 1 && sent(&f)[0].contains("abc123"));

    // The same for a review that was already waiting.
    let f = Fake::new("o-meanwhile-there");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    press(&mut rt, "a");
    there(&f, 7, "0000000000000000000000000000000000000007", "abc123");
    send_all(&mut rt);
    assert!(sent(&f).is_empty() && why(&rt, at).contains("There are new commits"));
}

#[test]
fn a_push_under_the_finger_decides_nothing() {
    let f = Fake::new("o-finger");
    let s = app(&f, 7, |_| ());
    let mut rt = window(s, (1440.0, 900.0));
    let (tell, news) = channel();
    let (look, _looks) = channel();
    let (open, _opens) = channel();
    rt.update(move |s, _| s.github.line = Some(crate::github::Line { look, want: open, news }));
    settled(&mut rt);
    let mut i = f.inbox();
    i.pulls.iter_mut().find(|p| p.number == 7).unwrap().head_sha = "abc123".into();
    tell.send(News::Inbox(i)).unwrap();
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent::from(Key::Text("a".into())));
    settled(&mut rt);
    assert!(!rt.state.confirming && rt.state.outbox.orders.is_empty());

    // The open one leaves the list and the next one opens by itself.
    let mut i = f.inbox();
    i.pulls.retain(|p| p.number != 7);
    let before = rt.state.sel;
    tell.send(News::Inbox(i)).unwrap();
    rt.frame(1.0 / 60.0);
    assert_ne!(rt.state.sel, before);
    for k in ["m", "a"] {
        rt.key(KeyEvent::from(Key::Text(k.into())));
    }
    settled(&mut rt);
    assert!(!rt.state.confirming && rt.state.outbox.orders.is_empty());
}

#[test]
fn what_may_have_arrived_is_not_called_unsent() {
    let f = Fake::new("o-unsure");
    f.set("write", "gone");
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    press(&mut rt, "m");
    send_all(&mut rt);
    // Still offline, and also after thinking better of it.
    for undo in [true, false] {
        rt.update(move |s, _| s.open(at));
        settled(&mut rt);
        press(&mut rt, "m");
        if undo {
            press(&mut rt, "z");
            assert!(words(&mut rt).contains("The earlier try for #4 may have arrived"));
        } else {
            send_all(&mut rt);
        }
        assert!(why(&rt, at).starts_with("Not confirmed") && why(&rt, at).contains("may have arrived"), "{}", why(&rt, at));
    }
    assert_eq!(sent(&f).len(), 1);
}

#[test]
fn a_double_z_takes_back_one() {
    let f = Fake::new("o-zz");
    let mut rt = open(&f, 4);
    press(&mut rt, "m");
    let other = row(&rt.state, 7);
    rt.update(move |s, _| s.open(other));
    settled(&mut rt);
    press(&mut rt, "a");
    assert_eq!(rt.state.outbox.orders.len(), 2);
    for _ in 0..2 {
        rt.key(KeyEvent::from(Key::Text("z".into())));
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.outbox.orders.len(), 1);
    press(&mut rt, "z");
    press(&mut rt, "z");
    assert!(rt.state.outbox.orders.is_empty());
}

#[test]
fn one_that_was_merged_does_not_hide_another_with_its_number() {
    let f = Fake::new("o-same");
    crate::cli::add_from(&["--repo", "twoup", "--pr", "4", "--title", "T", "--ask", "A", "--agent", "G", "--metric", "Load,2,1,ms"].map(String::from), &f.0, Some(&f.inbox().pulls.iter().find(|p| p.number == 4).unwrap().repo), &mut std::io::sink()).unwrap();
    let story = inbox::load_all(&f.0).remove(0);
    let d = Decision { revision: story.revision, verdict: Verdict::Approved, requests: Vec::new(), head: Some("abc123".into()), repo: None, merged: true, only: Vec::new() };
    inbox::answer(&inbox::folder(&f.0, "twoup", 4), Some(&d)).unwrap();
    let mut s = f.app();
    s.receive(inbox::load_all(&f.0));
    s.hear(News::Inbox(f.inbox()));
    let at = row(&s, 4);
    assert_eq!(s.group(at), Some(Group::Decide));
}

/// The list says that a PR goes into another branch.
fn retarget(rt: &mut Rt, f: &Fake, number: u32) {
    let mut i = f.inbox();
    i.pulls.iter_mut().find(|p| p.number == number).unwrap().base = "release".into();
    rt.update(move |s, _| {
        s.hear(News::Inbox(i.clone()));
    });
    settled(rt);
}

#[test]
fn nobody_decides_about_another_branch_without_being_told() {
    // Before pressing: the page and the question say it.
    for (number, key, verb) in [(4, "m", "Merge"), (7, "a", "Approve")] {
        let f = Fake::new("o-retarget");
        there(&f, number, r#""baseRefName": "main""#, r#""baseRefName": "release""#);
        let mut rt = open(&f, number);
        assert!(words(&mut rt).contains("into main"));
        retarget(&mut rt, &f, number);
        assert!(words(&mut rt).contains("into release") && words(&mut rt).contains(&format!("#{number} goes into release now")));
        press(&mut rt, key);
        assert!(rt.state.confirming && rt.state.outbox.orders.is_empty());
        assert!(words(&mut rt).contains(&format!("It goes into another branch now. {verb} anyway?")));
        press(&mut rt, key);
        send_all(&mut rt);
        assert_eq!(sent(&f).len(), 1);
    }
    // With the question up, it is no longer the same question.
    let f = Fake::new("o-retarget-asked");
    let mut i = f.inbox();
    i.pulls.iter_mut().find(|p| p.number == 4).unwrap().ci = Ci::Fail;
    let mut rt = open(&f, 4);
    rt.update(move |s, _| {
        s.hear(News::Inbox(i.clone()));
    });
    settled(&mut rt);
    press(&mut rt, "m");
    assert!(rt.state.confirming);
    retarget(&mut rt, &f, 4);
    assert!(!rt.state.confirming && rt.state.outbox.orders.is_empty());
    // While writing, and while waiting.
    let f = Fake::new("o-retarget-writing");
    let mut rt = open(&f, 7);
    press(&mut rt, "r");
    rt.update(|s, _| s.note = rune::TextEdit::new("Why?".to_owned()));
    retarget(&mut rt, &f, 7);
    rt.update(|s, _| s.send());
    assert!(rt.state.composing && rt.state.outbox.orders.is_empty());
    let f = Fake::new("o-retarget-waiting");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    press(&mut rt, "a");
    retarget(&mut rt, &f, 7);
    assert!(why(&rt, at).contains("It goes into release now, not into main") && sent(&f).is_empty());
}

#[test]
fn a_yes_to_one_warning_is_not_a_yes_to_the_next() {
    let f = Fake::new("o-warning-asked");
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    let warn = |rt: &mut Rt, all: &[&str]| {
        let notes: Vec<_> = all.iter().zip(1..).map(|(s, at)| crate::github::Note { who: "octocat".into(), said: (*s).into(), place: String::new(), alarm: true, at }).collect();
        rt.update(move |s, _| {
            s.github.details.entry(at).or_default().notes = notes.clone();
            s.check_orders();
        });
        settled(rt);
    };
    warn(&mut rt, &["Security: one"]);
    press(&mut rt, "m");
    assert!(rt.state.confirming);
    warn(&mut rt, &["Security: one", "Security: two", "Security: three"]);
    // The question goes away and says why, naming both.
    let said = words(&mut rt);
    assert!(!rt.state.confirming && said.contains("Security: two") && said.contains("There are 2 new security warnings"));
    press(&mut rt, "m");
    assert!(rt.state.confirming && rt.state.outbox.orders.is_empty());
    press(&mut rt, "m");
    assert_eq!(rt.state.outbox.orders.len(), 1);
}

#[test]
fn a_review_that_arrived_is_found_under_newer_commits() {
    let old = "0000000000000000000000000000000000000007";
    // The push comes before trying again, or while the first one is on its way.
    for later in [true, false] {
        let f = Fake::new("o-found");
        f.set("write", if later { "gone" } else { "cut" });
        let mut rt = open(&f, 7);
        let at = rt.state.sel;
        press(&mut rt, "a");
        if later {
            send_all(&mut rt);
            assert!(why(&rt, at).starts_with("Not confirmed"));
            there(&f, 7, old, "abc123");
            f.set("mode", "");
            rt.update(move |s, _| s.open(at));
            settled(&mut rt);
            press(&mut rt, "a");
            send_all(&mut rt);
        } else {
            f.set("slow", "1");
            leave(&mut rt);
            for _ in 0..400 {
                if !sent(&f).is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            there(&f, 7, old, "abc123");
            arrive(&mut rt);
        }
        // It was approved once, and the new commits are still to decide.
        assert_eq!((sent(&f).len(), why(&rt, at)), (1, String::new()), "{later}");
        assert!(words(&mut rt).contains("Approved #7 on GitHub"), "{later}");
        assert_eq!(rt.state.group(at), Some(Group::Decide));
    }
}

#[test]
fn a_request_is_only_for_the_repository_it_was_written_for() {
    let f = Fake::new("o-other-repo");
    crate::cli::add_from(&["--repo", "shop", "--pr", "7", "--title", "T", "--ask", "A", "--agent", "G", "--metric", "Load,2,1,ms"].map(String::from), &f.0, Some(&f.inbox().pulls.iter().find(|p| p.number == 7).unwrap().repo), &mut std::io::sink()).unwrap();
    let mut s = app(&f, 7, |_| ());
    s.receive(inbox::load_all(&f.0));
    s.hear(News::Inbox(f.inbox()));
    let mut rt = window(s, (1440.0, 900.0));
    let at = row(&rt.state, 7);
    rt.update(move |s, _| s.open(at));
    settled(&mut rt);
    press(&mut rt, "r");
    rt.update(|s, _| s.note = rune::TextEdit::new("Why?".to_owned()));
    // The agent only said "shop", and now that is another one, at the same commit.
    let mut i = f.inbox();
    i.pulls.iter_mut().find(|p| p.number == 7).unwrap().repo = "other/shop".into();
    rt.update(move |s, _| {
        s.hear(News::Inbox(i));
    });
    settled(&mut rt);
    assert_eq!((rt.state.sel, rt.state.on_github(at).map(|g| g.repo.as_str())), (at, Some("other/shop")));
    assert!(rt.state.composing);
    rt.update(|s, _| s.send());
    assert!(rt.state.composing && rt.state.outbox.orders.is_empty());
}

#[test]
fn a_refused_second_try_says_nothing_about_the_first() {
    let f = Fake::new("o-second");
    f.set("write", "gone");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    press(&mut rt, "a");
    send_all(&mut rt);
    assert!(why(&rt, at).starts_with("Not confirmed"));
    // It did arrive, but a later comment hides it, and the next try is refused.
    f.set("mode", "");
    f.set("write", "403");
    f.set("review", r#"{"state":"COMMENTED","body":"Hi","commit":{"oid":"0000000000000000000000000000000000000007"}}"#);
    rt.update(move |s, _| s.open(at));
    settled(&mut rt);
    press(&mut rt, "a");
    send_all(&mut rt);
    assert!(why(&rt, at).starts_with("Not confirmed") && why(&rt, at).contains("may have arrived"), "{}", why(&rt, at));
}

#[test]
fn the_countdown_waits_while_the_shortcuts_cover_it() {
    let f = Fake::new("under-keys");
    let mut rt = open(&f, 4);
    press(&mut rt, "m");
    assert_eq!(rt.state.outbox.orders.len(), 1);
    press(&mut rt, "?");
    wait(&mut rt);
    assert_eq!((rt.state.outbox.orders[0].stage.clone(), sent(&f).len()), (Stage::Waiting, 0), "undo can't be reached, so its time must not run");
    press(&mut rt, "?");
    send_all(&mut rt);
    assert_eq!(sent(&f).len(), 1);
}

#[test]
fn a_request_sent_to_github_also_knows_what_solves_it() {
    use crate::flow::Fault;
    let fake = Fake::new("faults");
    for (more, only) in [("", vec![Fault::Checks]), (" Rename the button.", vec![])] {
        let mut s = fake.app();
        s.hear(News::Inbox(fake.inbox()));
        let at = row(&s, 7);
        s.open(at);
        s.start_request();
        let said = format!("{}{more}", s.note.text);
        s.note = rune::TextEdit::new(said);
        s.send();
        assert_eq!(s.outbox.orders[0].job.answer.only, only);
    }
}

#[test]
fn a_request_for_what_a_refused_merge_found_reaches_the_agent() {
    let f = Fake::new("o-older-list");
    // The list kept on disk says that the checks pass.
    let kept = f.0.join("github");
    crate::github::private(&kept).unwrap();
    inbox::keep(&kept, "inbox.json", &f.inbox()).unwrap();
    let mut rt = open(&f, 4);
    let at = rt.state.sel;
    press(&mut rt, "m");
    there(&f, 4, "\"SUCCESS\"", "\"FAILURE\"");
    send_all(&mut rt);
    assert!(why(&rt, at).contains("Checks fail now"));
    rt.update(move |s, _| {
        s.open(at);
        s.start_request();
        s.send();
    });
    assert_eq!(rt.state.group(at), Some(Group::Waiting));
    let send = || crate::cli::add(&["--repo", "SebastianV75/twoup", "--pr", "4", "--title", "T", "--metric", "Load,2,1,ms"].map(String::from), &f.0);
    assert!(send().is_err(), "new evidence would drop a request the agent has not read");
    assert_eq!(reply(&f, "SebastianV75/twoup", "4"), "changes\nFix the failing checks.");
}

#[test]
fn a_request_solved_during_the_countdown_is_not_sent() {
    for more in ["", " Rename the button."] {
        let f = Fake::new(&format!("o-solved-{}", more.len()));
        let mut rt = open(&f, 7);
        let at = rt.state.sel;
        rt.update(move |s, _| {
            s.start_request();
            let said = format!("{}{more}", s.note.text);
            s.note = rune::TextEdit::new(said);
            s.send();
        });
        assert_eq!(rt.state.outbox.orders.len(), 1);
        there(&f, 7, "\"FAILURE\"", "\"SUCCESS\"");
        send_all(&mut rt);
        assert_eq!(sent(&f).len(), usize::from(!more.is_empty()), "{more}");
        if more.is_empty() {
            assert!(why(&rt, at).contains("Request not sent. GitHub says that is solved already"), "{}", why(&rt, at));
            assert_eq!((rt.state.group(at), rt.state.since(at)), (Some(Group::Decide), vec!["Checks pass now".to_owned()]));
        }
    }
}

#[test]
fn a_request_that_is_not_accepted_keeps_what_changed() {
    let f = Fake::new("o-still-changed");
    let mut i = f.inbox();
    let mine = i.pulls.iter().position(|p| p.number == 4).unwrap();
    // Four more, for as many decisions as can be on their way.
    let more: Vec<_> = (0..4).map(|n| crate::github::Pull { number: 100 + n, ..i.pulls[mine].clone() }).collect();
    i.pulls.extend(more);
    let mut s = f.app();
    s.hear(News::Inbox(i.clone()));
    let row = |s: &App, number: u32| (0..s.prs.len()).find(|&at| s.on_github(at).is_some_and(|g| g.number == number)).unwrap();
    for n in 0..4 {
        let at = row(&s, 100 + n);
        s.open(at);
        s.queue(Act::Request(vec!["Smaller".into()]), Vec::new(), Vec::new());
    }
    assert_eq!(s.outbox.orders.iter().filter(|o| o.active()).count(), MOST);
    let at = row(&s, 4);
    s.mark(at).unwrap();
    s.open(at);
    i.pulls[mine].head_sha = "abc1".into();
    s.hear(News::Inbox(i));
    let changed = vec!["New commits".to_owned()];
    assert_eq!(s.since(at), changed);
    s.start_request();
    s.note = rune::TextEdit::new("Change the title");
    // No room for another one.
    s.outbox.rules.own_requests_there = true;
    s.send();
    assert_eq!((s.composing, s.outbox.of(at).is_some(), s.since(at)), (true, false, changed.clone()));
    // Nowhere to write it.
    s.outbox.rules.own_requests_there = false;
    f.set("a-file", "");
    let root = std::mem::replace(&mut s.root, f.0.join("a-file"));
    s.send();
    assert!(s.composing && s.problem.is_some());
    assert_eq!(s.since(at), changed);
    // Once it is on its way, what counts is what changes from here.
    s.root = root;
    s.send();
    assert_eq!((s.composing, s.since(at)), (false, Vec::new()));
}

/// Writes in the composer of the open PR, over whatever it offers.
fn write(rt: &mut Rt, words: &str) {
    press(rt, "r");
    let words = words.to_owned();
    rt.update(move |s, _| s.note = rune::TextEdit::new(words.clone()));
}

/// Closes the app and opens it again on the same PR.
fn reopen(f: &Fake, mut rt: Rt, number: u32) -> Rt {
    rt.update(|s, _| s.closing());
    drop(rt);
    open(f, number)
}

/// What the composer opens with.
fn offered(rt: &mut Rt) -> String {
    press(rt, "r");
    assert!(rt.state.composing);
    rt.state.note.text.to_string()
}

#[test]
fn what_was_being_written_is_there_after_closing() {
    // Somebody else's and your own, with Escape first and without.
    for (number, escape) in [(7, false), (7, true), (4, false), (4, true)] {
        let f = Fake::new(&format!("o-keep-{number}-{escape}"));
        let mut rt = open(&f, number);
        write(&mut rt, "Half a thought");
        if escape {
            rt.key(KeyEvent::from(Key::Escape));
            settled(&mut rt);
            assert!(!rt.state.composing);
        }
        let mut rt = reopen(&f, rt, number);
        assert_eq!(offered(&mut rt), "Half a thought", "#{number}, Escape: {escape}");
        assert!(sent(&f).is_empty());
        // Erased, there is nothing to keep.
        write(&mut rt, "");
        rt.update(|s, _| s.closing());
        assert!(!f.0.join("drafts.json").exists());
    }
}

#[test]
fn a_request_that_waited_when_it_closed_is_only_words_again() {
    let f = Fake::new("o-keep-waiting");
    let mut rt = open(&f, 7);
    write_and_send(&mut rt, "Say why");
    assert_eq!(rt.state.outbox.orders[0].stage, Stage::Waiting);
    let mut rt = reopen(&f, rt, 7);
    wait(&mut rt);
    assert!(sent(&f).is_empty() && rt.state.outbox.orders.is_empty());
    assert_eq!(rt.state.group(rt.state.sel), Some(Group::Decide));
    assert_eq!(offered(&mut rt), "Say why");
    // Closing it a second time doesn't lose it either.
    let mut rt = reopen(&f, rt, 7);
    assert_eq!(offered(&mut rt), "Say why");
}

#[test]
fn a_request_that_was_made_does_not_come_back_as_a_draft() {
    // On GitHub, and only for the agent.
    for number in [7, 4] {
        let f = Fake::new(&format!("o-keep-sent-{number}"));
        let mut rt = open(&f, number);
        write_and_send(&mut rt, "Say why");
        send_all(&mut rt);
        assert_eq!(rt.state.status[row(&rt.state, number)], Status::Agent);
        rt.update(|s, _| s.closing());
        assert!(!f.0.join("drafts.json").exists(), "#{number}");
    }
    // It was being sent when it closed: it arrives, and the agent can read it.
    let f = Fake::new("o-keep-leaving");
    f.set("slow", "gate");
    let mut rt = open(&f, 7);
    write_and_send(&mut rt, "Say why");
    leave(&mut rt);
    assert_eq!(rt.state.outbox.orders[0].stage, Stage::Sending);
    held(&f);
    f.set("go", "1");
    answered(&f);
    assert_eq!(rt.state.outbox.orders[0].stage, Stage::Sending);
    rt.update(|s, _| s.closing());
    assert_eq!(sent(&f).len(), 1);
    assert!(!f.0.join("drafts.json").exists());
    assert_eq!(reply(&f, "acme/shop", "7"), "changes\nSay why");
    // It arrived about the commit before the one that is here.
    let f = Fake::new("o-keep-late");
    f.set("slow", "gate");
    let mut rt = open(&f, 7);
    write_and_send(&mut rt, "Say why");
    leave(&mut rt);
    held(&f);
    push(&mut rt, &f, 7);
    f.set("go", "1");
    answered(&f);
    rt.update(|s, _| s.closing());
    assert!(sent(&f).len() == 1 && !f.0.join("drafts.json").exists());
}

#[test]
fn a_request_that_did_not_arrive_keeps_its_words() {
    // GitHub said no, or takes longer than the app stays for.
    for (name, how, slow) in [("no", "403", "0"), ("slow", "", "4")] {
        let f = Fake::new(&format!("o-keep-{name}"));
        f.set("write", how);
        f.set("slow", slow);
        let mut rt = open(&f, 7);
        write_and_send(&mut rt, "Say why");
        leave(&mut rt);
        let start = Instant::now();
        rt.update(|s, _| s.closing());
        assert!(start.elapsed() < Duration::from_millis(3500), "{name}: it stayed {:?}", start.elapsed());
        drop(rt);
        assert_eq!(offered(&mut open(&f, 7)), "Say why", "{name}");
    }
}

#[test]
fn words_twoup_wrote_are_kept_only_if_someone_changed_them() {
    let f = Fake::new("o-keep-offered");
    let mut rt = open(&f, 7);
    let fix = offered(&mut rt);
    assert!(fix.starts_with("Fix the failing checks"), "{fix}");
    // Untouched, waiting to be sent: it is offered again because it is still true.
    write_and_send(&mut rt, &fix);
    let mut rt = reopen(&f, rt, 7);
    assert_eq!(offered(&mut rt), fix);
    // The checks pass by the next time, so it has nothing to say.
    rt.update(|s, _| s.closing());
    let mut rt = window(app(&f, 7, |p| p.ci = Ci::Pass), (1440.0, 900.0));
    assert_eq!(offered(&mut rt), "");
    // With one more word it is what the person wrote.
    let mine = format!("{fix} And say why.");
    write(&mut rt, &mine);
    rt.key(KeyEvent::from(Key::Escape));
    rt.update(|s, _| s.closing());
    let mut rt = window(app(&f, 7, |p| p.ci = Ci::Pass), (1440.0, 900.0));
    assert_eq!(offered(&mut rt), mine);
}

#[test]
fn a_draft_waits_for_its_pr_through_pushes_and_absences() {
    let f = Fake::new("o-keep-moved");
    let mut rt = open(&f, 7);
    write(&mut rt, "Say why");
    rt.update(|s, _| s.closing());
    // New commits.
    let mut rt = window(app(&f, 7, |p| p.head_sha = "f".repeat(40)), (1440.0, 900.0));
    assert_eq!(offered(&mut rt), "Say why");
    // It was closed, or left the list, while its request was written.
    let mut i = f.inbox();
    i.pulls.retain(|p| p.number != 7);
    let gone = i.clone();
    rt.update(move |s, _| _ = s.hear(News::Inbox(i.clone())));
    rt.update(|s, _| s.closing());
    // A window without it neither shows the words on another PR nor drops them.
    let mut s = f.app();
    s.hear(News::Inbox(gone));
    let mut rt = window(s, (1440.0, 900.0));
    assert_ne!(offered(&mut rt), "Say why");
    rt.update(|s, _| s.closing());
    assert_eq!(offered(&mut open(&f, 7)), "Say why");
}

/// GitHub's list without a PR.
fn without(f: &Fake, number: u32) -> News {
    let mut i = f.inbox();
    i.pulls.retain(|p| p.number != number);
    News::Inbox(i)
}

fn hear(rt: &mut Rt, news: News) {
    let news = std::cell::Cell::new(Some(news));
    rt.update(move |s, _| _ = s.hear(news.take().unwrap()));
    settled(rt);
}

#[test]
fn a_request_that_arrived_is_no_draft_wherever_its_pr_goes() {
    // It leaves the list once it is reviewed, with evidence from an agent and without.
    for evidence in [false, true] {
        let f = Fake::new(&format!("o-arrived-{evidence}"));
        let mut s = app(&f, 7, |_| ());
        let dir = inbox::folder(&f.0, "acme/shop", 7);
        if evidence {
            crate::cli::add(&["--repo", "acme/shop", "--pr", "7", "--title", "T", "--metric", "Load,2,1,ms"].map(String::from), &f.0).unwrap();
            s.receive(inbox::load_all(&f.0));
            let at = row(&s, 7);
            s.open(at);
        }
        let mut rt = window(s, (1440.0, 900.0));
        let at = rt.state.sel;
        write_and_send(&mut rt, "Say why");
        send_all(&mut rt);
        assert_eq!((sent(&f).len(), rt.state.status[at]), (1, Status::Agent));
        if evidence {
            inbox::keep_there(&dir, &inbox::There { repo: "acme/shop".into(), state: State::Closed, since: inbox::now() }).unwrap();
        }
        hear(&mut rt, without(&f, 7));
        assert_ne!(rt.state.status[at], Status::Agent);
        rt.update(|s, _| s.closing());
        assert!(!f.0.join("drafts.json").exists(), "evidence: {evidence}");
        if !evidence {
            // They ask for another review, with new commits and the window still open.
            push(&mut rt, &f, 7);
            rt.update(move |s, _| s.open(at));
            assert_ne!(offered(&mut rt), "Say why");
        }
    }
}

#[test]
fn deciding_again_offers_what_arrived_without_writing_it_down() {
    let f = Fake::new("o-arrived-again");
    let mut rt = open(&f, 7);
    let at = rt.state.sel;
    write_and_send(&mut rt, "Say why");
    send_all(&mut rt);
    rt.update(move |s, _| {
        s.open(at);
        s.decide_again();
    });
    assert_eq!(offered(&mut rt), "Say why");
    rt.update(|s, _| s.closing());
    assert!(!f.0.join("drafts.json").exists());
    // One for the agent that was taken back is unfinished again.
    let f = Fake::new("o-arrived-undone");
    let mut rt = open(&f, 4);
    write_and_send(&mut rt, "Say why");
    press(&mut rt, "z");
    let mut rt = reopen(&f, rt, 4);
    assert_eq!(offered(&mut rt), "Say why");
}

#[test]
fn approving_after_a_request_that_arrived_does_not_make_it_a_draft() {
    // The approval still waits when the window closes, or was undone.
    for undone in [false, true] {
        let f = Fake::new(&format!("o-arrived-approved-{undone}"));
        let mut rt = open(&f, 7);
        let at = rt.state.sel;
        write_and_send(&mut rt, "Say why");
        send_all(&mut rt);
        rt.update(move |s, _| {
            s.open(at);
            s.decide_again();
        });
        press(&mut rt, "a");
        assert!(rt.state.outbox.last_waiting().is_some());
        if undone {
            press(&mut rt, "z");
            assert!(rt.state.outbox.last_waiting().is_none());
        }
        rt.update(|s, _| s.closing());
        assert!(!f.0.join("drafts.json").exists(), "undone: {undone}");
        assert_eq!(sent(&f).len(), 1);
    }
}

#[test]
fn a_request_nobody_could_confirm_goes_again_in_the_same_words() {
    // The connection is lost, or the app closes before the answer comes.
    for closes in [false, true] {
        let f = Fake::new(&format!("o-unsure-{closes}"));
        f.set(if closes { "slow" } else { "write" }, if closes { "3" } else { "gone" });
        let mut rt = open(&f, 7);
        // The words Twoup offers, as they are.
        let first = offered(&mut rt);
        assert!(!first.is_empty());
        rt.update(|s, _| s.send());
        leave(&mut rt);
        if closes {
            rt.update(|s, _| s.closing());
            let end = Instant::now() + Duration::from_secs(10);
            // The app is gone by then, so it never writes the answer down. Here its thread goes on.
            let answer = inbox::folder(&f.0, "acme/shop", 7).join("decision.json");
            while !answer.exists() {
                assert!(Instant::now() < end);
                thread::sleep(Duration::from_millis(20));
            }
            fs::remove_file(answer).unwrap();
        } else {
            arrive(&mut rt);
            let at = row(&rt.state, 7);
            assert!(why(&rt, at).starts_with("Not confirmed"));
            f.set("mode", "");
            f.set("write", "");
            // Once in the window it was sent from, and then in another one.
            hear(&mut rt, {
                let mut i = f.inbox();
                i.pulls.iter_mut().find(|p| p.number == 7).unwrap().fits = Fits::Conflicts;
                News::Inbox(i)
            });
            rt.update(move |s, _| s.open(at));
            assert_eq!(offered(&mut rt), first);
            rt.update(|s, _| s.closing());
        }
        drop(rt);
        f.set("slow", "0");
        // What is wrong with it is something else by now.
        let mut rt = window(app(&f, 7, |p| p.fits = Fits::Conflicts), (1440.0, 900.0));
        assert_eq!(offered(&mut rt), first, "closes: {closes}");
        rt.update(|s, _| s.send());
        send_all(&mut rt);
        assert_eq!(sent(&f).len(), 1, "it went twice: {:?}", sent(&f));
    }
}

#[test]
fn asking_for_the_captures_again_is_not_a_draft_until_it_is_changed() {
    let f = Fake::new("o-captures");
    let start = || window(app(&f, 7, |p| p.ci = Ci::Pass), (1440.0, 900.0));
    let mut rt = start();
    rt.update(crate::view::ask_captures);
    assert!(rt.state.note.text.starts_with("Send the captures again"));
    rt.update(|s, _| s.closing());
    assert!(!f.0.join("drafts.json").exists());
    let mut rt = start();
    rt.update(crate::view::ask_captures);
    rt.update(|s, _| s.note = rune::TextEdit::new("Send the captures again, in English."));
    rt.update(|s, _| s.closing());
    assert_eq!(offered(&mut start()), "Send the captures again, in English.");
}

#[test]
fn why_it_came_back_is_still_there_after_closing() {
    // GitHub said no, or the connection was lost and nobody knows.
    for (number, key, how, said) in [(4, "m", "405", "Not merged. GitHub said no"), (7, "a", "403", "Not approved. "), (4, "m", "gone", "Not confirmed. The connection"), (7, "a", "gone", "Not confirmed. The connection")] {
        let f = Fake::new(&format!("o-back-{number}-{how}"));
        f.set("write", how);
        let mut rt = open(&f, number);
        press(&mut rt, key);
        send_all(&mut rt);
        let before = why(&rt, row(&rt.state, number));
        assert!(before.starts_with(said), "{before}");
        f.set("mode", "");
        let mut rt = reopen(&f, rt, number);
        let at = rt.state.sel;
        assert_eq!(why(&rt, at), before);
        assert!(rt.presented("came-back").is_some(), "its page says why");
        // Nothing is sent by opening it, and no other row says it.
        wait(&mut rt);
        assert_eq!((sent(&f).len(), rt.state.outbox.orders.len(), rt.state.outbox.returned.len()), (1, 0, 1));
    }
}

#[test]
fn the_notice_that_there_is_no_room_goes_once_there_is() {
    let f = Fake::new("o-room");
    let mut s = app(&f, 7, |_| ());
    let mut i = f.inbox();
    let theirs = i.pulls.iter().find(|p| p.number == 7).unwrap().clone();
    i.pulls.extend((20..25).map(|number| Pull { number, ..theirs.clone() }));
    s.hear(News::Inbox(i));
    for number in 20..24 {
        let at = row(&s, number);
        s.open(at);
        s.queue(Act::Approve, Vec::new(), Vec::new());
    }
    let last = row(&s, 24);
    s.open(last);
    s.queue(Act::Approve, Vec::new(), Vec::new());
    let mut rt = window(s, (1440.0, 900.0));
    assert!(words(&mut rt).contains("4 decisions are on their way"));
    send_all(&mut rt);
    settled(&mut rt);
    assert_eq!(rt.state.sel, last);
    assert!(!words(&mut rt).contains("decisions are on their way"));
}

/// What is written down about why decisions came back.
fn kept_back(f: &Fake) -> String {
    fs::read_to_string(f.0.join(BACK)).unwrap_or_default()
}

/// A window whose merge of #4 GitHub refused, closed.
fn refused(name: &str, how: &str) -> Fake {
    let f = Fake::new(name);
    f.set("write", how);
    let mut rt = open(&f, 4);
    press(&mut rt, "m");
    send_all(&mut rt);
    rt.update(|s, _| s.closing());
    assert!(kept_back(&f).contains("SebastianV75/twoup#4"));
    f
}

#[test]
fn what_came_back_is_forgotten_once_it_is_not_true() {
    // It is tried again and arrives, in the window that opened next.
    for how in ["405", "gone"] {
        let f = refused(&format!("o-over-{how}"), how);
        f.set("write", "");
        f.set("mode", "");
        let mut rt = open(&f, 4);
        press(&mut rt, "m");
        send_all(&mut rt);
        // One that had arrived is found, and not sent again.
        assert_eq!((sent(&f).len(), kept_back(&f).as_str()), (if how == "405" { 2 } else { 1 }, ""), "{how}");
    }
    // New commits: a no was about the ones before, but one that may have arrived may still have.
    for (how, stays) in [("405", false), ("gone", true)] {
        let f = refused(&format!("o-over-push-{how}"), how);
        f.set("mode", "");
        let rt = window(app(&f, 4, |p| p.head_sha = "abc123".into()), (1440.0, 900.0));
        assert_eq!((!why(&rt, rt.state.sel).is_empty(), !kept_back(&f).is_empty()), (stays, stays), "{how}");
    }
    // It was merged or closed: it isn't in the list anymore, also if the window opens with an older one.
    let f = refused("o-over-gone", "gone");
    f.set("mode", "");
    let mut s = f.app();
    let mut old = f.inbox();
    old.read = 1;
    s.hear(News::Inbox(old));
    let at = row(&s, 4);
    assert!(s.outbox.returned[&at].unsure());
    s.hear(without(&f, 4));
    assert!(s.outbox.returned.is_empty() && kept_back(&f).is_empty());
    // The person decided something else about it.
    let f = refused("o-over-local", "405");
    let mut rt = open(&f, 4);
    write_and_send(&mut rt, "Say why");
    assert!(kept_back(&f).is_empty());
}

#[test]
fn a_try_that_is_taken_back_or_closed_keeps_what_the_one_before_said() {
    for undo in [true, false] {
        let f = refused(&format!("o-again-{undo}"), "gone");
        f.set("mode", "");
        let mut rt = open(&f, 4);
        press(&mut rt, "m");
        if undo {
            press(&mut rt, "z");
        }
        let mut rt = reopen(&f, rt, 4);
        assert!(why(&rt, rt.state.sel).starts_with("Not confirmed"), "undo: {undo}");
        wait(&mut rt);
        assert_eq!(sent(&f).len(), 1);
    }
}

#[test]
fn one_that_was_being_sent_when_it_ended_is_not_confirmed() {
    let f = Fake::new("o-ended");
    f.set("slow", "1");
    let mut rt = open(&f, 4);
    press(&mut rt, "m");
    leave(&mut rt);
    assert_eq!(rt.state.outbox.orders[0].stage, Stage::Sending);
    // Without being told that it ends, as when the session does.
    drop(rt);
    let mut old = f.inbox();
    old.read = 1;
    let mut s = f.app();
    s.hear(News::Inbox(old));
    let at = row(&s, 4);
    assert!(s.outbox.returned[&at].unsure() && s.outbox.orders.is_empty());
    // It is a request that arrived: neither a draft nor something that came back.
    let f = Fake::new("o-ended-request");
    f.set("slow", "0.5");
    let mut rt = open(&f, 7);
    write_and_send(&mut rt, "Say why");
    leave(&mut rt);
    rt.update(|s, _| s.closing());
    assert!(sent(&f).len() == 1 && kept_back(&f).is_empty() && !f.0.join("drafts.json").exists());
}

#[test]
fn what_came_back_is_only_about_its_own_pr_and_person() {
    let f = refused("o-mine", "405");
    let mut i = f.inbox();
    i.pulls.iter_mut().find(|p| p.number == 4).unwrap().repo = "acme/twoup".into();
    let mut s = f.app();
    s.hear(News::Inbox(i));
    assert!(s.outbox.returned.is_empty(), "another repository has that number");
    let f = refused("o-other", "405");
    let mut i = f.inbox();
    i.login = "other".into();
    let mut s = f.app();
    s.hear(News::Inbox(i));
    assert!(s.outbox.returned.is_empty(), "another account");
    assert!(!why(&open(&f, 4), row(&open(&f, 4).state, 4)).is_empty(), "it is there for whoever decided");
}

#[test]
fn what_came_back_waits_for_a_pr_that_a_list_left_out() {
    let other = |f: &Fake| {
        let mut i = f.inbox();
        i.login = "other".into();
        i
    };
    let short = |f: &Fake, how: fn(&mut crate::github::Inbox)| {
        let mut i = f.inbox();
        i.pulls.retain(|p| p.number != 4);
        how(&mut i);
        i
    };
    for how in ["405", "gone"] {
        // GitHub left some out, there are more than fit, or another account is signed in.
        for case in ["refused", "more", "account", "account without it"] {
            let f = refused(&format!("o-left-out-{how}-{}", case.replace(' ', "-")), how);
            f.set("mode", "");
            let mut s = f.app();
            s.hear(News::Inbox(f.inbox()));
            let at = row(&s, 4);
            let said = s.outbox.returned[&at].clone();
            s.hear(News::Inbox(match case {
                "refused" => short(&f, |i| i.refused = Some("SAML".into())),
                "more" => short(&f, |i| i.more = 1),
                "account" => other(&f),
                _ => short(&f, |i| i.login = "other".into()),
            }));
            assert!(s.outbox.returned.is_empty(), "{how} {case}: nothing is said meanwhile");
            assert!(kept_back(&f).contains("SebastianV75/twoup#4"), "{how} {case}: it is still written down");
            s.hear(News::Inbox(f.inbox()));
            assert_eq!(s.outbox.returned.get(&row(&s, 4)), Some(&said), "{how} {case}: it is back with its row");
            // A whole list without it does say that it is over.
            s.hear(without(&f, 4));
            assert!(s.outbox.returned.is_empty() && kept_back(&f).is_empty(), "{how} {case}");
        }
    }
}

#[test]
fn a_damaged_or_strange_file_does_not_stop_the_window() {
    for text in ["", "{", "[]", "null", r#"{"SebastianV75/twoup#4":7,"x":{"at":"never"}}"#] {
        let f = Fake::new("o-damaged");
        f.set(BACK, text);
        f.set("write", "405");
        let mut rt = open(&f, 4);
        assert!(rt.state.outbox.returned.is_empty(), "{text}");
        press(&mut rt, "m");
        send_all(&mut rt);
        let rt = reopen(&f, rt, 4);
        assert!(why(&rt, rt.state.sel).starts_with("Not merged"), "{text}");
    }
    // What another version wrote about the others stays.
    let f = Fake::new("o-strange");
    f.set(BACK, r#"{"acme/shop#7":{"new":true}}"#);
    f.set("write", "405");
    let mut rt = open(&f, 4);
    press(&mut rt, "m");
    send_all(&mut rt);
    assert!(kept_back(&f).contains("\"new\": true"));
}
