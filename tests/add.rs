//! `twoup add` as a program of its own, for what happens while it takes the captures.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn twoup(&self, args: &[&str]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_twoup"));
        c.args(args).env("TWOUP_DIR", self.0.join("inbox")).env("TWOUP_BROWSER", self.0.join("browser"));
        c.env("TWOUP_GH", "off").env("TWOUP_T3", "off").env("HOME", &self.0).current_dir(&self.0).output().unwrap()
    }

    fn reply(&self, repo: &str) -> String {
        String::from_utf8(self.twoup(&["reply", "--repo", repo, "--pr", "5"]).stdout).unwrap().trim_end().to_owned()
    }
}

#[test]
fn a_request_that_takes_the_folder_during_the_captures_keeps_it() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-{}", std::process::id())));
    let usual = home.0.join("inbox/acme_my_app-5");
    fs::create_dir_all(&home.0).unwrap();
    fs::write(home.0.join("page.html"), "<p>Pay</p>").unwrap();
    // A browser that takes as long as the person needs to ask for changes in the other repository.
    let browser = format!(
        r#"#!/bin/sh
for a; do case $a in --screenshot=*) cp '{}/assets/icon/twoup.png' "${{a#--screenshot=}}" ;; esac; done
echo '{{"revision":0,"verdict":"changes","requests":["Bigger"],"repo":"acme/my.app"}}' >'{}/decision.json'
"#,
        env!("CARGO_MANIFEST_DIR"),
        usual.display()
    );
    fs::write(home.0.join("browser"), browser).unwrap();
    fs::set_permissions(home.0.join("browser"), fs::Permissions::from_mode(0o755)).unwrap();

    let page = home.0.join("page.html");
    let added = home.twoup(&["add", "--repo", "acme/my_app", "--pr", "5", "--title", "T", "--after", page.to_str().unwrap()]);
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
    let names = |dir: &str| {
        let mut all: Vec<_> = fs::read_dir(home.0.join("inbox").join(dir)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    };
    assert_eq!(names("acme_my_app-5"), ["decision.json"], "nothing of the new one is left there");
    assert_eq!(names("acme,my_app,-5"), ["after-1.png", "story.json"]);
    assert_eq!((home.reply("acme/my_app"), home.reply("acme/my.app")), ("waiting".into(), "changes\nBigger".into()));
}

#[test]
fn captures_do_not_hold_the_answers_lock() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-lock-{}", std::process::id())));
    let inbox = home.0.join("inbox");
    let usual = inbox.join("acme_my_app-5");
    let fifo = home.0.join("captured");
    fs::create_dir_all(&inbox).unwrap();
    fs::write(home.0.join("page.html"), "<p>Pay</p>").unwrap();
    assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let browser = format!(
        r#"#!/bin/sh
for a; do case $a in --screenshot=*) cp '{}/assets/icon/twoup.png' "${{a#--screenshot=}}" ;; esac; done
echo ok >'{}'
"#,
        env!("CARGO_MANIFEST_DIR"),
        fifo.display()
    );
    fs::write(home.0.join("browser"), browser).unwrap();
    fs::set_permissions(home.0.join("browser"), fs::Permissions::from_mode(0o755)).unwrap();

    // Hold answers.lock while `add` runs: the capture must still start and run without waiting.
    let lock = fs::File::options().create(true).truncate(false).write(true).open(inbox.join("answers.lock")).unwrap();
    lock.lock().unwrap();
    let page = home.0.join("page.html");
    let mut c = Command::new(env!("CARGO_BIN_EXE_twoup"));
    c.args(["add", "--repo", "acme/my_app", "--pr", "5", "--title", "T", "--after", page.to_str().unwrap()]);
    c.env("TWOUP_DIR", &inbox).env("TWOUP_BROWSER", home.0.join("browser"));
    c.env("TWOUP_GH", "off").env("TWOUP_T3", "off").env("HOME", &home.0).current_dir(&home.0);
    c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let fifo_read = fifo.clone();
    std::thread::spawn(move || {
        let _ = tx.send(fs::read_to_string(&fifo_read));
    });
    if rx.recv_timeout(std::time::Duration::from_secs(30)).is_err() {
        let _ = child.kill();
        panic!("add held answers.lock before or during the captures");
    }
    // While answers.lock is still held, write a request for the same PR, then release the lock.
    fs::create_dir_all(&usual).unwrap();
    fs::write(usual.join("decision.json"), r#"{"revision":0,"verdict":"changes","requests":["Bigger"],"repo":"acme/my_app"}"#).unwrap();
    drop(lock);

    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "add must refuse after seeing the unread request");
    assert!(String::from_utf8_lossy(&out.stderr).contains("has a request you haven't read"));
    assert_eq!(home.reply("acme/my_app"), "changes\nBigger");
}

