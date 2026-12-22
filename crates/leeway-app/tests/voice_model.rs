//! A chat left on a speech-to-speech model, as when the app closed while voice mode ran, opens on its text model.
#![allow(clippy::unwrap_used)]

use leeway_core::session::Session;
use leeway_core::Config;

#[test]
fn a_chat_left_on_a_speech_model_opens_on_the_text_model() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m"}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let config = Config { provider: "openai".into(), model: "gpt-realtime".into(), ..Config::default() };
    let session = Session::create(&Session::root(), &work, &config).unwrap();
    std::fs::write(session.config_path(), r#"{"provider":"openai","model":"gpt-realtime"}"#).unwrap();
    let (opened, _) = leeway_app::worker::resume_config(&session).unwrap();
    assert_eq!((opened.provider.as_str(), opened.model.as_str()), ("scripted", "m"));

    std::fs::write(session.config_path(), r#"{"provider":"openai","model":"gpt-5.5"}"#).unwrap();
    let (opened, _) = leeway_app::worker::resume_config(&session).unwrap();
    assert_eq!((opened.provider.as_str(), opened.model.as_str()), ("openai", "gpt-5.5"));
}
