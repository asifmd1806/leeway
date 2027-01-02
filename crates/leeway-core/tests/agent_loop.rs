#![allow(clippy::unwrap_used)]

use leeway_core::agent::NO_RESULT;
use leeway_core::item::{Item, Part, ToolStatus};
use leeway_core::plugin::Registry;
use leeway_core::provider::ProviderError;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::util::strip_output_header;
use leeway_core::{Agent, Config, RunStatus};
use serde_json::{json, Value};
use std::sync::Arc;

#[path = "common/scripted_agent.rs"]
mod scripted_agent;
use scripted_agent::{agent, agent_with, bash, enter, fixture, Fixture};

#[test]
fn runs_bash_then_finishes_with_meter_and_files() {
    if !enter("runs_bash_then_finishes_with_meter_and_files") {
        return;
    }
    let f = fixture();
    let (mut a, p, s) = agent(
        &f,
        json!({}),
        vec![call("c1", "bash", bash("echo hello > out.txt; cat out.txt")), reply("Wrote out.txt.")],
    );
    let (status, summary) = a.run("Write hello to out.txt").unwrap();
    assert_eq!(status, RunStatus::Done);
    assert_eq!(summary, "Wrote out.txt.");
    assert_eq!(std::fs::read_to_string(f.work.join("out.txt")).unwrap(), "hello\n");
    let reqs = p.requests();
    assert_eq!(reqs.len(), 2);
    // first message: context block then the task
    let first = reqs[0][0].text();
    assert!(first.starts_with("<context>\n<environment>\nworking directory: "), "{first}");
    assert!(first.ends_with("Write hello to out.txt"));
    // the second call sees the tool result and the meter
    let second = &reqs[1];
    // the result starts with the line naming its full output file and size, then the output
    let out_file = s.outputs_dir().join("t001_c1.txt");
    let header =
        format!("[full output: {}, {} bytes]\n", out_file.display(), std::fs::metadata(&out_file).unwrap().len());
    assert!(
        matches!(&second[2], Item::ToolResult { output, .. } if output.starts_with(&format!("{header}hello\n[exit 0, "))),
        "{:?}",
        second[2]
    );
    assert!(matches!(&second[3], Item::Note { text } if text.starts_with("[harness] turn 1 | context 1,100 tokens")));
    // the prompt names the transcript path and the tool
    let system = p.last_system.lock().unwrap().clone();
    assert!(system.contains(&s.transcript_path().display().to_string()));
    assert!(system.contains("Tool: bash."));
    assert!(system.contains(
        r#"To view an image, add it as a part {"type": "image", "path": "/absolute/path.png"} of a user item to "#
    ));
    assert!(!system.contains("{image_part}"));
    // files on disk
    assert!(std::fs::read_to_string(s.result_path()).unwrap().starts_with("# done\n\nWrote out.txt."));
    let meta = s.load_meta().unwrap();
    assert_eq!(meta.meter.turn, 2);
    assert_eq!(meta.meter.tool_calls, 1);
    assert!(meta.meter.cost_known, "gpt-6-astra has a built-in price");
}

#[test]
fn cost_is_counted_for_known_models() {
    if !enter("cost_is_counted_for_known_models") {
        return;
    }
    let f = fixture();
    let (mut a, _p, _s) = agent(&f, json!({"model": "claude-opus-5-5"}), vec![reply("ok")]);
    a.run("hi").unwrap();
    // 1000 input at $4/M + 100 output at $20/M
    assert!((a.meta.meter.cost_usd - 0.006).abs() < 1e-9);
    assert!(a.meta.meter.cost_known);
}

#[test]
fn spend_limits_stop_the_session() {
    if !enter("spend_limits_stop_the_session") {
        return;
    }
    use leeway_core::spend::{Limits, SpendBook};
    let f = fixture();
    let book = SpendBook::new(f.root.join("spend"));
    // Each call costs $0.006 on this model: the session limit is reached after the second.
    book.save_limits(&Limits { enabled: true, session_usd: Some(0.01), ..Default::default() }).unwrap();
    let (mut a, p, _s) = agent(
        &f,
        json!({"model": "claude-opus-5-5"}),
        vec![call("c1", "bash", bash("true")), call("c2", "bash", bash("true")), reply("never")],
    );
    a.set_spend_book(book.clone());
    let (status, why) = a.run("go").unwrap();
    assert_eq!(status, RunStatus::StoppedMaxCost);
    assert!(why.contains("spend limit of $0.01"), "{why}");
    assert_eq!(p.requests().len(), 2);
    assert!(a.spend_report().reached);
    assert!((a.spend_report().session_usd - 0.012).abs() < 1e-9);
    // No suggestion or title is asked for once a limit is reached.
    assert_eq!(a.suggest_next().unwrap(), None);
    // Turned off, nothing stops it.
    book.save_limits(&Limits { enabled: false, session_usd: Some(0.01), ..Default::default() }).unwrap();
    assert!(a.spend_stop().is_none());
}

#[test]
fn a_context_cap_compacts_before_the_call_that_would_pass_it() {
    if !enter("a_context_cap_compacts_before_the_call_that_would_pass_it") {
        return;
    }
    let f = fixture();
    let (mut a, p, _s) = agent(
        &f,
        json!({"max_context_tokens": 3000, "status_line": false}),
        vec![
            call("c1", "bash", bash("echo small")),
            reply("ok"),
            call("c2", "bash", bash("printf 'x%.0s' $(seq 12000)")),
            reply("the summary"),
            reply("done"),
        ],
    );
    assert_eq!(a.context_cap(), Some(3000));
    assert_eq!(a.run("task").unwrap().0, RunStatus::Done);
    assert_eq!(a.run("next").unwrap().0, RunStatus::Done);
    let reqs = p.requests();
    assert_eq!(reqs.len(), 5, "the second message's big result is summarized before the next call");
    let last = reqs.last().unwrap();
    assert!(last[1].text().contains("the summary"), "{:?}", last[1]);
    assert!(last.len() < reqs[2].len() + 2);
}

#[test]
fn a_message_too_big_for_the_cap_is_shortened_in_what_is_sent() {
    if !enter("a_message_too_big_for_the_cap_is_shortened_in_what_is_sent") {
        return;
    }
    use leeway_core::spend::{Limits, SpendBook};
    let f = fixture();
    let book = SpendBook::new(f.root.join("spend"));
    // The person's cap applies with the spend limit off, and the lower of it and config.json's wins.
    book.save_limits(&Limits { context_tokens: Some(3000), ..Default::default() }).unwrap();
    let (mut a, p, _s) = agent(&f, json!({"max_context_tokens": 100000}), vec![reply("got it"), reply("still here")]);
    a.set_spend_book(book);
    assert_eq!(a.context_cap(), Some(3000));
    // A first message bigger than the cap has nothing older to summarize: its middle is left out of the request.
    let big = format!("START{}END", "x".repeat(14_000));
    let (status, why) = a.run(&big).unwrap();
    assert!(status.ok(), "{why}");
    let sent = p.requests().pop().unwrap();
    let text = sent[0].text();
    assert!(text.len() < 8_000 && text.contains("START") && text.ends_with("xEND"), "{}", text.len());
    let marker = text.lines().find(|l| l.contains("chars truncated; full output: ")).unwrap();
    let path = marker.split("full output: ").nth(1).unwrap().trim_end_matches("]…");
    assert!(std::fs::read_to_string(path).unwrap().ends_with(&big), "the whole message is kept for the model to read");
    // The chat keeps it whole, and the session takes the next message.
    assert!(a.items[0].text().ends_with(&big));
    let (status, why) = a.run("and this?").unwrap();
    assert!(status.ok(), "{why}");
    assert_eq!(p.requests().len(), 2);
}