#[test]
fn a_request_in_other_capitals_during_the_captures_stops_add() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-case-{}", std::process::id())));
    let asked = home.0.join("inbox/Acme_App-5");
    fs::create_dir_all(&home.0).unwrap();
    fs::write(home.0.join("page.html"), "<p>Pay</p>").unwrap();
    // While `add` takes captures for `acme/app`, the window saves a request for `Acme/App`.
    let browser = format!(
        r#"#!/bin/sh
for a; do case $a in --screenshot=*) cp '{}/assets/icon/twoup.png' "${{a#--screenshot=}}" ;; esac; done
mkdir -p '{}'
echo '{{"revision":0,"verdict":"changes","requests":["Bigger"],"repo":"Acme/App"}}' >'{}/decision.json'
"#,
        env!("CARGO_MANIFEST_DIR"),
        asked.display(),
        asked.display()
    );
    fs::write(home.0.join("browser"), browser).unwrap();
    fs::set_permissions(home.0.join("browser"), fs::Permissions::from_mode(0o755)).unwrap();

    let page = home.0.join("page.html");
    let added = home.twoup(&["add", "--repo", "acme/app", "--pr", "5", "--title", "T", "--after", page.to_str().unwrap()]);
    assert!(
        !added.status.success(),
        "add must refuse after seeing the unread request (stdout: {}, stderr: {})",
        String::from_utf8_lossy(&added.stdout),
        String::from_utf8_lossy(&added.stderr)
    );
    assert!(
        String::from_utf8_lossy(&added.stderr).contains("has a request you haven't read"),
        "stderr: {}",
        String::from_utf8_lossy(&added.stderr)
    );
    let lower = home.twoup(&["reply", "--repo", "acme/app", "--pr", "5"]);
    let upper = home.twoup(&["reply", "--repo", "Acme/App", "--pr", "5"]);
    assert!(lower.status.success(), "reply acme/app failed: {}", String::from_utf8_lossy(&lower.stderr));
    assert!(upper.status.success(), "reply Acme/App failed: {}", String::from_utf8_lossy(&upper.stderr));
    assert_eq!(String::from_utf8(lower.stdout).unwrap().trim_end(), "changes\nBigger");
    assert_eq!(String::from_utf8(upper.stdout).unwrap().trim_end(), "changes\nBigger");
    // No story was written when `add` refused.
    let stories: Vec<_> = fs::read_dir(home.0.join("inbox")).unwrap().flatten().filter(|e| e.path().join("story.json").is_file()).collect();
    assert!(stories.is_empty(), "add must not save story.json when refusing");
    // Once read with `reply`, sending evidence succeeds in the same folder without splitting it.
    let retry = home.twoup(&["add", "--repo", "acme/app", "--pr", "5", "--title", "T", "--metric", "Load,2,1,ms"]);
    assert!(retry.status.success(), "retry add failed: {}", String::from_utf8_lossy(&retry.stderr));
    let dirs: Vec<_> = fs::read_dir(home.0.join("inbox")).unwrap().flatten().filter(|e| e.path().is_dir()).collect();
    assert_eq!(dirs.len(), 1, "one folder for both spellings");
    assert_eq!((home.reply("acme/app"), home.reply("Acme/App")), ("waiting".into(), "waiting".into()));
}

#[test]
fn a_request_in_other_capitals_stops_add_with_a_short_name() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-short-case-{}", std::process::id())));
    let asked = home.0.join("inbox/Acme_App-5");
    fs::create_dir_all(&home.0).unwrap();
    fs::write(home.0.join("page.html"), "<p>Pay</p>").unwrap();
    git(&home.0, &["init", "-q"]);
    git(&home.0, &["remote", "add", "origin", "https://github.com/acme/app.git"]);
    // While `add --repo app` captures, the window saves a request for `Acme/App`.
    let browser = format!(
        r#"#!/bin/sh
for a; do case $a in --screenshot=*) cp '{}/assets/icon/twoup.png' "${{a#--screenshot=}}" ;; esac; done
mkdir -p '{}'
echo '{{"revision":0,"verdict":"changes","requests":["Bigger"],"repo":"Acme/App"}}' >'{}/decision.json'
"#,
        env!("CARGO_MANIFEST_DIR"),
        asked.display(),
        asked.display()
    );
    fs::write(home.0.join("browser"), browser).unwrap();
    fs::set_permissions(home.0.join("browser"), fs::Permissions::from_mode(0o755)).unwrap();

    let page = home.0.join("page.html");
    let added = home.twoup(&["add", "--repo", "app", "--pr", "5", "--title", "T", "--after", page.to_str().unwrap()]);
    assert!(!added.status.success(), "add --repo app must refuse after seeing the unread request");
    assert!(String::from_utf8_lossy(&added.stderr).contains("has a request you haven't read"));
    for repo in ["app", "App", "acme/app", "Acme/App"] {
        let out = home.twoup(&["reply", "--repo", repo, "--pr", "5"]);
        assert!(out.status.success(), "reply {repo} failed: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), "changes\nBigger", "{repo}");
    }
}

#[test]
fn an_approval_in_other_capitals_during_the_captures_keeps_one_folder() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-approve-case-{}", std::process::id())));
    let asked = home.0.join("inbox/Acme_App-5");
    fs::create_dir_all(&home.0).unwrap();
    fs::write(home.0.join("page.html"), "<p>Pay</p>").unwrap();
    // An approval (not a request for changes) arrives in `Acme_App-5` while `add --repo acme/app` captures.
    let browser = format!(
        r#"#!/bin/sh
for a; do case $a in --screenshot=*) cp '{}/assets/icon/twoup.png' "${{a#--screenshot=}}" ;; esac; done
mkdir -p '{}'
echo '{{"revision":0,"verdict":"approved","requests":[],"repo":"Acme/App"}}' >'{}/decision.json'
"#,
        env!("CARGO_MANIFEST_DIR"),
        asked.display(),
        asked.display()
    );
    fs::write(home.0.join("browser"), browser).unwrap();
    fs::set_permissions(home.0.join("browser"), fs::Permissions::from_mode(0o755)).unwrap();

    let page = home.0.join("page.html");
    let added = home.twoup(&["add", "--repo", "acme/app", "--pr", "5", "--title", "T", "--after", page.to_str().unwrap()]);
    assert!(added.status.success(), "add failed: {}", String::from_utf8_lossy(&added.stderr));
    let dirs: Vec<_> = fs::read_dir(home.0.join("inbox")).unwrap().flatten().filter(|e| e.path().is_dir()).collect();
    assert_eq!(dirs.len(), 1, "captures moved into the existing folder without leaving a duplicate");
    assert!(dirs[0].path().join("story.json").is_file() && dirs[0].path().join("after-1.png").is_file());
    assert_eq!((home.reply("acme/app"), home.reply("Acme/App")), ("waiting".into(), "waiting".into()));
}

/// An inbox and the folders agents work in, each a checkout with its remotes.
struct Desk(Home);

