//! What an author needs while typing doesn't wait for the check of the story.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout};

use serde_json::{Value, json};

use super::{recv, recv_response, send, start_server_at, unique_tmp_dir};

/// How many files the large story has.
const FILES: usize = 60;
const KNOTS: usize = 10;

/// How soon an author has to have an answer.
const LIMIT: Duration = Duration::from_millis(50);

/// How long after an edit the check of the story starts.
const PAUSE: Duration = Duration::from_millis(200);

/// One file of a story with `files` of them, where each uses others. 60 files are
/// about 80,000 words.
fn part(file: usize, files: usize) -> String {
    let mut text = String::new();
    for knot in 0..KNOTS {
        let _ = write!(
            text,
            "=== k{file}_{knot}(a) ===\n\
             ~ temp t{knot} = a + gold\n\
             Somebody says a few plain words. {{t{knot} > 2: Yes, {{t{knot}}} of them.|No.}}\n"
        );
        for choice in 0..4 {
            let _ = write!(
                text,
                "* [Go {choice}] You walk on for a while and look at the trees and the road.\n  \
                 ~ gold += {choice}\n  \
                 -> k{}_{}({choice})\n",
                (file + choice) % files,
                (knot * 7 + choice) % KNOTS,
            );
        }
        text.push_str("- -> DONE\n");
    }
    text
}

fn is_check_done(message: &Value) -> bool {
    message["method"] == "$/brink/backgroundAnalysisComplete"
}

/// An editor with one file of a story open.
struct Editor {
    root: PathBuf,
    server: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    text: String,
    /// The number of the last request or version of the text.
    count: u64,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.server.kill().ok();
        self.server.wait().ok();
        std::fs::remove_dir_all(&self.root).ok();
    }
}

impl Editor {
    fn open(root: &Path, files: usize) -> Self {
        std::fs::create_dir_all(root).unwrap();
        let mut main = "VAR gold = 1\n".to_owned();
        for file in 0..files {
            let _ = writeln!(main, "INCLUDE f{file}.ink");
            std::fs::write(root.join(format!("f{file}.ink")), part(file, files)).unwrap();
        }
        std::fs::write(root.join("main.ink"), main + "-> k0_0(1)\n").unwrap();
        let config = "[project]\nentry = \"main.ink\"\ndialect = \"brink\"\n";
        std::fs::write(root.join("brink.toml"), config).unwrap();

        let (server, stdin, stdout) = start_server_at(root, None);
        let mut editor = Self {
            root: root.to_owned(),
            server,
            stdin,
            stdout,
            text: part(1, files),
            count: 1,
        };
        editor.wait_for_check();
        let (uri, text) = (editor.uri(), &editor.text);
        let document = json!({"uri": uri, "languageId": "ink", "version": 1, "text": text});
        let params = json!({"textDocument": document});
        editor.tell("didOpen", &params);
        editor.wait_for_check();
        editor
    }

    fn uri(&self) -> String {
        format!("file://{}/f1.ink", self.root.display())
    }

    fn tell(&mut self, method: &str, params: &Value) {
        let method = format!("textDocument/{method}");
        let message = json!({"jsonrpc": "2.0", "method": method, "params": params});
        send(&mut self.stdin, &message);
    }

    fn edit(&mut self) {
        self.count += 1;
        let version = self.count;
        let params = json!({
            "textDocument": {"uri": self.uri(), "version": version},
            "contentChanges": [{"text": format!("{}x{version}\n", self.text)}],
        });
        self.tell("didChange", &params);
    }

    fn ask(&mut self, method: &str, params: &Value) -> u64 {
        self.count += 1;
        let id = self.count;
        let method = format!("textDocument/{method}");
        let mut params = params.clone();
        params["textDocument"] = json!({"uri": self.uri()});
        send(
            &mut self.stdin,
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        id
    }

    fn wait_for_check(&mut self) {
        while !is_check_done(&recv(&mut self.stdout)) {}
    }
}

#[test]
fn answers_come_while_a_large_story_is_checked() {
    let mut editor = Editor::open(&unique_tmp_dir("typing"), FILES);
    // In `-> k2_…(1)`, after the arrow and after the bracket.
    let lines = editor.text.lines().enumerate();
    let mut diverts = lines.filter(|(_, line)| line.trim_start().starts_with("-> k2_"));
    let (line, divert) = diverts.next().unwrap();
    let at = |character: usize| json!({"position": {"line": line, "character": character}});
    let name = at(divert.find('k').unwrap());
    let argument = at(divert.find('(').unwrap() + 1);
    let requests = [
        ("semanticTokens/full", json!({})),
        ("documentSymbol", json!({})),
        ("completion", name.clone()),
        ("signatureHelp", argument),
        ("definition", name),
    ];
    // Whatever else the computer does can make an answer late, but not every time.
    // On a slow computer the check takes longer too, so there it's enough to be
    // well ahead of that.
    let mut late = Vec::new();
    let in_time = (0..5).any(|_| {
        editor.edit();
        std::thread::sleep(PAUSE + Duration::from_millis(30));
        let start = Instant::now();
        editor.edit();
        let mut before = start;
        let mut answers = Vec::new();
        for (method, params) in &requests {
            let id = editor.ask(method, params);
            let (answer, _) = recv_response(&mut editor.stdout, id);
            assert!(!answer["result"].is_null(), "{method}: {answer}");
            answers.push((*method, before.elapsed()));
            before = Instant::now();
        }
        editor.wait_for_check();
        let check = start.elapsed().saturating_sub(PAUSE);
        let limit = LIMIT.max(check / 3);
        let in_time = answers.iter().all(|(_, time)| *time < limit);
        late.push((check, answers));
        in_time
    });
    assert!(in_time, "checks and answers took {late:#?}");
}

/// An edit stops questions about the text before it. They get an answer that
/// says so (`ContentModified`), and the editor asks again.
#[test]
fn a_question_that_an_edit_stops_is_answered() {
    let mut editor = Editor::open(&unique_tmp_dir("stopped"), 4);
    let range = json!({
        "start": {"line": 0, "character": 0},
        "end": {"line": 50, "character": 0},
    });
    for _ in 0..10 {
        let id = editor.ask("inlayHint", &json!({"range": range}));
        editor.edit();
        let (answer, _) = recv_response(&mut editor.stdout, id);
        let is_stopped = answer["error"]["code"] == -32801;
        assert!(is_stopped || answer["result"].is_array(), "{answer}");
    }
}