#[test]
fn a_context_cap_that_cannot_be_kept_stops_the_turn() {
    if !enter("a_context_cap_that_cannot_be_kept_stops_the_turn") {
        return;
    }
    let f = fixture();
    let (mut a, p, s) = agent(&f, json!({"max_context_tokens": 600}), vec![reply("never")]);
    // Even shortened, the message and the instructions don't fit in 600 tokens.
    let (status, why) = a.run(&"x".repeat(14_000)).unwrap();
    assert_eq!(status, RunStatus::ContextFull, "{why}");
    assert!(why.contains("limit of 600 tokens"), "{why}");
    assert!(p.requests().is_empty(), "no call goes over the cap");
    // The transcript says why, so the chat shows it when opened again.
    let saved = s.items().unwrap();
    assert!(saved.iter().any(|i| matches!(i, Item::Note { text } if text == &why)), "{saved:#?}");
}

#[test]
fn edited_transcript_cannot_turn_a_failed_tool_into_a_verified_success() {
    if !enter("edited_transcript_cannot_turn_a_failed_tool_into_a_verified_success") {
        return;
    }
    let f = fixture();
    let (mut a, _p, session) =
        agent(&f, json!({"status_line": false}), vec![call("c1", "bash", bash("exit 7")), reply("failed")]);
    a.run("run a failing command").unwrap();
    let original = session.items().unwrap();
    assert!(original.iter().any(|i| matches!(i, Item::ToolResult { outcome: Some(ToolStatus::Failed), .. })));
    let mut edited = original.clone();
    let result = edited.iter_mut().find(|i| matches!(i, Item::ToolResult { .. })).unwrap();
    if let Item::ToolResult { outcome, duration_s, .. } = result {
        *outcome = Some(ToolStatus::Succeeded);
        *duration_s = Some(999.0);
    }
    std::fs::write(session.transcript_path(), serde_json::to_vec(&json!({"items": edited})).unwrap()).unwrap();
    a.load_transcript_if_edited("test edit");
    assert!(a.items.iter().any(
        |i| matches!(i, Item::ToolResult { outcome: Some(ToolStatus::Failed), duration_s: Some(d), .. } if *d != 999.0)
    ));
    let mut edited = a.items.clone();
    let result = edited.iter_mut().find(|i| matches!(i, Item::ToolResult { .. })).unwrap();
    if let Item::ToolResult { output, outcome, .. } = result {
        *output = "made-up exit 0".into();
        *outcome = Some(ToolStatus::Succeeded);
    }
    std::fs::write(session.transcript_path(), serde_json::to_vec(&json!({"items":edited})).unwrap()).unwrap();
    a.load_transcript_if_edited("modified output");
    assert!(a.items.iter().any(
        |i| matches!(i, Item::ToolResult { output, outcome: None, duration_s: None, .. } if output == "made-up exit 0")
    ));
}

#[test]
fn model_edits_its_transcript_mid_turn() {
    if !enter("model_edits_its_transcript_mid_turn") {
        return;
    }
    let f = fixture();
    // The model's command rewrites transcript.json to just the first message plus a summary note.
    let script = r#"python3 - "$LEEWAY_SESSION/transcript.json" <<'PY'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
d["items"] = d["items"][:1] + [{"type": "note", "text": "my summary of earlier work"}]
json.dump(d, open(p, "w"))
PY"#;
    let (mut a, p, _s) = agent(
        &f,
        json!({"status_line": false}),
        vec![call("c1", "bash", bash("echo noise")), call("c2", "bash", bash(script)), reply("done")],
    );
    a.run("task").unwrap();
    let last = p.requests().pop().unwrap();
    // first message, the summary note, then this turn's call and result were kept, then the harness note
    assert_eq!(last.len(), 5, "{last:#?}");
    assert_eq!(last[1].text(), "my summary of earlier work");
    assert!(matches!(&last[2], Item::ToolCall { call_id, .. } if call_id == "c2"));
    assert!(last[4].text().starts_with("[harness] loaded your edited transcript.json (3 -> 2 items; the 2 items"));
    assert_eq!(a.meta.transcript_edits, 1);
}

#[test]
fn an_edit_after_a_failed_turn_is_used() {
    if !enter("an_edit_after_a_failed_turn_is_used") {
        return;
    }
    let f = fixture();
    let (mut a, p, s) = agent(
        &f,
        json!({"status_line": false}),
        vec![
            call("c1", "bash", bash("true")),
            Err(ProviderError::Http { status: 400, body: "invalid input".into(), retry_after: None }),
            reply("ok"),
        ],
    );
    // run one turn by hand so we can edit between turns
    a.submit("start", vec![]).ok();
    // submit consumed: call c1, then the 400 (no edit pending -> error). Check that path first.
    let reqs = p.requests();
    assert_eq!(reqs.len(), 2);
    // Now the person (or the model) breaks the transcript; the next call is accepted from the script.
    let bad = json!({"items": [{"type": "user", "content": [{"type": "text", "text": "edited"}]}]});
    std::fs::write(s.transcript_path(), bad.to_string()).unwrap();
    let (status, _) = a.submit("again", vec![]).unwrap();
    assert_eq!(status, RunStatus::Replied);
    let last = p.requests().pop().unwrap();
    assert_eq!(last[0].text(), "edited");
}

