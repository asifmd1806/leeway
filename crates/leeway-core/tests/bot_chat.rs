//! A bot's chat: its sessions are told who the bot is (purpose, how to work, the other bots), a thread of its chat
//! gets the short version, and the chat starts with the bot's greeting before the person writes.
#![allow(clippy::unwrap_used)]

use leeway_core::bot::{self, Persona};
use leeway_core::config::Config;
use leeway_core::item::Item;
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{reply, ScriptedProvider};
use leeway_core::Agent;
use serde_json::json;

fn scout() -> Persona {
    Persona {
        name: "Scout".into(),
        purpose: "Watches Acme's pricing page.\nDon't email anyone.".into(),
        others: vec![("Ledger".into(), "Files my receipts.".into()), ("Far".into(), "Runs on the build box.".into())],
        elsewhere: vec!["Far".into()],
        primary: false,
    }
}

#[test]
fn the_prompt_says_who_the_bot_is() {
    let chat = bot::prompt_block(&scout(), false);
    assert!(chat.contains("You are Scout, a bot"));
    assert!(chat.contains("Your purpose, in their words: Watches Acme's pricing page. Don't email anyone."));
    assert!(chat.contains("start_thread"));
    // It talks like a person, typed or spoken: no Markdown, even when asked.
    assert!(
        chat.contains("Talk the way people talk") && chat.contains("no Markdown") && chat.contains("even if asked")
    );
    assert!(!bot::prompt_block(&scout(), true).contains("no Markdown"));
    assert!(chat.contains("- Ledger: Files my receipts."));
    // It sends the others work with message_bot, but not a bot on another computer.
    assert!(chat.contains("message_bot"));
    assert!(chat.contains("- Far (on another computer): Runs on the build box."));
    // It checks the other bots before doing the work itself or starting a task, and reads them before its rules.
    assert!(chat.contains("Check the other bots first"));
    assert!(chat.find("- Ledger:").unwrap() < chat.find("Check the other bots first").unwrap());
    // A task is for longer work, not a quick question.
    assert!(chat.contains("about five tool calls") && chat.contains("never start one for a quick question"));
    assert!(!chat.contains("primary bot"));
    let primary = bot::prompt_block(&Persona { primary: true, ..scout() }, false);
    assert!(primary.contains("You are the person's primary bot") && primary.contains("sending it to the right bot"));
    let alone = bot::prompt_block(&Persona { others: vec![], elsewhere: vec![], ..scout() }, false);
    assert!(!alone.contains("other bots") && !alone.contains("message_bot"));
    let primary_alone =
        bot::prompt_block(&Persona { primary: true, others: vec![], elsewhere: vec![], ..scout() }, false);
    assert!(primary_alone.contains("You are the person's primary bot") && !primary_alone.contains("right bot"));
    let thread = bot::prompt_block(&scout(), true);
    assert!(thread.contains("one piece of work for Scout"));
    assert!(!thread.contains("start_thread") && !thread.contains("Ledger"));
    // Kept short: every word goes into every call.
    assert!(chat.split_whitespace().count() < 400, "{} words", chat.split_whitespace().count());
}

#[test]
fn a_bot_greets_before_the_person_writes() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let root = tmp.path().join("sessions");
    let mut cfg = Config::layered(&[json!({"provider": "main", "model": "m", "status_line": false})]).unwrap();
    cfg.bot = Some(scout());
    let reg = Registry::core(&cfg, &work);
    let model = ScriptedProvider::new(vec![reply("Hi, I'm Scout. Which pages should I watch?")]);
    let s = Session::create(&root, &work, &cfg).unwrap();
    let mut a = Agent::with_provider(cfg.clone(), s.clone(), reg.clone(), Box::new(model.clone())).unwrap();
    assert!(a.prompt().contains("You are Scout, a bot"));

    let (status, said) = a.introduce().unwrap().expect("the greeting runs");
    assert!(status.ok());
    assert!(said.contains("Which pages"));
    assert!(matches!(&a.items[0], Item::User { .. }) && a.items[0].text().contains(&bot::intro()));
    // Once started, it doesn't greet again.
    assert!(a.introduce().unwrap().is_none());

    // A session outside a bot never greets on its own.
    cfg.bot = None;
    let plain = Session::create(&root, &work, &cfg).unwrap();
    let mut p = Agent::with_provider(cfg, plain, reg, Box::new(model)).unwrap();
    assert!(!p.prompt().contains("a bot"));
    assert!(p.introduce().unwrap().is_none());
}

#[test]
fn talking_keeps_the_bots_memory() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    let memory = tmp.path().join("memory");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&memory).unwrap();
    std::fs::write(memory.join(leeway_core::memory::INDEX), "- The person's sister is called Mira.").unwrap();
    let mut cfg = Config::layered(&[
        json!({"provider": "main", "model": "m", "status_line": false, "memory": true, "memory_dir": memory}),
    ])
    .unwrap();
    cfg.bot = Some(scout());
    let reg = Registry::core(&cfg, &work);
    let s = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let a = Agent::with_provider(cfg, s, reg, Box::new(ScriptedProvider::new(vec![]))).unwrap();
    let spoken = a.voice_instructions();
    // The speech model is the bot, with what it remembers and how to speak.
    assert!(spoken.starts_with(a.prompt()));
    assert!(spoken.contains("You are Scout, a bot") && spoken.contains("sister is called Mira"));
    assert!(spoken.ends_with(&leeway_core::spoken::voice_note()));
}

#[test]
fn an_edited_session_prompt_is_literal_and_stable_across_model_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({"provider": "main", "model": "m", "status_line": false})]).unwrap();
    let s = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let custom = "Custom: {{ raw }} {% if anything %} {x}. Transcript: {transcript_path}\n";
    std::fs::write(s.prompt_path(), custom).unwrap();
    let expected = custom.replace("{transcript_path}", &s.transcript_path().display().to_string());
    let model = ScriptedProvider::new(vec![reply("First."), reply("Second.")]);
    let reg = Registry::core(&cfg, &work);
    let mut agent = Agent::with_provider(cfg, s.clone(), reg, Box::new(model.clone())).unwrap();
    assert_eq!(agent.prompt(), expected);
    assert!(agent.submit("First message", vec![]).unwrap().0.ok());
    assert_eq!(*model.last_system.lock().unwrap(), expected);
    assert!(agent.submit("Second message", vec![]).unwrap().0.ok());
    assert_eq!(*model.last_system.lock().unwrap(), expected);
    assert_eq!(std::fs::read_to_string(s.prompt_path()).unwrap(), custom);
}
