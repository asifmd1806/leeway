//! New chats, the project page, bot chats and scheduled execution share one project-context stage.
//! Model selection deliberately remains different for an explicit execution versus an interactive probe.
#![allow(clippy::unwrap_used)]

use leeway_app::{scheduler, workbenches, Backend, BaseRegistry, Sink, Use};
use leeway_core::bot::{self, BotDraft};
use leeway_core::plugin::Registry;
use leeway_core::project::{self, Draft, Edit, Folder, Project, Projects};
use leeway_core::provider::Provider;
use leeway_core::session::Session;
use leeway_core::testing::{reply, ScriptedProvider};
use leeway_core::Config;
use serde_json::json;
use std::sync::{Arc, Mutex};

const BASE: &str = "configured-base";
const OTHER: &str = "configured-other";
const HEADER: &str = "X-Fixture-Policy";

#[test]
fn desktop_switch_uses_only_destination_overrides_and_restores_text_connection() {
    use leeway_app::worker::{switched, Switch};
    let old = Config::layered(&[json!({
        "provider": BASE, "model": "text", "api_base": "http://127.0.0.1:9/v1",
        "api_key_env": "FIXTURE_CONFIG_KEY", "headers": {"X-Fixture-Policy": "fixture-value"},
        "request_extra": {"fixture": true}, "context_window": 12345,
        "pricing_per_token": {"input": 0.01, "cached_input": 0.001, "output": 0.02}
    })])
    .unwrap();
    let new = Config::layered(&[json!({
        "provider": OTHER, "model": "voice", "api_base": "https://new.invalid/v1",
        "api_key_env": "NEW_FAKE_KEY", "headers": {"X-New": "new"}, "request_extra": {"new": true}
    })])
    .unwrap();
    let same = switched(&old, &Switch::for_model(&old, BASE, "another"));
    base_credentials(&same);
    assert_eq!(same.context_window, old.context_window);
    assert_eq!(same.pricing_per_token, old.pricing_per_token);
    let explicit_new = switched(&old, &Switch::for_model(&new, OTHER, "voice"));
    assert_eq!(explicit_new.api_key_env.as_deref(), Some("NEW_FAKE_KEY"));
    assert_eq!(explicit_new.headers.get("X-New").map(String::as_str), Some("new"));
    assert!(!explicit_new.headers.contains_key(HEADER));
    assert_eq!(explicit_new.request_extra, Some(json!({"new": true})));
    assert!(explicit_new.context_window.is_none() && explicit_new.pricing_per_token.is_none());
    let back = switched(&explicit_new, &Switch::for_model(&old, BASE, "text"));
    base_credentials(&back);
    assert_eq!(back.context_window, old.context_window);
    assert_eq!(back.pricing_per_token, old.pricing_per_token);
    let implicit_new = switched(&old, &Switch::for_model(&old, OTHER, "another"));
    assert!(implicit_new.headers.is_empty() && implicit_new.request_extra.is_none());
}

fn context_matches(config: &Config, p: &Project) {
    assert_eq!(config.project.as_deref(), Some(p.id.as_str()));
    assert_eq!(config.source_dirs, p.source_dirs());
    assert_eq!(config.project_mcp_servers, p.mcp_servers);
    assert_eq!(config.project_plugins, p.plugins);
    assert_eq!(config.project_network, p.network);
    assert_eq!(config.memory_dir, p.memory_dir());
    assert_eq!(config.workbenches, Some(vec!["dev".to_string()]));
}

fn base_credentials(config: &Config) {
    assert_eq!(config.api_base.as_deref(), Some("http://127.0.0.1:9/v1"));
    assert_eq!(config.api_key_env.as_deref(), Some("FIXTURE_CONFIG_KEY"));
    assert_eq!(config.headers.get(HEADER).map(String::as_str), Some("fixture-value"));
    assert_eq!(config.request_extra, Some(json!({"fixture": true})));
}