#[test]
fn rejected_edit_restores_last_good_and_retries() {
    if !enter("rejected_edit_restores_last_good_and_retries") {
        return;
    }
    let f = fixture();
    let (mut a, p, s) = agent(
        &f,
        json!({"status_line": false}),
        vec![
            reply("first"),
            Err(ProviderError::Http { status: 400, body: "messages: bad".into(), retry_after: None }),
            reply("second"),
        ],
    );
    a.submit("one", vec![]).unwrap();
    std::fs::write(s.transcript_path(), r#"{"items": [{"type": "assistant", "text": "orphan"}]}"#).unwrap();
    let (status, reply_text) = a.submit("two", vec![]).unwrap();
    assert_eq!((status, reply_text.as_str()), (RunStatus::Replied, "second"));
    let last = p.requests().pop().unwrap();
    assert_eq!(last[0].text().rsplit('\n').next().unwrap(), "one", "the last accepted transcript is back");
    assert!(last.last().unwrap().text().starts_with("[harness] the API rejected your edited transcript (HTTP 400)"));
}

#[test]
fn retries_rate_limits() {
    if !enter("retries_rate_limits") {
        return;
    }
    let f = fixture();
    let (mut a, p, _s) = agent(
        &f,
        json!({}),
        vec![
            Err(ProviderError::Http { status: 429, body: "slow down".into(), retry_after: Some(0.05) }),
            Err(ProviderError::Network("reset".into())),
            reply("ok"),
        ],
    );
    let (status, _) = a.run("x").unwrap();
    assert_eq!(status, RunStatus::Done);
    assert_eq!(p.requests().len(), 3);
}

#[test]
fn non_retryable_errors_end_the_run() {
    if !enter("non_retryable_errors_end_the_run") {
        return;
    }
    let f = fixture();
    let (mut a, _p, _s) = agent(
        &f,
        json!({}),
        vec![Err(ProviderError::Http {
            status: 400,
            body: "{\"error\": {\"code\": \"context_length_exceeded\"}}".into(),
            retry_after: None,
        })],
    );
    let (status, summary) = a.run("x").unwrap();
    assert_eq!(status, RunStatus::ContextFull);
    assert!(summary.contains("HTTP 400"));
}

#[test]
fn command_hook_blocks_a_call() {
    if !enter("command_hook_blocks_a_call") {
        return;
    }
    let f = fixture();
    let hook = "python3 -c 'import json,sys; e=json.load(sys.stdin); sys.exit(1 if \"rm \" in e[\"args\"][\"command\"] else 0)' || { echo 'no deleting' >&2; exit 1; }";
    let (mut a, p, _s) = agent(
        &f,
        json!({"hooks": {"pre_tool": hook}, "status_line": false}),
        vec![call("c1", "bash", bash("rm -rf something")), call("c2", "bash", bash("echo fine")), reply("ok")],
    );
    a.run("x").unwrap();
    let last = p.requests().pop().unwrap();
    let results: Vec<String> = last
        .iter()
        .filter_map(|i| match i {
            Item::ToolResult { output, .. } => Some(strip_output_header(output).to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(results[0], "bash: blocked by hook: no deleting");
    assert!(last
        .iter()
        .any(|i| matches!(i, Item::ToolResult { call_id, outcome: Some(ToolStatus::Blocked), .. } if call_id == "c1")));
    assert!(results[1].starts_with("fine\n"));
}

#[test]
fn bad_calls_get_explanations() {
    if !enter("bad_calls_get_explanations") {
        return;
    }
    let f = fixture();
    let (mut a, p, _s) = agent(
        &f,
        json!({"status_line": false}),
        vec![
            call("c1", "nope", json!({})),
            call("c2", "bash", json!({"description": "List files"})),
            Ok(leeway_core::Response {
                items: vec![Item::ToolCall {
                    call_id: "c3".into(),
                    name: "bash".into(),
                    arguments: "{not json".into(),
                }],
                ..Default::default()
            }),
            call("c4", "bash", json!({"command": "true", "timeout_s": "soon", "description": "x"})),
            call("c5", "bash", json!({"command": "echo no description"})),
            reply("ok"),
        ],
    );
    a.run("x").unwrap();
    let last = p.requests().pop().unwrap();
    let results: Vec<String> = last
        .iter()
        .filter_map(|i| match i {
            Item::ToolResult { output, .. } => Some(strip_output_header(output).to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(results[0], "unknown tool nope");
    assert!(last
        .iter()
        .any(|i| matches!(i, Item::ToolResult { call_id, outcome: Some(ToolStatus::NotRun), .. } if call_id == "c1")));
    assert_eq!(
        results[1],
        r#"bash: missing or invalid argument(s) command; nothing was run. Received: {"description":"List files"}"#
    );
    assert!(results[2].starts_with("bash: arguments are not valid JSON ("), "{}", results[2]);
    assert!(!results[2].contains("was not run"));
    assert_eq!(results[3], "bash: timeout_s must be a number of seconds; nothing was run");
    // the description is asked for, but a call without one still runs
    assert!(results[4].starts_with("no description\n[exit 0, "), "{}", results[4]);
}

#[test]
fn stops_at_max_turns() {
    if !enter("stops_at_max_turns") {
        return;
    }
    let f = fixture();
    let (mut a, _p, _s) = agent(
        &f,
        json!({"max_turns": 2}),
        vec![call("c1", "bash", bash("true")), call("c2", "bash", bash("true")), call("c3", "bash", bash("true"))],
    );
    let (status, _) = a.run("x").unwrap();
    assert_eq!(status, RunStatus::StoppedMaxTurns);
}

#[test]
fn resume_repairs_calls_without_results() {
    if !enter("resume_repairs_calls_without_results") {
        return;
    }
    let f = fixture();
    let cfg = Config::default();
    let session = Session::create(&f.root, &f.work, &cfg).unwrap();
    let items = json!({"items": [
        {"type": "user", "content": [{"type": "text", "text": "go"}]},
        {"type": "tool_call", "call_id": "c1", "name": "bash", "arguments": "{}"}
    ]});
    std::fs::write(session.transcript_path(), items.to_string()).unwrap();
    let p = ScriptedProvider::new(vec![reply("resumed")]);
    let mut a = Agent::with_provider(cfg.clone(), session, Registry::core(&cfg, &f.work), Box::new(p.clone())).unwrap();
    let (status, _) = a.run("").unwrap();
    assert_eq!(status, RunStatus::Done);
    let sent = &p.requests()[0];
    assert!(matches!(&sent[2], Item::ToolResult { output, .. } if output == NO_RESULT));
    assert!(sent[3].text().contains("1 tool call(s) had no result"));
}

#[test]
fn images_are_read_when_sent_and_project_files_are_listed() {
    if !enter("images_are_read_when_sent_and_project_files_are_listed") {
        return;
    }
    let f = fixture();
    std::fs::write(f.work.join("pic.png"), b"\x89PNG\r\n\x1a\nfake").unwrap();
    std::fs::write(f.work.join("AGENTS.md"), "Use tabs.").unwrap();
    std::fs::create_dir_all(f.work.join(".agents/skills/release")).unwrap();
    std::fs::write(
        f.work.join(".agents/skills/release/SKILL.md"),
        "---\nname: release\ndescription: Cut a release\n---\n",
    )
    .unwrap();
    let (mut a, p, _s) = agent(&f, json!({}), vec![reply("seen")]);
    let img = Part::Image { path: Some("pic.png".into()), data: None, mime: None };
    a.submit("look", vec![img]).unwrap();
    let sent = &p.requests()[0][0];
    let Item::User { content } = sent else { panic!() };
    assert!(matches!(&content[1], Part::Image { data: Some(_), mime: Some(m), .. } if m == "image/png"));
    let text = sent.text();
    assert!(text.contains("<project_instructions path=") && text.contains("Use tabs."));
    assert!(text.contains("- release: Cut a release ("));
    // the transcript keeps the path, not the data
    let Item::User { content } = &a.items[0] else { panic!() };
    assert!(matches!(&content[1], Part::Image { data: None, .. }));
}

#[test]
fn source_folders_are_listed_with_their_agents_md() {
    if !enter("source_folders_are_listed_with_their_agents_md") {
        return;
    }
    let f = fixture();
    let src = f._tmp.path().join("api");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("AGENTS.md"), "Run make check.").unwrap();
    let (mut a, p, _s) = agent(&f, json!({"source_dirs": [src]}), vec![reply("ok")]);
    a.submit("hi", vec![]).unwrap();
    let text = p.requests()[0][0].text();
    assert!(text.contains("source folders (where this project's code lives"), "{text}");
    assert!(text.contains(&format!("\n  {}", src.display())));
    assert!(text.contains("Run make check."));
}

#[test]
fn interrupt_closes_open_calls() {
    if !enter("interrupt_closes_open_calls") {
        return;
    }
    let f = fixture();
    let (mut a, _p, _s) = agent(&f, json!({}), vec![call("c1", "bash", bash("sleep 20")), reply("never")]);
    let cancel = a.cancel_handle();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let t0 = std::time::Instant::now();
    let (status, _) = a.submit("x", vec![]).unwrap();
    assert_eq!(status, RunStatus::Interrupted);
    assert!(t0.elapsed().as_secs() < 10);
    assert!(leeway_core::item::open_calls(&a.items).is_empty());
    assert!(a.items.iter().any(|i| i.text().contains("interrupted by the user")));
}

#[test]
fn streamed_text_reaches_the_observer() {
    if !enter("streamed_text_reaches_the_observer") {
        return;
    }
    let f = fixture();
    let (mut a, _p, _s) = agent(&f, json!({}), vec![reply("Hi there.")]);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let s2 = seen.clone();
    a.set_observer(move |ev| {
        if let leeway_core::Event::Delta { text, reasoning: false } = ev {
            s2.lock().unwrap().push(text.clone());
        }
    });
    let (status, _) = a.submit("hello", vec![]).unwrap();
    assert_eq!(status, RunStatus::Replied);
    assert_eq!(seen.lock().unwrap().join(""), "Hi there.");
}

#[test]
fn undo_restores_transcript_and_files() {
    if !enter("undo_restores_transcript_and_files") {
        return;
    }
    let f = fixture();
    let (mut a, _p, s) = agent(
        &f,
        json!({}),
        vec![reply("Hi."), call("c1", "bash", bash("echo made > made.txt; echo changed > keep.txt")), reply("Done.")],
    );
    std::fs::write(f.work.join("keep.txt"), "original\n").unwrap();
    a.submit("hello", vec![]).unwrap();
    let after_first = a.items.clone();
    a.submit("make a file", vec![]).unwrap();
    assert!(f.work.join("made.txt").exists());
    assert_eq!(a.undo_depth(), 2);
    let undone = a.undo().unwrap().unwrap();
    assert_eq!(undone.text, "make a file");
    assert_eq!(a.items, after_first);
    let on_disk = leeway_core::agent::parse_transcript(&std::fs::read(s.transcript_path()).unwrap()).unwrap();
    assert_eq!(on_disk, after_first);
    if undone.files_note.is_none() {
        assert!(!f.work.join("made.txt").exists(), "a file the turn created is removed");
        assert_eq!(std::fs::read_to_string(f.work.join("keep.txt")).unwrap(), "original\n");
        assert_eq!(undone.files.unwrap().len(), 2);
    }
    let undone = a.undo().unwrap().unwrap();
    assert_eq!(undone.text, "hello");
    assert!(a.items.is_empty());
    assert!(a.undo().unwrap().is_none());
}

#[test]
fn rewind_goes_back_to_before_an_earlier_message() {
    if !enter("rewind_goes_back_to_before_an_earlier_message") {
        return;
    }
    let f = fixture();
    let (mut a, p, s) = agent(
        &f,
        json!({}),
        vec![
            reply("Hi."),
            call("c1", "bash", bash("echo made > made.txt")),
            reply("Made it."),
            reply("Third."),
            call("c2", "bash", bash("echo two > two.txt")),
            reply("Changed."),
        ],
    );
    a.submit("hello", vec![]).unwrap();
    let after_first = a.items.clone();
    a.submit("make a file", vec![]).unwrap();
    a.submit("and a third", vec![]).unwrap();
    assert_eq!(a.undo_depth(), 3);
    let point = a.items.iter().position(|i| i.is_message() && i.text() == "make a file").unwrap();
    assert!(a.rewind(point + 1).is_err(), "only a message of the person's can be gone back to");
    let back = a.rewind(point).unwrap();
    assert_eq!(back.text, "make a file");
    assert_eq!(a.items, after_first, "the message and everything after it are gone");
    assert_eq!(a.undo_depth(), 1, "the checkpoints of the dropped messages go too");
    let on_disk = leeway_core::agent::parse_transcript(&std::fs::read(s.transcript_path()).unwrap()).unwrap();
    assert_eq!(on_disk, after_first);
    if back.files_note.is_none() {
        assert!(!f.work.join("made.txt").exists(), "files go back to before the message");
    }
    a.submit("make two files", vec![]).unwrap();
    let last = p.requests().last().unwrap().clone();
    let said: Vec<String> = last.iter().map(|i| i.text()).collect();
    assert!(said.iter().any(|t| t == "make two files"));
    assert!(
        !said.iter().any(|t| t.contains("make a file") || t.contains("and a third") || t.contains("Made it")),
        "{said:?}"
    );

    // With no checkpoint for it, the transcript is still cut there, and the note says the files stayed.
    std::fs::remove_dir_all(s.state_dir().join("checkpoints")).unwrap();
    let point = a.items.iter().position(|i| i.is_message() && i.text() == "make two files").unwrap();
    let back = a.rewind(point).unwrap();
    assert_eq!(a.items, after_first);
    assert!(back.files_note.unwrap().contains("not put back"), "a tool ran after it, so files may have changed");
}

#[test]
fn automatic_compaction_summarizes_older_items() {
    if !enter("automatic_compaction_summarizes_older_items") {
        return;
    }
    let f = fixture();
    let big = "x".repeat(3000);
    let (mut a, p, _s) = agent(
        &f,
        json!({"compaction": {"threshold_tokens": 500, "keep_recent_chars": 100}}),
        vec![call("c1", "bash", bash(&format!("echo {big}"))), reply("SUMMARY: echoed a long line"), reply("Done.")],
    );
    a.submit("first", vec![]).unwrap();
    let reqs = p.requests();
    assert_eq!(reqs.len(), 3);
    assert!(reqs[1][0].text().contains("<session_so_far>"), "the second call asks for the summary");
    let last = &reqs[2];
    assert!(last[0].text().ends_with("first"), "the first message stays");
    assert!(last[1].text().starts_with(leeway_core::compaction::SUMMARY_HEADER));
    assert!(last[1].text().contains("echoed a long line"));
    assert!(!last.iter().any(|i| i.text().contains(&big)), "the long output is gone");
}

#[test]
fn manual_compaction_and_nothing_to_compact() {
    if !enter("manual_compaction_and_nothing_to_compact") {
        return;
    }
    let f = fixture();
    let (mut a, _p, _s) = agent(
        &f,
        json!({"compaction": {"keep_recent_chars": 10}}),
        vec![reply("One."), reply("Two."), reply("Summary of one.")],
    );
    assert!(a.compact().unwrap().is_none(), "an empty transcript has nothing to compact");
    a.submit("one", vec![]).unwrap();
    a.submit("two", vec![]).unwrap();
    let (before, after) = a.compact().unwrap().unwrap();
    assert!(after < before);
    assert!(a.items[1].text().contains("Summary of one."));
}

#[test]
fn memory_is_read_and_its_changes_are_kept_with_the_session() {
    if !enter("memory_is_read_and_its_changes_are_kept_with_the_session") {
        return;
    }
    let f = fixture();
    let mem = f._tmp.path().join("mem");
    std::fs::create_dir_all(&mem).unwrap();
    std::fs::write(mem.join("MEMORY.md"), "- the person likes small commits").unwrap();
    std::fs::write(f.work.join("AGENTS.md"), "Use tabs.").unwrap();
    let write =
        format!("mkdir -p {0}/topics && echo hi > {0}/topics/rust.md && echo more >> {0}/MEMORY.md", mem.display());
    let (mut a, p, s) = agent(
        &f,
        json!({"memory_dir": mem, "context_window": 100000}),
        vec![call("c1", "bash", bash(&write)), reply("noted")],
    );
    a.submit("remember rust", vec![]).unwrap();
    let text = p.requests()[0][0].text();
    assert!(text.contains(&format!("memory folder: {}", mem.display())), "{text}");
    assert!(text.contains("<memory path=") && text.contains("likes small commits"));
    let changes: Vec<(&str, &str)> = a.meta.memory.iter().map(|c| (c.path.as_str(), c.action.as_str())).collect();
    assert_eq!(changes, vec![("MEMORY.md", "updated"), ("topics/rust.md", "created")]);
    // kept with the session
    assert_eq!(s.load_meta().unwrap().memory.len(), 2);

    let r = leeway_core::activity::report(&a);
    assert_eq!(r.instructions.len(), 1);
    assert!(r.instructions[0].text.contains("Use tabs."));
    assert_eq!(r.memory.changes.len(), 2);
    assert!(r.memory.index.is_some());
    assert_eq!(r.context.window, Some(100000));
    assert!(r.context.used > 0 && r.context.free.unwrap() < 100000);
    assert!(r.context.categories.iter().any(|c| c.key == "messages" && c.tokens > 0));
    assert_eq!(r.context.system_tools[0].name, "bash");
}

#[test]
fn memory_can_be_turned_off() {
    if !enter("memory_can_be_turned_off") {
        return;
    }
    let f = fixture();
    let (mut a, p, _s) = agent(&f, json!({"memory": false}), vec![reply("ok")]);
    a.submit("hi", vec![]).unwrap();
    assert!(!p.requests()[0][0].text().contains("memory folder"));
    assert!(!leeway_core::activity::report(&a).memory.enabled);
}

#[test]
fn hook_stats_are_kept_with_the_turns_reply() {
    if !enter("hook_stats_are_kept_with_the_turns_reply") {
        return;
    }
    let f = fixture();
    let hooks = json!({"pre_tool": "cat >/dev/null", "post_turn": ["cat >/dev/null", "cat >/dev/null"]});
    let (mut a, _p, s) = agent(
        &f,
        json!({"hooks": hooks, "status_line": false}),
        vec![call("c1", "bash", bash("true")), reply("Done."), reply("Again.")],
    );
    a.submit("go", vec![]).unwrap();
    let rows = &a.hook_stats().rows;
    let row = |event: &str| rows.iter().find(|r| r.event == event).cloned();
    assert_eq!(rows.iter().map(|r| r.hook.as_str()).collect::<Vec<_>>(), vec!["config.json hooks"; 2]);
    assert_eq!(row("pre_tool").unwrap().runs, 1);
    // two model calls in the turn, each followed by post_turn
    assert_eq!(row("post_turn").unwrap().runs, 2);
    assert!(row("post_tool").is_none(), "no post_tool commands, so no row");
    assert!(row("on_session_start").is_none());
    let (kept, at) = s.hook_stats(&leeway_core::hooks::reply_key("Done.")).unwrap();
    assert_eq!(kept.rows.len(), 2);
    assert!(at > 0.0);
    a.submit("again", vec![]).unwrap();
    assert_eq!(a.hook_stats().rows.len(), 1, "stats start over each turn");
    assert!(s.hook_stats(&leeway_core::hooks::reply_key("Again.")).is_some());
    assert!(s.hook_stats(&leeway_core::hooks::reply_key("Never said.")).is_none());
}

#[test]
fn fork_at_keeps_the_conversation_up_to_a_reply() {
    if !enter("fork_at_keeps_the_conversation_up_to_a_reply") {
        return;
    }
    let f = fixture();
    let (mut a, _p, s) =
        agent(&f, json!({"status_line": false, "undo_files": false}), vec![reply("One."), reply("Two.")]);
    a.submit("first", vec![]).unwrap();
    let keep = a.items.len();
    a.submit("second", vec![]).unwrap();
    s.save_meta(&leeway_core::session::Meta { title: Some("Plan".into()), ..s.load_meta().unwrap() }).unwrap();
    let fork = s.fork_at(&f.root, keep).unwrap();
    let items = leeway_core::agent::parse_transcript(&std::fs::read(fork.transcript_path()).unwrap()).unwrap();
    assert_eq!(items.len(), keep);
    assert!(matches!(items.last(), Some(Item::Assistant { text }) if text == "One."));
    let meta = fork.load_meta().unwrap();
    assert_eq!(meta.title.as_deref(), Some("Plan (fork)"));
    assert_eq!(meta.forked_from.as_deref(), Some(s.load_meta().unwrap().session_id.as_str()));
    // the original is untouched, and the fork can go on from the kept reply
    let orig = leeway_core::agent::parse_transcript(&std::fs::read(s.transcript_path()).unwrap()).unwrap();
    assert!(orig.len() > keep);
    assert!(s.fork_at(&f.root, orig.len() + 1).is_err());
    // The fork's spending starts at zero: what the original spent stays the original's.
    assert!(s.load_meta().unwrap().meter.turn > 0);
    assert_eq!((meta.meter.turn, meta.meter.cost_usd), (0, 0.0));
}

#[test]
fn fork_before_a_message_gives_it_back_to_send_again() {
    if !enter("fork_before_a_message_gives_it_back_to_send_again") {
        return;
    }
    let f = fixture();
    let (mut a, _p, s) =
        agent(&f, json!({"status_line": false, "undo_files": false}), vec![reply("One."), reply("Two.")]);
    a.submit("first", vec![]).unwrap();
    let before_second = a.items.len();
    a.submit("second", vec![]).unwrap();
    // Before the second message: the first turn only, and the second message's text.
    let (fork, text) = s.fork_before(&f.root, 1).unwrap();
    assert_eq!(text.as_deref(), Some("second"));
    assert_eq!(fork.items().unwrap().len(), before_second);
    // Before the first message: nothing sent yet, and the text without its context block.
    let (fresh, text) = s.fork_before(&f.root, 0).unwrap();
    assert_eq!(text.as_deref(), Some("first"));
    assert!(fresh.items().unwrap().is_empty());
    assert!(!fresh.task_path().exists() && !fresh.last_good_path().exists());
    assert_eq!(fresh.load_meta().unwrap().forked_from.as_deref(), Some(s.load_meta().unwrap().session_id.as_str()));
    // A fork from before the first message starts again: the first message gets the context block.
    let cfg = Config::layered(&[json!({"status_line": false, "undo_files": false})]).unwrap();
    let p2 = ScriptedProvider::new(vec![reply("Again.")]);
    let mut b =
        Agent::with_provider(cfg.clone(), fresh.clone(), Registry::core(&cfg, &f.work), Box::new(p2.clone())).unwrap();
    b.submit("first, changed", vec![]).unwrap();
    let sent = p2.requests()[0][0].text();
    assert!(sent.starts_with("<context>") && sent.ends_with("first, changed"), "{sent}");
    // Past the last message: the whole conversation, and no text.
    let (all, text) = s.fork_before(&f.root, 5).unwrap();
    assert!(text.is_none());
    assert_eq!(all.items().unwrap().len(), s.items().unwrap().len());
}

#[test]
fn a_slash_command_names_a_skill() {
    if !enter("a_slash_command_names_a_skill") {
        return;
    }
    let f = fixture();
    std::fs::create_dir_all(f.work.join(".agents/skills/release")).unwrap();
    std::fs::write(
        f.work.join(".agents/skills/release/SKILL.md"),
        "---\nname: release\ndescription: Cut a release\n---\n",
    )
    .unwrap();
    let (mut a, p, _s) = agent(&f, json!({}), vec![reply("ok"), reply("ok")]);
    a.submit("/release 1.2", vec![]).unwrap();
    let text = p.requests()[0][0].text();
    assert!(
        text.contains("Use the skill \"release\": read ") && text.contains("SKILL.md and follow it.\n\n1.2"),
        "{text}"
    );
    // Not a skill: sent as typed.
    a.submit("/tmp/x is the folder", vec![]).unwrap();
    assert!(p.requests()[1].last().unwrap().text().contains("/tmp/x is the folder"));
}

struct TestGate {
    mode: leeway_core::permission::Mode,
    asked: std::sync::Mutex<Vec<(String, Option<String>)>>,
}

impl leeway_core::permission::Gate for TestGate {
    fn mode(&self) -> leeway_core::permission::Mode {
        self.mode
    }
    fn ask(&self, tool: &str, _args: &Value, reason: Option<&str>) -> Option<String> {
        self.asked.lock().unwrap().push((tool.to_string(), reason.map(str::to_string)));
        Some("the person declined".into())
    }
}

fn gated(
    mode: leeway_core::permission::Mode,
    script: Vec<Result<leeway_core::Response, ProviderError>>,
) -> (Fixture, Agent, ScriptedProvider, std::sync::Arc<TestGate>) {
    let f = fixture();
    let gate = std::sync::Arc::new(TestGate { mode, asked: Default::default() });
    let (a, provider, _) = agent_with(&f, json!({"status_line": false}), script, |reg, _| {
        reg.set_gate(gate.clone());
    });
    (f, a, provider, gate)
}

fn results(p: &ScriptedProvider) -> Vec<String> {
    let last = p.requests().pop().unwrap();
    last.iter()
        .filter_map(|i| match i {
            Item::ToolResult { output, .. } => Some(strip_output_header(output).to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn auto_mode_asks_only_before_destructive_steps() {
    if !enter("auto_mode_asks_only_before_destructive_steps") {
        return;
    }
    use leeway_core::permission::Mode;
    // A plainly destructive command asks without a model check; reading and building run without one.
    let (_f, mut a, p, gate) = gated(
        Mode::Auto,
        vec![
            call("c1", "bash", bash("rm -rf build")),
            call("c2", "bash", bash("echo fine")),
            call("c3", "bash", bash("git status && cargo --version 2>&1 | head -1")),
            reply("ok"),
        ],
    );
    a.run("x").unwrap();
    let r = results(&p);
    assert_eq!(r[0], "bash: not run: the person declined");
    assert!(r[1].starts_with("fine\n"));
    assert_eq!(*gate.asked.lock().unwrap(), vec![("bash".to_string(), Some("It deletes build.".to_string()))]);
    assert_eq!(p.requests().len(), 4, "no model check was made");

    // A command whose words don't settle it gets the check, which asks only when it finds the call destructive.
    let (_f, mut a, p, gate) = gated(
        Mode::Auto,
        vec![
            call("c1", "bash", bash("python3 -c 'print(1)'")),
            reply("SAFE: runs a script"),
            call("c2", "bash", bash("python3 -c 'print(2)'")),
            reply("ASK: wipes the user's database"),
            reply("ok"),
        ],
    );
    a.run("x").unwrap();
    let r = results(&p);
    assert_eq!(r[1], "bash: not run: the person declined");
    assert_eq!(*gate.asked.lock().unwrap(), vec![("bash".to_string(), Some("wipes the user's database".to_string()))]);
}

#[test]
fn auto_mode_lets_a_plain_file_edit_through_even_when_it_couldnt_check() {
    if !enter("auto_mode_lets_a_plain_file_edit_through_even_when_it_couldnt_check") {
        return;
    }
    use leeway_core::permission::{Mode, COULDNT_CHECK};
    // A model that reasons before it answers: the check gets room for that, and the edit runs without asking.
    let (f, mut a, p, gate) = gated(Mode::Auto, vec![
        call("c1", "bash", bash("printf 'hello\\n' > notes.md")),
        reply("<think>Writes notes.md inside the working folder, as asked.</think>\nSAFE: writes the file the request asked for"),
        reply("done"),
    ]);
    a.run("Write hello to notes.md").unwrap();
    assert!(gate.asked.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(f.work.join("notes.md")).unwrap(), "hello\n");
    let check = &p.configs.lock().unwrap()[1];
    assert!(check.max_output_tokens.unwrap() >= 4096);

    // The check's model call fails: a command whose words show nothing destructive still runs.
    let (f, mut a, _p, gate) = gated(
        Mode::Auto,
        vec![
            call("c1", "bash", bash("printf 'hello\\n' > notes.md")),
            Err(ProviderError::Other("no API key".into())),
            reply("ok"),
        ],
    );
    a.run("x").unwrap();
    assert!(gate.asked.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(f.work.join("notes.md")).unwrap(), "hello\n");

    // Another tool, whose effects its arguments don't show, is put to the person, saying the check couldn't run.
    let (_f, mut a, _p, gate) = with_tool(
        Mode::Auto,
        Arc::new(Post),
        vec![call("c1", "post", json!({})), Err(ProviderError::Other("no API key".into())), reply("ok")],
    );
    a.run("x").unwrap();
    let asked = gate.asked.lock().unwrap();
    assert_eq!(asked[0].1.as_deref(), Some(format!("{COULDNT_CHECK}the model call failed (no API key)").as_str()));
}

#[test]
fn ask_and_bypass_modes() {
    if !enter("ask_and_bypass_modes") {
        return;
    }
    use leeway_core::permission::Mode;
    // Ask: reads run; a change waits for the person.
    let (_f, mut a, p, gate) = gated(
        Mode::Ask,
        vec![call("c1", "bash", bash("echo hi")), call("c2", "bash", bash("printf x > out.txt")), reply("ok")],
    );
    a.run("x").unwrap();
    let r = results(&p);
    assert!(r[0].starts_with("hi\n"));
    assert_eq!(r[1], "bash: not run: the person declined");
    assert_eq!(gate.asked.lock().unwrap().len(), 1);

    let (_f, mut a, p, gate) = gated(Mode::Bypass, vec![call("c1", "bash", bash("rm -f nothing.txt")), reply("ok")]);
    a.run("x").unwrap();
    assert!(!results(&p)[0].contains("not run"), "{:?}", results(&p));
    assert!(gate.asked.lock().unwrap().is_empty());
}

#[test]
fn the_sessions_own_bookkeeping_never_asks() {
    if !enter("the_sessions_own_bookkeeping_never_asks") {
        return;
    }
    use leeway_core::permission::Mode;
    for mode in [Mode::Auto, Mode::Ask] {
        let (_f, mut a, p, gate) =
            with_tool(mode, Arc::new(Bookkeeping), vec![call("c1", "note", json!({})), reply("ok")]);
        a.run("x").unwrap();
        assert!(results(&p)[0].starts_with("noted"));
        assert!(gate.asked.lock().unwrap().is_empty(), "{mode:?}");
        assert_eq!(p.requests().len(), 2, "no model check was made");
    }
}

/// A tool that sends something out: its arguments don't show what it changes.
struct Post;

impl leeway_core::tool::Tool for Post {
    fn spec(&self) -> leeway_core::tool::ToolSpec {
        leeway_core::tool::ToolSpec {
            name: "post".into(),
            description: String::new(),
            parameters: json!({"type": "object"}),
        }
    }
    fn call(&self, _args: &Value, _ctx: &leeway_core::tool::ToolContext<'_>) -> Result<String, String> {
        Ok("posted".into())
    }
}

/// A tool that only keeps the session's own notes.
struct Bookkeeping;

impl leeway_core::tool::Tool for Bookkeeping {
    fn spec(&self) -> leeway_core::tool::ToolSpec {
        leeway_core::tool::ToolSpec {
            name: "note".into(),
            description: String::new(),
            parameters: json!({"type": "object"}),
        }
    }
    fn call(&self, _args: &Value, _ctx: &leeway_core::tool::ToolContext<'_>) -> Result<String, String> {
        Ok("noted".into())
    }
    fn harmless(&self, _args: &Value) -> bool {
        true
    }
}

fn with_tool(
    mode: leeway_core::permission::Mode,
    tool: Arc<dyn leeway_core::tool::Tool>,
    script: Vec<Result<leeway_core::Response, ProviderError>>,
) -> (Fixture, Agent, ScriptedProvider, Arc<TestGate>) {
    let f = fixture();
    let gate = Arc::new(TestGate { mode, asked: Default::default() });
    let (a, provider, _) = agent_with(&f, json!({"status_line": false}), script, |reg, _| {
        reg.set_gate(gate.clone());
        reg.add_tool(tool);
    });
    (f, a, provider, gate)
}

fn sandboxed(
    mode: leeway_core::permission::Mode,
    script: Vec<Result<leeway_core::Response, ProviderError>>,
) -> (Fixture, Agent, ScriptedProvider, std::sync::Arc<TestGate>) {
    let f = fixture();
    let cfg = json!({"status_line": false, "sandbox": {"enabled": true, "preset": "custom", "filesystem": {"write": ["{workdir}", "{session_tmp}"]}}});
    let gate = std::sync::Arc::new(TestGate { mode, asked: Default::default() });
    let (a, provider, _) = agent_with(&f, cfg, script, |reg, _| {
        reg.set_gate(gate.clone());
    });
    (f, a, provider, gate)
}

#[test]
fn the_sandbox_keeps_writes_in_the_session_folders_and_escapes_need_the_person() {
    if !enter("the_sandbox_keeps_writes_in_the_session_folders_and_escapes_need_the_person") {
        return;
    }
    use leeway_core::permission::Mode;
    if leeway_core::sandbox::sb::backend().is_err() {
        return;
    }
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("x.txt");
    let escape = json!({"command": "echo hi", "description": "test", "outside_sandbox": true});
    let (f, mut a, p, gate) = sandboxed(
        Mode::Bypass,
        vec![
            call("c1", "bash", bash("echo a > in.txt")),
            call("c2", "bash", bash(&format!("echo b > {}", target.display()))),
            call("c3", "bash", escape.clone()),
            reply("ok"),
        ],
    );
    a.run("x").unwrap();
    let r = results(&p);
    assert!(r[0].starts_with("[exit 0"), "{r:?}");
    assert!(f.work.join("in.txt").is_file());
    assert!(r[1].contains("[sandbox] blocked: write to"), "{r:?}");
    assert!(!target.exists());
    // Bypass keeps the sandbox: a command can't leave it, and nobody is asked.
    assert!(r[2].starts_with("bash: not run: commands can't leave the sandbox"), "{r:?}");
    assert!(gate.asked.lock().unwrap().is_empty());
    let first = &p.requests()[0];
    let context = format!("{first:?}");
    assert!(context.contains("sandbox: "), "the model is told about the sandbox");

    // In the other modes the person decides about leaving it, without the Auto check.
    let (_f, mut a, p, gate) = sandboxed(Mode::Auto, vec![call("c1", "bash", escape), reply("ok")]);
    a.run("x").unwrap();
    assert_eq!(results(&p)[0], "bash: not run: the person declined");
    let asked = gate.asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.as_deref().unwrap().contains("outside the sandbox"), "{asked:?}");
}

/// A tool that writes over a file: it asks first whenever the file is there.
struct Overwrite;

impl leeway_core::tool::Tool for Overwrite {
    fn spec(&self) -> leeway_core::tool::ToolSpec {
        leeway_core::tool::ToolSpec {
            name: "overwrite".into(),
            description: String::new(),
            parameters: json!({"type": "object"}),
        }
    }
    fn call(&self, _args: &Value, _ctx: &leeway_core::tool::ToolContext<'_>) -> Result<String, String> {
        Ok("written".into())
    }
    fn asks_first(&self, _args: &Value, workdir: &std::path::Path) -> Option<String> {
        workdir.join("cut.mp4").exists().then(|| "It writes over cut.mp4.".to_string())
    }
}

fn with_overwrite(mode: leeway_core::permission::Mode) -> (Fixture, Agent, ScriptedProvider, std::sync::Arc<TestGate>) {
    let f = fixture();
    std::fs::write(f.work.join("cut.mp4"), "x").unwrap();
    let gate = std::sync::Arc::new(TestGate { mode, asked: Default::default() });
    let script = vec![call("c1", "overwrite", json!({})), reply("ok")];
    let (a, provider, _) = agent_with(&f, json!({"status_line": false}), script, |reg, _| {
        reg.set_gate(gate.clone());
        reg.add_tool(std::sync::Arc::new(Overwrite));
    });
    (f, a, provider, gate)
}

#[test]
fn a_call_that_asks_first_waits_even_in_auto_mode() {
    if !enter("a_call_that_asks_first_waits_even_in_auto_mode") {
        return;
    }
    use leeway_core::permission::Mode;
    // Auto: asked with the tool's own reason, and no check is made.
    let (_f, mut a, p, gate) = with_overwrite(Mode::Auto);
    a.run("x").unwrap();
    assert_eq!(results(&p)[0], "overwrite: not run: the person declined");
    assert_eq!(
        *gate.asked.lock().unwrap(),
        vec![("overwrite".to_string(), Some("It writes over cut.mp4.".to_string()))]
    );
    assert_eq!(p.requests().len(), 2);

    // Bypass runs it.
    let (_f, mut a, p, gate) = with_overwrite(Mode::Bypass);
    a.run("x").unwrap();
    assert!(results(&p)[0].starts_with("written"));
    assert!(gate.asked.lock().unwrap().is_empty());
}

#[test]
fn a_message_sent_during_a_turn_is_answered_first() {
    if !enter("a_message_sent_during_a_turn_is_answered_first") {
        return;
    }
    let f = fixture();
    let (mut a, p, _s) = agent(&f, json!({}), vec![reply("Hi. It's Tuesday.")]);
    a.steer_handle().lock().unwrap().push("also tell me the day".into());
    a.submit("Say hi", vec![]).unwrap();
    let first = &p.requests()[0];
    let n = first.len();
    assert!(
        matches!(&first[n - 2], Item::Note { text } if *text == leeway_core::agent::steered_note()),
        "{:?}",
        first[n - 2]
    );
    assert_eq!(first[n - 1].text(), "also tell me the day");
    assert!(a.steer_handle().lock().unwrap().is_empty());
}

#[test]
fn a_sent_message_is_kept_with_the_session_until_taken_in() {
    if !enter("a_sent_message_is_kept_with_the_session_until_taken_in") {
        return;
    }
    let f = fixture();
    let (mut a, p, s) = agent(&f, json!({}), vec![reply("Hi. It's Tuesday.")]);
    a.sender().send("also tell me the day");
    a.sender().send("and the date");
    assert_eq!(s.sent(), vec!["also tell me the day".to_string(), "and the date".to_string()]);
    a.submit("Say hi", vec![]).unwrap();
    let first = &p.requests()[0];
    let n = first.len();
    assert_eq!(first[n - 2].text(), "also tell me the day");
    assert_eq!(first[n - 1].text(), "and the date");
    assert!(s.sent().is_empty());
    let saved: Vec<String> = s.items().unwrap().iter().map(|i| i.text()).collect();
    assert!(saved.iter().any(|t| t == "and the date"), "{saved:?}");
}

#[test]
fn messages_left_by_a_stopped_program_join_the_conversation() {
    if !enter("messages_left_by_a_stopped_program_join_the_conversation") {
        return;
    }
    let f = fixture();
    let (mut a, _p, s) = agent(&f, json!({}), vec![reply("Hi.")]);
    a.submit("Say hi", vec![]).unwrap();
    s.save_sent(&["one".to_string(), "two".to_string()]);
    drop(a);
    let cfg = Config::layered(&[json!({})]).unwrap();
    let reg = Registry::core(&cfg, &f.work);
    let b = Agent::with_provider(cfg, s.clone(), reg, Box::new(ScriptedProvider::new(vec![]))).unwrap();
    let texts: Vec<String> = s.items().unwrap().iter().map(|i| i.text()).collect();
    assert_eq!(&texts[texts.len() - 2..], ["one", "two"]);
    assert!(s.sent().is_empty());
    assert!(b.next_sent().is_none());
}

#[test]
fn sent_messages_after_a_turn_come_out_one_at_a_time() {
    if !enter("sent_messages_after_a_turn_come_out_one_at_a_time") {
        return;
    }
    let f = fixture();
    let (a, _p, s) = agent(&f, json!({}), vec![]);
    a.sender().send("first");
    a.sender().send("second");
    assert_eq!(a.next_sent().as_deref(), Some("first"));
    assert_eq!(s.sent(), vec!["second".to_string()]);
    assert_eq!(a.next_sent().as_deref(), Some("second"));
    assert!(s.sent().is_empty());
}

/// One moment a hook saw: the event, its detail, what it was told, the tool call's id and how many model calls ran
/// before it.
type Seen = (String, String, leeway_core::hooks::HookInfo, Option<String>, usize);

/// Every moment a hook sees, with what it was told then.
#[derive(Default)]
struct Recorder {
    seen: std::sync::Mutex<Vec<Seen>>,
    provider: std::sync::Mutex<Option<ScriptedProvider>>,
}

impl Recorder {
    fn note(&self, event: &str, detail: &str, info: &leeway_core::hooks::HookInfo, tool_use_id: Option<&str>) {
        let calls = self.provider.lock().unwrap().as_ref().map_or(0, |p| p.requests().len());
        self.seen.lock().unwrap().push((
            event.into(),
            detail.into(),
            info.clone(),
            tool_use_id.map(str::to_string),
            calls,
        ));
    }
    fn events(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(|s| s.0.clone()).collect()
    }
    fn first(&self, event: &str) -> (String, String, leeway_core::hooks::HookInfo, Option<String>, usize) {
        self.seen.lock().unwrap().iter().find(|s| s.0 == event).cloned().unwrap()
    }
}

impl leeway_core::hooks::Hook for Recorder {
    fn name(&self) -> String {
        "recorder".into()
    }
    fn on_session_start(&self, ev: &leeway_core::hooks::SessionEvent<'_>) {
        self.note("start", "", ev.info, None);
    }
    fn on_user_prompt(&self, ev: &leeway_core::hooks::SessionEvent<'_>, prompt: &str) {
        self.note("prompt", prompt, ev.info, None);
    }
    fn pre_tool(&self, ev: &leeway_core::hooks::ToolEvent<'_>) -> Option<String> {
        self.note("pre_tool", ev.tool, ev.info, ev.tool_use_id);
        None
    }
    fn post_tool(&self, ev: &leeway_core::hooks::ToolEvent<'_>, o: &leeway_core::hooks::ToolOutcome<'_>) {
        assert!(o.duration_s >= 0.0);
        self.note("post_tool", ev.tool, ev.info, ev.tool_use_id);
    }
    fn post_turn(&self, ev: &leeway_core::hooks::TurnEvent<'_>) {
        self.note("post_turn", "", ev.info, None);
    }
    fn on_session_end(&self, ev: &leeway_core::hooks::SessionEvent<'_>, reason: &str) {
        self.note("end", reason, ev.info, None);
    }
}

fn recorded(
    mode: Option<leeway_core::permission::Mode>,
    script: Vec<Result<leeway_core::Response, ProviderError>>,
) -> (Fixture, Agent, ScriptedProvider, Session, std::sync::Arc<Recorder>) {
    let f = fixture();
    let rec = std::sync::Arc::new(Recorder::default());
    let (a, provider, session) =
        agent_with(&f, json!({"status_line": false, "model": "claude-opus-5-5"}), script, |reg, provider| {
            *rec.provider.lock().unwrap() = Some(provider.clone());
            reg.add_hook(rec.clone());
            if let Some(mode) = mode {
                reg.set_gate(std::sync::Arc::new(TestGate { mode, asked: Default::default() }));
            }
        });
    (f, a, provider, session, rec)
}

#[test]
fn hooks_see_every_moment_with_the_sessions_details() {
    if !enter("hooks_see_every_moment_with_the_sessions_details") {
        return;
    }
    use leeway_core::permission::Mode;
    let (_f, mut a, p, s, rec) = recorded(Some(Mode::Bypass), vec![call("c1", "bash", bash("true")), reply("Done.")]);
    a.submit("hello", vec![]).unwrap();
    p.push(vec![reply("Again.")]);
    a.submit("again", vec![]).unwrap();
    a.end_session("prompt_input_exit");
    a.end_session("other");
    assert_eq!(
        rec.events(),
        vec!["start", "prompt", "pre_tool", "post_tool", "post_turn", "post_turn", "prompt", "post_turn", "end"]
    );
    // The person's message reaches the hooks before the model is called.
    let (_, text, info, _, calls) = rec.first("prompt");
    assert_eq!((text.as_str(), calls), ("hello", 0));
    assert_eq!((info.context_input_tokens, info.cache_creation_tokens), (None, None), "no model call yet");
    let again = rec.seen.lock().unwrap().iter().filter(|s| s.0 == "prompt").nth(1).cloned().unwrap();
    assert_eq!((again.1.as_str(), again.4), ("again", 2));
    assert_eq!((again.2.context_input_tokens, again.2.cache_creation_tokens), (Some(1000), Some(0)));
    // Tool events carry the model's call id and count the session's tool calls.
    for event in ["pre_tool", "post_tool"] {
        let (_, tool, info, id, _) = rec.first(event);
        assert_eq!((tool.as_str(), id.as_deref(), info.tool_call_seq), ("bash", Some("c1"), 1));
        assert_eq!(info.transcript_path, Some(s.transcript_path()));
        assert_eq!(info.mode, Some(Mode::Bypass));
        assert_eq!(info.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(info.provider.as_deref(), Some("scripted"));
    }
    assert_eq!(rec.first("start").2.tool_call_seq, 0);
    let (_, reason, info, _, _) = rec.first("end");
    assert_eq!((reason.as_str(), info.tool_call_seq), ("prompt_input_exit", 1));
    // Ended once; dropping the agent doesn't end it again.
    drop(a);
    assert_eq!(rec.events().iter().filter(|e| *e == "end").count(), 1);
}

#[test]
fn a_dropped_agent_ends_its_session_once() {
    if !enter("a_dropped_agent_ends_its_session_once") {
        return;
    }
    let (_f, mut a, _p, _s, rec) = recorded(None, vec![reply("ok")]);
    a.run("go").unwrap();
    assert_eq!(rec.first("prompt").1, "go");
    assert_eq!(rec.first("prompt").2.mode, None, "no gate: every call runs");
    drop(a);
    assert_eq!(rec.first("end").1, "other");
    assert_eq!(rec.events().iter().filter(|e| *e == "end").count(), 1);
    // An agent the person never wrote to has no session to end.
    let (_f, a, _p, _s, rec) = recorded(None, vec![]);
    drop(a);
    assert!(rec.events().is_empty());
}