impl Desk {
    fn new(name: &str, checkouts: &[(&str, &[(&str, &str)])]) -> Desk {
        let home = Home(std::env::temp_dir().join(format!("twoup-add-{name}-{}", std::process::id())));
        let _ = fs::remove_dir_all(&home.0);
        fs::create_dir_all(home.0.join("inbox")).unwrap();
        for (folder, remotes) in checkouts {
            let at = home.0.join(folder);
            fs::create_dir_all(&at).unwrap();
            let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&at).args(args).status().unwrap().success());
            if !remotes.is_empty() {
                git(&["init", "-q"]);
            }
            for (name, url) in *remotes {
                git(&["remote", "add", name, url]);
            }
        }
        Desk(home)
    }

    fn at(&self, folder: &str) -> PathBuf {
        self.0.0.join("inbox").join(folder)
    }

    fn command(&self, from: &str, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_twoup"));
        c.args(args).env("TWOUP_DIR", self.0.0.join("inbox")).env("TWOUP_GH", "off").env("TWOUP_T3", "off").env("HOME", &self.0.0).current_dir(self.0.0.join(from));
        c
    }

    /// The exit code, the answer and what else it says.
    fn run(&self, from: &str, args: &[&str]) -> (i32, String, String) {
        let o = self.command(from, args).output().unwrap();
        let text = |v| String::from_utf8(v).unwrap().trim_end().to_owned();
        (o.status.code().unwrap(), text(o.stdout), text(o.stderr))
    }

    fn add(&self, from: &str, repo: &str) -> (i32, String, String) {
        self.run(from, &["add", "--repo", repo, "--pr", "5", "--title", "New", "--metric", "Load,2,1,ms"])
    }

    fn reply(&self, from: &str, repo: &str) -> (i32, String, String) {
        self.run(from, &["reply", "--repo", repo, "--pr", "5"])
    }

    /// A story that was already there, with a request about it unless it is empty.
    fn story(&self, folder: &str, repo: &str, request: &str) {
        fs::create_dir_all(self.at(folder)).unwrap();
        let story = format!(r#"{{"repo":"{repo}","pr":5,"title":"Old","ask":"","agent":"a","revision":1,"added":1,"before":null,"after":null,"regions":[],"named":false,"metrics":[{{"name":"Load","before":9.0,"after":1.0,"unit":"ms"}}]}}"#);
        fs::write(self.at(folder).join("story.json"), story).unwrap();
        if !request.is_empty() {
            fs::write(self.at(folder).join("decision.json"), format!(r#"{{"revision":1,"verdict":"changes","requests":["{request}"]}}"#)).unwrap();
        }
    }

    /// A request about a pull request nobody sent evidence for.
    fn asked(&self, folder: &str, repo: &str, request: &str) {
        fs::create_dir_all(self.at(folder)).unwrap();
        fs::write(self.at(folder).join("decision.json"), format!(r#"{{"revision":0,"verdict":"changes","requests":["{request}"],"repo":"{repo}"}}"#)).unwrap();
    }

    /// The story in `folder` was sent from a checkout of `repo`.
    fn owned(&self, folder: &str, repo: &str) {
        let file = self.at(folder).join("story.json");
        let story = fs::read_to_string(&file).unwrap().replacen('{', &format!(r#"{{"owner":"{repo}","#), 1);
        fs::write(file, story).unwrap();
    }

    /// GitHub said that the story in `folder` is of `repo`.
    fn said(&self, folder: &str, repo: &str) {
        fs::write(self.at(folder).join("there.json"), format!(r#"{{"repo":"{repo}","state":"Open","since":1}}"#)).unwrap();
    }

    /// The story in `folder` is the one from before, and nobody read its request.
    fn untouched(&self, folder: &str) {
        let story = fs::read_to_string(self.at(folder).join("story.json")).unwrap();
        assert!(story.contains(r#""title":"Old""#), "{folder}: {story}");
        assert!(!self.at(folder).join("wake.json").exists(), "{folder} was read");
    }

    /// Runs the command that a message says to run, from the same folder.
    fn follow(&self, from: &str, message: &str) -> (i32, String, String) {
        let command = message.split("twoup reply ").nth(1).unwrap_or_else(|| panic!("no command in {message}")).lines().next().unwrap();
        let args: Vec<_> = std::iter::once("reply").chain(command.split(' ')).filter(|a| !["--wait", "600"].contains(a)).collect();
        self.run(from, &args)
    }
}

const ACME: &[(&str, &str)] = &[("origin", "git@github.com:acme/app.git")];
const BETA: &[(&str, &str)] = &[("origin", "https://github.com/beta/app.git")];
const FORK: &[(&str, &str)] = &[("origin", "https://github.com/me/app.git"), ("upstream", "https://github.com/acme/app.git")];

#[test]
fn the_short_and_the_whole_name_are_one_story_in_its_checkout() {
    for (first, second, folder) in [("acme/app", "app", "acme_app-5"), ("app", "acme/app", "app-5"), ("Acme/App", "APP", "Acme_App-5")] {
        for remotes in [ACME, FORK, &[("origin", "git@github-work:acme/app.git")]] {
            let d = Desk::new("one", &[("co", remotes)]);
            // A fork alone doesn't tell where its #5 is. GitHub does.
            list(&d.0, 5, &[("acme/app", "me/app")]);
            // Nothing is there yet, so it is saved by the name the agent gave.
            let (code, said, _) = d.add("co", first);
            assert!(code == 0 && said.contains(&format!("Added {first} #5, revision 1.")), "{said}");
            fs::write(d.at(folder).join("decision.json"), r#"{"revision":1,"verdict":"changes","requests":["Bigger"]}"#).unwrap();
            let (code, _, refused) = d.run("co", &["add", "--repo", second, "--pr", "5", "--metric", "Load,3,1,ms"]);
            assert!(code == 1 && refused.contains("Bigger"), "{first}, {second}: {refused}");
            assert_eq!(d.follow("co", &refused).1, "changes\nBigger");
            assert_eq!(d.reply("co", second), (0, "changes\nBigger".into(), String::new()));
            let (code, said, note) = d.run("co", &["add", "--repo", second, "--pr", "5", "--metric", "Load,3,1,ms"]);
            assert!(code == 0 && note.is_empty() && said.contains(&format!("Added {first} #5, revision 2.")), "{said}{note}");
            assert_eq!(d.follow("co", &said).1, "waiting");
        }
    }
}

#[test]
fn a_folder_that_is_no_repository_proves_nothing() {
    // Sending something of acme from the folder that has all the projects doesn't make every `app` acme's.
    let d = Desk::new("projects", &[("work", &[])]);
    assert_eq!(d.run("work", &["add", "--repo", "acme/app", "--pr", "9", "--title", "T", "--metric", "Load,2,1,ms"]).0, 0);
    d.story("beta_app-5", "beta/app", "For beta");
    assert_eq!(d.reply("work", "app").1, "changes\nFor beta");
    d.story("acme_app-5", "acme/app", "For acme");
    let (code, _, e) = d.reply("work", "app");
    assert!(code == 1 && e.contains("acme/app or beta/app"), "{e}");
    assert_eq!(d.add("work", "app").0, 1);
    d.untouched("acme_app-5");
    // The same when the folder has another repository by now.
    let d = Desk::new("renamed", &[("co", ACME)]);
    assert_eq!(d.run("co", &["add", "--repo", "acme/app", "--pr", "9", "--title", "T", "--metric", "Load,2,1,ms"]).0, 0);
    assert!(Command::new("git").arg("-C").arg(d.0.0.join("co")).args(["remote", "set-url", "origin", "https://github.com/acme/other"]).status().unwrap().success());
    d.story("app-5", "app", "For app");
    let (code, _, e) = d.reply("co", "acme/app");
    assert!(code == 1 && e.contains("note: app #5 has an unread request"), "{e}");
    d.untouched("app-5");
}

#[test]
fn a_fork_is_the_repository_its_pull_requests_go_to() {
    let d = Desk::new("fork", &[("fork", FORK)]);
    d.story("app-5", "app", "For acme");
    let (code, _, e) = d.reply("fork", "me/app");
    assert!(code == 1 && e.contains("me/app #5 is not in the inbox"), "{e}");
    assert!(d.add("fork", "me/app").1.contains("Added me/app #5, revision 1."));
    d.untouched("app-5");
    assert_eq!(d.reply("fork", "app").1, "changes\nFor acme");
    // The same from the folder that did send it.
    let d = Desk::new("fork-sent", &[("fork", FORK)]);
    list(&d.0, 5, &[("acme/app", "me/app")]);
    assert!(d.add("fork", "app").1.contains("Added app #5, revision 1."));
    assert!(d.add("fork", "me/app").1.contains("Added me/app #5, revision 1."));
    // A request without evidence stops the first one.
    let d = Desk::new("fork-asked", &[("fork", FORK)]);
    list(&d.0, 5, &[("acme/app", "me/app")]);
    d.asked("acme_app-5", "acme/app", "Fix the checks");
    let (code, _, e) = d.add("fork", "app");
    assert!(code == 1 && e.contains("Fix the checks"), "{e}");
    assert_eq!(d.follow("fork", &e).1, "changes\nFix the checks");
    assert!(!d.at("app-5").exists() && !d.at("me_app-5").exists());
}

#[test]
fn an_answer_saved_without_an_owner_is_still_read_in_a_fork() {
    let both = [("acme/app", "acme/app"), ("me/app", "me/app")];
    for evidence in [false, true] {
        let d = Desk::new("fork-nobodys", &[("fork", FORK)]);
        list(&d.0, 5, &both);
        d.story("app-5", "app", "Whose?");
        if evidence {
            d.story("acme_app-5", "acme/app", "");
            d.story("me_app-5", "me/app", "");
        }
        // By a whole name it isn't given as that one's, and what it says to run works.
        for whole in ["acme/app", "me/app"] {
            let (code, said, note) = d.reply("fork", whole);
            assert!(code == 2 && said == "waiting", "{whole}: {said}{note}");
            assert!(note.contains("note: app #5 has an unread request"), "{whole}: {note}");
            d.untouched("app-5");
        }
        let note = d.reply("fork", "me/app").2;
        let (code, said, e) = d.follow("fork", &note);
        assert_eq!((code, said.as_str()), (0, "changes\nWhose?"), "{e}");
        assert!(e.contains("nobody knows whether app #5 is of acme/app or of me/app"), "{e}");
        let (_, said, _) = d.run("fork", &["reply", "--repo", "app", "--pr", "5", "--json"]);
        assert!(said.contains(r#""repo":"app""#), "{said}");
    }
}

#[test]
fn what_add_says_to_run_in_a_fork_works_with_evidence_of_both() {
    // A story an earlier version sent as the original's, beside one of the fork.
    let d = Desk::new("fork-both", &[("fork", FORK)]);
    d.story("app-5", "app", "");
    d.owned("app-5", "acme/app");
    d.story("me_app-5", "me/app", "");
    list(&d.0, 5, &[("acme/app", "me/app")]);
    let (code, said, e) = d.add("fork", "app");
    assert!(code == 0 && said.contains("Added app #5, revision 2."), "{said}{e}");
    assert_eq!(d.follow("fork", &said).1, "waiting");
}

#[test]
fn a_repository_that_is_not_on_github_proves_nothing() {
    for url in ["/srv/git/app", "https://gitlab.com/acme/app.git", "https://github.acme.com/acme/app"] {
        let d = Desk::new("elsewhere", &[("co", &[("origin", url)])]);
        assert!(d.add("co", "app").2.contains("Add its owner: --repo OWNER/app"), "{url}");
        d.story("app-5", "app", "");
        d.story("acme_app-5", "acme/app", "For acme");
        let (code, said, note) = d.reply("co", "app");
        assert_eq!((code, said.as_str()), (2, "waiting"), "{url}");
        assert!(note.contains("acme/app #5 has an unread request"), "{url}: {note}");
        d.untouched("acme_app-5");
    }
}

#[test]
fn a_story_known_to_be_of_one_repository_is_nobody_elses() {
    for (request, github) in [("For acme", true), ("", true), ("For acme", false), ("", false)] {
        let d = Desk::new("said", &[("beta", BETA), ("none", &[])]);
        d.story("app-5", "app", request);
        if github {
            // It counts more than the folder it was sent from, which is neither of these.
            d.owned("app-5", "me/app");
            d.said("app-5", "acme/app");
        } else {
            d.owned("app-5", "acme/app");
        }
        let (code, _, e) = d.reply("beta", "app");
        assert!(code == 1 && e.contains("beta/app #5 is not in the inbox; there is acme/app #5"), "{e}");
        // The short name would be the other one's, so this one gets its whole name.
        let (code, said, note) = d.add("beta", "app");
        assert!(code == 0 && said.contains("Added beta/app #5, revision 1."), "{said}");
        assert_eq!(d.follow("beta", &said).1, "waiting");
        d.untouched("app-5");
        assert_eq!(note.is_empty(), request.is_empty(), "{note}");
        if !request.is_empty() {
            // What it says to run works from there too, and is of acme by its name.
            assert_eq!(d.follow("beta", &note).1, "changes\nFor acme");
        }
        assert!(d.add("none", "acme/app").1.contains("Added app #5, revision 2."));
    }
}

#[test]
fn a_short_name_sent_from_one_checkout_is_not_taken_from_another() {
    for (mine, other) in [("acme", "beta"), ("beta", "acme")] {
        for second in ["app".to_owned(), format!("{other}/app")] {
            let d = Desk::new("crossed", &[("acme", ACME), ("beta", BETA)]);
            assert!(d.add(mine, "app").1.contains("Added app #5, revision 1."));
            let request = r#"{"revision":1,"verdict":"changes","requests":["Not yours"]}"#;
            fs::write(d.at("app-5/decision.json"), request).unwrap();
            let before = fs::read(d.at("app-5/story.json")).unwrap();
            let (code, said, e) = d.reply(other, &second);
            assert!(code == 1 && said.is_empty() && e.contains(&format!("--repo {mine}/app --pr 5")), "{e}");
            let (code, said, _) = d.add(other, &second);
            assert!(code == 0 && said.contains(&format!("Added {other}/app #5, revision 1.")), "{said}");
            assert_eq!(fs::read(d.at("app-5/story.json")).unwrap(), before);
            assert!(!d.at("app-5/wake.json").exists());
            // The one that sent it goes on under either name, and it stays its own.
            assert_eq!(d.reply(mine, "app").1, "changes\nNot yours");
            for (n, name) in [format!("{mine}/app"), "app".into()].iter().enumerate() {
                let metric = format!("Load,{},1,ms", n + 3);
                let (_, said, e) = d.run(mine, &["add", "--repo", name, "--pr", "5", "--metric", &metric]);
                assert!(said.contains(&format!("Added app #5, revision {}.", n + 2)), "{said}{e}");
            }
            assert!(fs::read_to_string(d.at("app-5/story.json")).unwrap().contains(&format!(r#""owner": "{mine}/app""#)));
        }
    }
}

#[test]
fn a_fork_keeps_its_story_when_github_says_where_the_pull_request_is() {
    // Without `upstream`, nothing in the fork tells that its pull requests go to acme/app.
    let d = Desk::new("fork-told", &[("fork", &[("origin", "https://github.com/me/app.git")]), ("acme", ACME), ("beta", BETA)]);
    let (_, said, _) = d.add("fork", "app");
    assert!(said.contains("Added app #5, revision 1.") && said.contains("twoup reply --repo app --pr 5"), "{said}");
    let mut wait = d.command("fork", &["reply", "--repo", "app", "--pr", "5", "--wait", "60"]);
    let wait = wait.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    // The window finds the pull request while the agent waits, and then the person answers.
    std::thread::sleep(std::time::Duration::from_secs(1));
    d.said("app-5", "acme/app");
    std::thread::sleep(std::time::Duration::from_secs(1));
    fs::write(d.at("app-5/decision.json"), r#"{"revision":1,"verdict":"changes","requests":["Bigger"]}"#).unwrap();
    // Another repository called the same neither reads it nor writes over it.
    let story = fs::read(d.at("app-5/story.json")).unwrap();
    for name in ["app", "beta/app"] {
        let (code, said, e) = d.reply("beta", name);
        assert!(code == 1 && said.is_empty() && e.contains("--repo acme/app --pr 5"), "{e}");
    }
    let (_, said, _) = d.add("beta", "app");
    assert!(said.contains("Added beta/app #5, revision 1."), "{said}");
    assert_eq!(fs::read(d.at("app-5/story.json")).unwrap(), story);

    let o = wait.wait_with_output().unwrap();
    assert_eq!((o.status.code(), String::from_utf8_lossy(&o.stdout).as_ref()), (Some(0), "changes\nBigger\n"), "{}", String::from_utf8_lossy(&o.stderr));
    let (_, said, e) = d.run("fork", &["add", "--repo", "app", "--pr", "5", "--metric", "Load,3,1,ms"]);
    assert!(said.contains("Added app #5, revision 2.") && said.contains("twoup reply --repo app --pr 5"), "{said}{e}");
    assert_eq!(d.follow("fork", &said).1, "waiting");
    assert!(!d.at("me_app-5").exists() && !d.at("acme_app-5").exists());
    // By the whole name, it is of the repository GitHub says.
    assert_eq!(d.reply("acme", "acme/app").1, "waiting");
    assert!(d.reply("fork", "me/app").2.contains("me/app #5 is not in the inbox"));
}

#[test]
fn the_address_of_a_pull_request_says_whose_a_short_name_is() {
    let d = Desk::new("address", &[("beta", BETA)]);
    d.story("app-5", "app", "For beta");
    d.owned("app-5", "beta/app");
    let which = ["--repo", "app", "--pr", "https://github.com/acme/app/pull/5"];
    let (code, said, e) = d.run("beta", &[&["reply"][..], &which].concat());
    assert!(code == 1 && said.is_empty() && e.contains("acme/app #5 is not in the inbox"), "{said}{e}");
    let (_, said, e) = d.run("beta", &[&["add"][..], &which, &["--title", "New", "--metric", "Load,2,1,ms"]].concat());
    assert!(said.contains("Added acme/app #5, revision 1."), "{said}{e}");
    d.untouched("app-5");
}

#[test]
fn the_pull_request_of_the_branch_says_whose_a_short_name_is() {
    let d = Desk::new("branch", &[("beta", BETA)]);
    d.story("app-5", "app", "For beta");
    d.owned("app-5", "beta/app");
    let bin = d.0.0.join("bin");
    fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(concat!(env!("CARGO_MANIFEST_DIR"), "/src/fixtures/github/gh"), bin.join("gh")).unwrap();
    fs::write(bin.join("view.json"), r#"{"number":5,"title":"New","url":"https://github.com/acme/app/pull/5","state":"OPEN"}"#).unwrap();
    let run = |args: &[&str]| {
        let o = d.command("beta", args).env("TWOUP_GH", bin.join("gh")).output().unwrap();
        (o.status.code(), String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
    };
    let (code, said, e) = run(&["reply", "--repo", "app"]);
    assert!(code == Some(1) && said.is_empty() && e.contains("acme/app #5 is not in the inbox"), "{said}{e}");
    let (_, said, e) = run(&["add", "--repo", "app", "--metric", "Load,2,1,ms"]);
    assert!(said.contains("Added acme/app #5, revision 1."), "{said}{e}");
    d.untouched("app-5");
}

#[test]
fn an_old_story_with_a_short_name_is_of_nobody_known() {
    for (from, whole) in [("acme", "acme/app"), ("beta", "beta/app")] {
        let d = Desk::new("old", &[("acme", ACME), ("beta", BETA)]);
        d.story("app-5", "app", "Whose?");
        let (code, _, e) = d.reply(from, whole);
        assert!(code == 1 && e.contains("note: app #5 has an unread request"), "{e}");
        let (_, said, note) = d.add(from, whole);
        assert!(said.contains(&format!("Added {whole} #5, revision 1.")), "{said}");
        d.untouched("app-5");
        // By its short name it is found as always, and sending more doesn't make it of this checkout.
        assert_eq!(d.follow(from, &note).1, "changes\nWhose?");
        assert!(d.add(from, "app").1.contains("Added app #5, revision 2."));
        assert!(!fs::read_to_string(d.at("app-5/story.json")).unwrap().contains("owner"));
    }
}

#[test]
fn without_proof_each_name_keeps_its_own_and_a_note_tells_of_the_other() {
    let d = Desk::new("unproven", &[("none", &[]), ("acme", ACME)]);
    d.story("app-5", "app", "For app");
    let (code, _, e) = d.reply("none", "acme/app");
    assert!(code == 1 && e.contains("note: app #5 has an unread request"), "{e}");
    let (code, said, note) = d.add("none", "acme/app");
    assert!(code == 0 && said.contains("Added acme/app #5, revision 1."), "{said}");
    d.untouched("app-5");
    assert_eq!(d.follow("none", &note), (0, "changes\nFor app".into(), String::new()));
    // The other way around.
    let d = Desk::new("unproven-short", &[("none", &[]), ("acme", ACME)]);
    d.story("beta_app-5", "beta/app", "For beta");
    let (code, _, e) = d.add("none", "app");
    assert!(code == 1 && e.contains("Add its owner: --repo OWNER/app"), "{e}");
    assert!(!d.at("app-5").exists());
    d.untouched("beta_app-5");
    // Known to be acme's, it never gets what is of beta.
    let d = Desk::new("of-beta", &[("acme", ACME)]);
    d.asked("beta_app-5", "beta/app", "For beta");
    let (code, _, e) = d.reply("acme", "app");
    assert!(code == 1 && e.contains("note: beta/app #5 has an unread request"), "{e}");
    let (code, said, note) = d.add("acme", "app");
    assert!(code == 0 && said.contains("Added app #5") && note.contains("--repo beta/app"), "{said}{note}");
    assert!(!d.at("beta_app-5/wake.json").exists());
}

#[test]
fn a_story_that_was_split_gives_what_was_asked_of_either_part() {
    for asked in ["app", "acme/app"] {
        let d = Desk::new("split", &[("acme", ACME)]);
        d.story("app-5", "app", "In the short one");
        d.owned("app-5", "acme/app");
        d.story("acme_app-5", "acme/app", "In the whole one");
        let (code, _, refused) = d.add("acme", asked);
        assert!(code == 1 && refused.contains("In the whole one"), "{refused}");
        let (_, said, note) = d.reply("acme", asked);
        assert_eq!(said, "changes\nIn the whole one");
        // Read already, so it isn't what stops the next one.
        let (code, _, refused) = d.add("acme", asked);
        assert!(code == 1 && refused.contains("In the short one"), "{refused}");
        assert_eq!(d.follow("acme", &note).1, "changes\nIn the short one");
        assert!(d.add("acme", asked).1.contains("Added acme/app #5, revision 2."));
        assert!(d.at("app-5/story.json").is_file());
    }
    // A request made before the window had the evidence doesn't split it.
    let d = Desk::new("not-split", &[("acme", ACME)]);
    d.story("app-5", "app", "");
    d.said("app-5", "acme/app");
    d.asked("acme_app-5", "acme/app", "Fix the checks");
    assert!(d.add("acme", "acme/app").2.contains("Fix the checks"));
    assert_eq!(d.reply("acme", "acme/app").1, "changes\nFix the checks");
    assert!(d.add("acme", "acme/app").1.contains("Added app #5, revision 2."));
}

#[test]
fn waiting_asks_git_once() {
    let d = Desk::new("git", &[("co", ACME)]);
    d.story("app-5", "app", "");
    let bin = d.0.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let path = std::env::var("PATH").unwrap();
    fs::write(bin.join("git"), format!("#!/bin/sh\necho >>'{0}/asked'\nPATH='{path}' exec git \"$@\"\n", d.0.0.display())).unwrap();
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let o = d.command("co", &["reply", "--repo", "app", "--pr", "5", "--wait", "2"]).env("PATH", format!("{}:{path}", bin.display())).output().unwrap();
    assert_eq!(String::from_utf8(o.stdout).unwrap(), "waiting\n");
    assert_eq!(fs::read_to_string(d.0.0.join("asked")).unwrap().lines().count(), 1);
}

#[test]
fn name_change_during_captures_aborts_without_losing_unread_request() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-changed-{}", std::process::id())));
    let inbox = home.0.join("inbox");
    fs::create_dir_all(&inbox).unwrap();
    fs::write(home.0.join("page.html"), "<p>Pay</p>").unwrap();
    git(&home.0, &["init", "-q"]);
    git(&home.0, &["remote", "add", "origin", "https://github.com/acme/app.git"]);
    // Seed `app-5` proven to be `acme/app` via `there.json`.
    let first = home.twoup(&["add", "--repo", "app", "--pr", "5", "--title", "First", "--metric", "Load,2,1,ms"]);
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let short_dir = inbox.join("app-5");
    fs::write(short_dir.join("there.json"), r#"{"repo":"acme/app","state":"Open","since":1}"#).unwrap();
    let full_dir = inbox.join("acme_app-5");
    // While `add --repo acme/app` takes captures (started on `app-5`), an unread request lands in `app-5`
    // AND `acme_app-5/story.json` appears so re-resolving gives a different name (`acme/app`).
    let browser = format!(
        r#"#!/bin/sh
for a; do case $a in --screenshot=*) cp '{}/assets/icon/twoup.png' "${{a#--screenshot=}}" ;; esac; done
echo '{{"revision":1,"verdict":"changes","requests":["Keep this"]}}' >'{}/decision.json'
mkdir -p '{}'
echo '{{"repo":"acme/app","pr":5,"title":"Other","ask":"","agent":"a","revision":1,"added":1,"before":null,"after":null,"regions":[],"named":false,"metrics":[{{"name":"Load","before":2.0,"after":1.0,"unit":"ms","up":false}}]}}' >'{}/story.json'
"#,
        env!("CARGO_MANIFEST_DIR"),
        short_dir.display(),
        full_dir.display(),
        full_dir.display()
    );
    fs::write(home.0.join("browser"), browser).unwrap();
    fs::set_permissions(home.0.join("browser"), fs::Permissions::from_mode(0o755)).unwrap();

    let page = home.0.join("page.html");
    let added = home.twoup(&["add", "--repo", "acme/app", "--pr", "5", "--title", "Second", "--after", page.to_str().unwrap()]);
    assert!(!added.status.success(), "must abort when resolved name changes during captures");
    assert!(!short_dir.join("after-2.png").exists(), "new capture must be cleaned up");
    let raw = fs::read_to_string(short_dir.join("story.json")).unwrap();
    assert!(raw.contains("\"revision\": 1"), "original story must not be overwritten: {raw}");
    assert_eq!(home.reply("app"), "changes\nKeep this");
}

#[test]
fn a_request_during_captures_stops_short_name_add_beside_one_of_another_owner() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-ambig-{}", std::process::id())));
    let a = home.0.join("inbox/acme_app-5");
    let b = home.0.join("inbox/other_app-5");
    fs::create_dir_all(&home.0).unwrap();
    fs::write(home.0.join("page.html"), "<p>Pay</p>").unwrap();
    git(&home.0, &["init", "-q"]);
    git(&home.0, &["remote", "add", "origin", "https://github.com/other/app.git"]);
    // While `add --repo app` captures, two repos with the same short name get rev-0 requests.
    let browser = format!(
        r#"#!/bin/sh
for a; do case $a in --screenshot=*) cp '{}/assets/icon/twoup.png' "${{a#--screenshot=}}" ;; esac; done
mkdir -p '{}' '{}'
echo '{{"revision":0,"verdict":"changes","requests":["A"],"repo":"acme/app"}}' >'{}/decision.json'
echo '{{"revision":0,"verdict":"changes","requests":["B"],"repo":"other/app"}}' >'{}/decision.json'
"#,
        env!("CARGO_MANIFEST_DIR"),
        a.display(),
        b.display(),
        a.display(),
        b.display()
    );
    fs::write(home.0.join("browser"), browser).unwrap();
    fs::set_permissions(home.0.join("browser"), fs::Permissions::from_mode(0o755)).unwrap();

    let page = home.0.join("page.html");
    let added = home.twoup(&["add", "--repo", "app", "--pr", "5", "--title", "T", "--after", page.to_str().unwrap()]);
    assert!(!added.status.success(), "add must refuse after seeing the unread request");
    let stderr = String::from_utf8_lossy(&added.stderr);
    assert!(stderr.contains("other/app #5 has a request you haven't read") && !stderr.contains("acme/app"), "stderr: {stderr}");
    assert!(!home.0.join("inbox/app-5").exists(), "temp short folder must be cleaned up");
}

/// Runs git in `at`.
fn git(at: &Path, args: &[&str]) {
    assert!(Command::new("git").arg("-C").arg(at).args(args).status().unwrap().success(), "{args:?}");
}

/// Keeps the list the window would have, with #`pr` of each of these made from the other repository named.
fn list(home: &Home, pr: u32, pulls: &[(&str, &str)]) {
    let pulls: Vec<String> = pulls
        .iter()
        .map(|(repo, from)| {
            format!(
                r#"{{"repo":"{repo}","from":"{from}","number":{pr},"head_sha":"abc","title":"T","body":"","author":"me","mine":true,"draft":false,"url":"https://github.com/{repo}/pull/{pr}","opened":0,"additions":0,"deletions":0,"files":0,"ci":"Pass","fits":"Yes","review":"None"}}"#
            )
        })
        .collect();
    let at = home.0.join("inbox/github");
    fs::create_dir_all(&at).unwrap();
    fs::write(at.join("inbox.json"), format!(r#"{{"login":"me","read":1,"pulls":[{}],"more":0,"refused":null,"forks":true}}"#, pulls.join(","))).unwrap();
}

fn stories(home: &Home) -> usize {
    fs::read_dir(home.0.join("inbox")).unwrap().flatten().filter(|e| e.path().join("story.json").is_file()).count()
}

#[test]
fn a_fork_with_its_original_asks_which_of_two_with_the_same_number() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-which-{}", std::process::id())));
    fs::create_dir_all(&home.0).unwrap();
    git(&home.0, &["init", "-q"]);
    git(&home.0, &["remote", "add", "origin", "https://github.com/me/app.git"]);
    git(&home.0, &["remote", "add", "upstream", "https://github.com/acme/app.git"]);
    list(&home, 4, &[("acme/app", "acme/app"), ("me/app", "me/app")]);
    for repo in [&["--repo", "app"][..], &[]] {
        let added = home.twoup(&[&["add", "--pr", "4", "--title", "T", "--metric", "Load,2,1,ms"], repo].concat());
        let said = String::from_utf8_lossy(&added.stderr);
        assert_eq!((added.status.code(), stories(&home)), (Some(1), 0), "it was saved without knowing whose it is: {}", String::from_utf8_lossy(&added.stdout));
        assert!(said.contains("Say which with --repo acme/app or --repo me/app"), "{said}");
    }
    assert!(home.twoup(&["add", "--repo", "me/app", "--pr", "4", "--title", "T", "--metric", "Load,2,1,ms"]).status.success());
}

#[test]
fn a_short_name_outside_its_checkout_asks_for_the_owner() {
    let home = Home(std::env::temp_dir().join(format!("twoup-add-whose-{}", std::process::id())));
    fs::create_dir_all(&home.0).unwrap();
    list(&home, 5, &[("beta/app", "beta/app")]);
    let refused = |what: &str| {
        let added = home.twoup(&["add", "--repo", "app", "--pr", "5", "--title", "T", "--metric", "Load,2,1,ms"]);
        let said = String::from_utf8_lossy(&added.stderr);
        assert_eq!((added.status.code(), stories(&home)), (Some(1), 0), "{what}: it was saved without knowing whose it is: {}", String::from_utf8_lossy(&added.stdout));
        assert!(said.contains("Add its owner: --repo OWNER/app"), "{what}: {said}");
    };
    refused("outside a checkout");
    git(&home.0, &["init", "-q"]);
    git(&home.0, &["remote", "add", "origin", "https://github.com/acme/other.git"]);
    refused("in another repository");
    git(&home.0, &["remote", "set-url", "origin", "https://github.com/beta/app.git"]);
    let added = home.twoup(&["add", "--repo", "app", "--pr", "5", "--title", "T", "--metric", "Load,2,1,ms"]);
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
}

const DOWN: Option<&str> = Some("error connecting to api.github.com");

const ORIGINAL: &[(&str, &str)] = &[("origin", "https://github.com/acme/app.git"), ("mine", "https://github.com/me/app.git")];

impl Desk {
    /// Sends evidence for #5 with a GitHub CLI that has it open in each of `open`, by the name `repo` if one
    /// is given. `fails` is what it says of the others instead of that they don't exist.
    fn add_seeing(&self, from: &str, repo: Option<&str>, open: &[&str], fails: Option<&str>) -> (i32, String, String) {
        let gh = self.0.0.join("gh");
        let why = fails.unwrap_or("GraphQL: Could not resolve to a PullRequest with the number of 5. (repository.pullRequest)");
        let cases: String = open
            .iter()
            .map(|r| format!("*--repo={r}) echo '{{\"number\":5,\"title\":\"T\",\"url\":\"https://github.com/{r}/pull/5\",\"state\":\"OPEN\"}}' ;;\n"))
            .collect();
        fs::write(&gh, format!("#!/bin/sh\ncase \"$*\" in\n{cases}*) echo '{why}' >&2; exit 1 ;;\nesac\n")).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        let mut args = vec!["add", "--pr", "5", "--title", "New", "--metric", "Load,2,1,ms"];
        args.extend(repo.map(|r| ["--repo", r]).iter().flatten());
        let o = self.command(from, &args).env("TWOUP_GH", &gh).output().unwrap();
        let text = |v| String::from_utf8(v).unwrap().trim_end().to_owned();
        (o.status.code().unwrap(), text(o.stdout), text(o.stderr))
    }
}

/// It asked which of the two, and saved nothing.
fn asked_which(d: &Desk, (code, said, e): (i32, String, String)) {
    assert!(code == 1 && e.contains("--repo acme/app") && e.contains("--repo me/app"), "{code}: {said}{e}");
    assert_eq!(stories(&d.0), 0, "{e}");
}

#[test]
fn a_fork_with_its_own_number_that_is_not_listed_yet_asks_which() {
    let d = Desk::new("fork-unlisted", &[("co", FORK)]);
    list(&d.0, 5, &[("acme/app", "me/app")]);
    for repo in [Some("app"), None] {
        asked_which(&d, d.add_seeing("co", repo, &["acme/app", "me/app"], None));
        // Nor when it can't be told whether the fork has one.
        asked_which(&d, d.add_seeing("co", repo, &[], DOWN));
    }
    let (code, said, e) = d.add_seeing("co", Some("me/app"), &["acme/app", "me/app"], None);
    assert!(code == 0 && said.contains("Added me/app #5"), "{said}{e}");
    // Without one of its own, the short name is the original's.
    let d = Desk::new("fork-has-none", &[("co", FORK)]);
    list(&d.0, 5, &[("acme/app", "me/app")]);
    let (code, said, e) = d.add_seeing("co", Some("app"), &["acme/app"], None);
    assert!(code == 0 && said.contains("Added app #5"), "{said}{e}");
}

#[test]
fn a_fork_with_nothing_listed_asks_which_of_two_github_has() {
    let d = Desk::new("fork-none-listed", &[("co", FORK)]);
    list(&d.0, 5, &[]);
    for repo in [Some("app"), None] {
        asked_which(&d, d.add_seeing("co", repo, &["acme/app", "me/app"], None));
        asked_which(&d, d.add_seeing("co", repo, &[], DOWN));
    }
    for (n, open) in [&["acme/app"], &["me/app"]].into_iter().enumerate() {
        let d = Desk::new(&format!("fork-one-open-{n}"), &[("co", FORK)]);
        list(&d.0, 5, &[]);
        let (code, said, e) = d.add_seeing("co", Some("app"), open, None);
        assert!(code == 0 && said.contains("Added app #5"), "{open:?}: {said}{e}");
    }
}

#[test]
fn a_fork_in_another_remote_than_origin_is_not_taken_for_the_original() {
    let d = Desk::new("mine", &[("co", ORIGINAL)]);
    for pulls in [&[("acme/app", "acme/app"), ("me/app", "me/app")][..], &[("me/app", "me/app")]] {
        list(&d.0, 5, pulls);
        asked_which(&d, d.add("co", "app"));
    }
    // Also before the list has the fork's.
    list(&d.0, 5, &[("acme/app", "acme/app")]);
    asked_which(&d, d.add_seeing("co", Some("app"), &["acme/app", "me/app"], None));
    asked_which(&d, d.add_seeing("co", None, &["me/app"], None));
    asked_which(&d, d.add_seeing("co", Some("app"), &[], DOWN));
    let (code, said, e) = d.add("co", "me/app");
    assert!(code == 0 && said.contains("Added me/app #5"), "{said}{e}");
    // A remote of someone who has no #5 changes nothing.
    let d = Desk::new("mine-has-none", &[("co", ORIGINAL)]);
    list(&d.0, 5, &[("acme/app", "acme/app")]);
    let (code, said, e) = d.add_seeing("co", Some("app"), &["acme/app"], None);
    assert!(code == 0 && said.contains("Added app #5"), "{said}{e}");
}

#[test]
fn a_github_cli_that_is_not_signed_in_leaves_the_list_to_go_by() {
    for (n, why) in ["To get started with GitHub CLI, please run:  gh auth login", "gh: To use GitHub CLI in a GitHub Actions workflow, set the GH_TOKEN environment variable."].into_iter().enumerate() {
        let d = Desk::new(&format!("signed-out-{n}"), &[("co", FORK)]);
        list(&d.0, 5, &[("acme/app", "me/app")]);
        let (code, said, e) = d.add_seeing("co", Some("app"), &[], Some(why));
        assert!(code == 0 && said.contains("Added app #5"), "{said}{e}");
    }
}