// One integration test process owns its temporary LEEWAY_HOME. No paid providers or real credentials.
#[test]
fn new_project_context_and_distinct_model_selection_are_preserved() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    let source = tmp.path().join("source");
    let default_source = tmp.path().join("default-source");
    let bot_folder = tmp.path().join("bot");
    for d in [&home, &work, &source, &default_source, &bot_folder] {
        std::fs::create_dir_all(d).unwrap();
    }
    let work = work.canonicalize().unwrap();
    let default_source = default_source.canonicalize().unwrap();
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::write(
        home.join("config.json"),
        json!({
            "provider": BASE, "model": "base-model", "api_base": "http://127.0.0.1:9/v1",
            "api_key_env":"FIXTURE_CONFIG_KEY", "headers": {"X-Fixture-Policy": "fixture-value"},
            "request_extra": {"fixture": true},
            "source_dirs": [&default_source], "workbenches": ["not-a-project-workbench"],
            "undo_files": false
        })
        .to_string(),
    )
    .unwrap();
    workbenches::catalog().install("dev", false).unwrap();

    let local = |p: &std::path::Path| Folder::Local { path: p.to_path_buf() };
    let mut projects = Projects::default();
    let project = projects
        .create(Draft {
            name: "Fixture project".into(),
            workdir: Some(local(&work)),
            sources: vec![local(&source)],
            workbench: Some("dev".into()),
            ..Draft::default()
        })
        .unwrap();
    let id = project.id;
    projects
        .update(
            &id,
            Edit {
                model: Some(Some(format!("{OTHER}/preferred"))),
                network: Some(Some(
                    serde_json::from_value(json!({"mode":"allowlist","allow":["example.invalid"]})).unwrap(),
                )),
                ..Edit::default()
            },
        )
        .unwrap();
    projects.set_mcp_server(&id, "fixture", json!({"command": "not-started-by-this-registry"})).unwrap();
    projects.set_plugin(&id, "fixture@local", true).unwrap();
    let project = projects.find(&id).unwrap().clone();

    // A local bot also runs on the shared execution/interactive context, including its dynamic persona.
    let draft: BotDraft = serde_json::from_value(json!({
        "name":"Fixture bot","purpose":"A local fixture.","workdir":local(&bot_folder),
        "workbench":"dev","model":format!("{OTHER}/preferred")
    }))
    .unwrap();
    let (bot_project, _) = bot::create(&mut projects, draft).unwrap();
    let bot_id = bot_project.id.clone();
    projects.save(&project::default_path()).unwrap();

    let observed = Arc::new(Mutex::new(Vec::<(Use, Config)>::new()));
    let seen = observed.clone();
    let model = ScriptedProvider::new(vec![reply("Hello from the fixture.")]);
    let registry: BaseRegistry = Arc::new(move |cfg, cwd, purpose| {
        seen.lock().unwrap().push((purpose, cfg.clone()));
        let mut r = Registry::core(cfg, cwd);
        for name in [BASE, OTHER] {
            let model = model.clone();
            r.add_provider(name, Arc::new(move |_: &Config| Ok(Box::new(model.clone()) as Box<dyn Provider>)));
        }
        Ok(r)
    });

    // Scheduled and other explicit execution callers use the explicit override, even if it's not a project model
    // or is no longer in the provider registry. Changing providers clears inherited provider-specific credentials
    // and headers. No override keeps settings; same-provider override retains credentials.
    let (execution, dir) = scheduler::project_config(&registry, Some(&project), Some(&format!("{OTHER}/run"))).unwrap();
    assert_eq!(dir, work);
    context_matches(&execution, &project);
    assert_eq!((&*execution.provider, &*execution.model), (OTHER, "run"));
    assert!(execution.api_base.is_none() && execution.api_key_env.is_none() && execution.headers.is_empty());
    assert!(execution.request_extra.is_none());

    let (same, _) = scheduler::project_config(&registry, Some(&project), Some(&format!("{BASE}/run"))).unwrap();
    context_matches(&same, &project);
    assert_eq!((&*same.provider, &*same.model), (BASE, "run"));
    base_credentials(&same);

    let (unknown, _) = scheduler::project_config(&registry, Some(&project), Some("unregistered/model")).unwrap();
    assert_eq!((&*unknown.provider, &*unknown.model), ("unregistered", "model"));
    let (none, _) = scheduler::project_config(&registry, Some(&project), None).unwrap();
    assert_eq!((&*none.provider, &*none.model), (BASE, "base-model"));
    context_matches(&none, &project);
    base_credentials(&none);
    let (no_project, _) = scheduler::project_config(&registry, None, None).unwrap();
    assert!(no_project.project.is_none());
    assert_eq!(no_project.source_dirs, vec![default_source.clone()]);
    assert_eq!(no_project.workbenches, Some(vec![]));
    base_credentials(&no_project);

    let mut no_workbench = project.clone();
    no_workbench.workbench = Some("uninstalled-fixture".into());
    assert_eq!(scheduler::project_config(&registry, Some(&no_workbench), None).unwrap().0.workbenches, Some(vec![]));
    let mut remote = project.clone();
    remote.workdir = Folder::Ssh { host: "box".into(), path: "/srv".into() };
    assert!(scheduler::project_config(&registry, Some(&remote), None)
        .unwrap_err()
        .to_string()
        .contains("another computer"));
    let mut missing = project.clone();
    missing.workdir = local(&tmp.path().join("missing"));
    assert!(scheduler::project_config(&registry, Some(&missing), None).unwrap_err().to_string().contains("not there"));

    let (bot_execution, _) =
        scheduler::project_config(&registry, Some(&bot_project), bot_project.model.as_deref()).unwrap();
    context_matches(&bot_execution, &bot_project);
    let persona = bot_execution.bot.as_ref().unwrap();
    assert_eq!(persona.name, "Fixture bot");
    assert_eq!(persona.purpose, "A local fixture.");

    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(registry, vec![], sink);
    let page = |id: &str| backend.call("project_page", json!({"action":"context","args":{"project":id}})).unwrap();
    let chat = |id: &str| backend.call("new_session", json!({"project":id})).unwrap();

    // Both the actual Context page and new-chat command first probe the registry with applied project settings,
    // then use the preferred model only if available. The registry callback records the configurations, so this
    // catches a switch moving ahead of the shared context, not just a change in the displayed provider/model.
    observed.lock().unwrap().clear();
    assert_eq!(page(&id)["model"], format!("{OTHER}/preferred"));
    {
        let calls = observed.lock().unwrap();
        let before = calls
            .iter()
            .find(|(purpose, cfg)| {
                *purpose == Use::Probe && cfg.project.as_deref() == Some(id.as_str()) && cfg.provider == BASE
            })
            .expect("inspection probes after project context");
        context_matches(&before.1, &project);
        base_credentials(&before.1);
        let after = calls
            .iter()
            .find(|(purpose, cfg)| {
                *purpose == Use::Probe && cfg.project.as_deref() == Some(id.as_str()) && cfg.provider == OTHER
            })
            .expect("inspection uses selected model");
        context_matches(&after.1, &project);
        assert!(after.1.api_base.is_none() && after.1.api_key_env.is_none());
        assert!(after.1.headers.is_empty() && after.1.request_extra.is_none());
    }

    observed.lock().unwrap().clear();
    let opened = chat(&id);
    assert_eq!(opened["provider"], OTHER);
    assert_eq!(opened["model"], "preferred");
    assert_eq!(opened["workbenches"], json!(["dev"]));
    assert_eq!(opened["source_dirs"], json!(project.source_dirs()));
    {
        let calls = observed.lock().unwrap();
        let before = calls
            .iter()
            .find(|(purpose, cfg)| {
                *purpose == Use::Probe && cfg.project.as_deref() == Some(id.as_str()) && cfg.provider == BASE
            })
            .expect("new chat probes after project context");
        context_matches(&before.1, &project);
    }

    // A missing provider or invalid empty model in persisted project data still falls back for an interactive
    // chat. The configured preferred model is never imposed on scheduled execution if no override was requested.
    for invalid in ["unregistered/model", "configured-other/"] {
        projects.projects.iter_mut().find(|p| p.id == id).unwrap().model = Some(invalid.into());
        projects.save(&project::default_path()).unwrap();
        assert_eq!(page(&id)["model"], format!("{BASE}/base-model"));
        let opened = chat(&id);
        assert_eq!(opened["provider"], BASE);
        assert_eq!(opened["model"], "base-model");
    }
    projects.projects.iter_mut().find(|p| p.id == id).unwrap().model = Some(format!("{BASE}/same"));
    projects.save(&project::default_path()).unwrap();
    assert_eq!(page(&id)["model"], format!("{BASE}/same"));
    assert_eq!(chat(&id)["model"], "same");
    let standalone = backend.call("new_session", json!({"workdir":work})).unwrap();
    assert!(standalone["project"].is_null());
    assert_eq!(standalone["provider"], BASE);
    assert_eq!(standalone["source_dirs"], json!([default_source]));
    assert_eq!(standalone["workbenches"], json!([]));

    // Actual bot chat creation persists the same selected model and workbench; its greeting uses only the
    // scripted provider above. No user-visible task or a channel interaction is created by this test.
    let bot_session_id = backend.call("bot_chat", json!({"id":bot_id})).unwrap();
    let session = Session::find_exact(&Session::root(), bot_session_id.as_str().unwrap()).unwrap();
    let config = Config::read_layer(&session.config_path()).unwrap();
    assert_eq!(config["provider"], OTHER);
    assert_eq!(config["model"], "preferred");
    assert_eq!(config["workbenches"], json!(["dev"]));
}
