//! Voice mode in a bot's own chat: a speech-to-speech model hears the person and answers out loud, and the bot's
//! session keeps the conversation.
//!
//! The model is one of those the providers the person added offer (OpenAI's Realtime models, Google's Gemini Live
//! models): a bot's own, picked in its settings, else the one picked in Settings > Voice. Starting voice mode switches the bot's session
//! to that model; the conversation's words, and the tools the model runs, go into the session as in any chat, so they
//! show there; stopping it switches the session back to the text model it used before (the bot's own, else the one in
//! the person's settings, when that was a speech model too). One conversation runs at a time.
//!
//! The conversation connects the way the provider's other calls do: at its own address (OpenAI's, Google's, Azure
//! OpenAI's, or a gateway's in front of one of them), with its key or key command and its headers.

use super::*;
#[cfg(feature = "voice")]
use crate::worker::{Switch, VoiceCmd, VoiceStart};
use leeway_voice::Kind;

/// A speech-to-speech model voice mode can use.
#[derive(Clone, Debug, Serialize)]
pub struct SpeechModel {
    /// `provider/model`, as Settings > Voice and a bot's settings keep it.
    pub value: String,
    pub provider: String,
    /// The provider's display name: `OpenAI`, `Google Gemini API`.
    pub provider_label: String,
    pub model: String,
    pub label: String,
    pub kind: Kind,
}

/// The conversation running now.
#[cfg(feature = "voice")]
pub(crate) struct VoiceRun {
    pub bot: String,
    pub session: String,
    pub model: String,
    pub live: Arc<leeway_voice::live::Live>,
    /// Hears once the session has been told the conversation ended.
    pub ended: std::sync::mpsc::Receiver<()>,
}

#[cfg(not(feature = "voice"))]
pub(crate) struct VoiceRun;

impl Backend {
    /// The speech-to-speech models of the providers the person added: each provider on OpenAI's or Google's own
    /// address offers its live models, and any provider that speaks OpenAI's API (a gateway, Azure OpenAI) offers the
    /// models of its own whose names say they are speech-to-speech ones.
    pub fn speech_models(&self) -> Vec<SpeechModel> {
        let Some((cfg, probe)) = self.voice_config() else { return vec![] };
        self.added_providers(&cfg, &probe).iter().flat_map(|name| speech_of(&cfg, &probe, name, &[])).collect()
    }

    fn voice_config(&self) -> Option<(Config, Registry)> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).ok()?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).ok()?;
        Some((cfg, probe))
    }

    /// The speech-to-speech model `value` (`provider/model`): one of `models`, or else one its provider's address
    /// still speaks.
    fn speech_model(&self, value: &str, models: &[SpeechModel]) -> Option<SpeechModel> {
        let value = value.trim();
        if let Some(m) = models.iter().find(|m| m.value == value) {
            return Some(m.clone());
        }
        let (provider, model) = value.split_once('/')?;
        let (cfg, probe) = self.voice_config()?;
        speech_of(&cfg, &probe, provider, &[model.to_string()]).into_iter().find(|m| m.value == value)
    }

    /// The model voice mode uses unless a bot has its own: the one picked in Settings > Voice, else the first there is.
    fn default_speech(&self, prefs: &leeway_voice::Prefs, models: &[SpeechModel]) -> Option<SpeechModel> {
        self.speech_model(&prefs.model, models).or_else(|| models.first().cloned())
    }

    /// Settings > Voice and a bot's settings: the speech-to-speech models there are, the default one, and its voices.
    pub fn voice_status(&self) -> Value {
        let prefs = DesktopSettings::load(&home()).voice;
        let models = self.speech_models();
        let picked = self.default_speech(&prefs, &models);
        let mut v = leeway_voice::status(picked.as_ref().map(|m| m.kind));
        v["models"] = serde_json::to_value(&models).unwrap_or_default();
        v["model"] = json!(picked.as_ref().map(|m| m.value.clone()));
        v["voice"] = json!(picked.as_ref().map(|m| m.kind.voice(&prefs.voice).to_string()));
        v
    }

    /// Start voice mode with bot `bot`, in its own chat: on the bot's own voice model, else the one in Settings >
    /// Voice. Returns the bot's chat.
    #[cfg(feature = "voice")]
    pub fn voice_start(&self, bot: &str) -> Res<Value> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = bot::find(&store, bot).map_err(err)?.clone();
        if !p.workdir.is_local() {
            return Err("Voice mode works with bots on this computer".into());
        }
        let own = bot::Bot::load(&p).map_err(err)?.voice_model.filter(|m| !m.trim().is_empty());
        let prefs = DesktopSettings::load(&home()).voice;
        let models = self.speech_models();
        let picked = match &own {
            Some(m) => {
                self.speech_model(m, &models).ok_or_else(|| format!("{}'s voice model {m} isn't available", p.name))?
            }
            None => self
                .default_speech(&prefs, &models)
                .ok_or("Add OpenAI or Google Gemini in Settings > Providers to talk")?,
        };
        // One conversation at a time: the one running ends first.
        self.voice_stop();
        let session = self.bot_chat(&p.id)?;
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let entries = catalog::provider_entries(&cfg);
        let entry = entries.iter().find(|e| e.name == picked.provider);
        let key_env = provider_key_env(&probe, &picked.provider, entry.and_then(|e| e.api_key_env.as_deref()));
        let (reached, api) = leeway_providers::reach(&cfg, &picked.provider)
            .ok_or_else(|| format!("{} isn't set up", picked.provider_label))?;
        let api_base = reached.api_base.clone().ok_or_else(|| format!("{} has no address", picked.provider_label))?;
        let auth = leeway_providers::helper::Auth::new(&reached, key_env);
        let mut connect = endpoint_of(
            auth.clone(),
            picked.kind,
            api_base.clone(),
            picked.model.clone(),
            leeway_voice::proto::KeyIn::of(&api_base, api == leeway_providers::azure::NAME),
            picked.provider_label.clone(),
        );
        // A missing key, or a key command that fails, says so before the bot's chat switches models.
        connect()?;
        let switch = self.switch_to(&picked.value)?;

        let (tx, rx) = std::sync::mpsc::channel();
        if !self.pool.voice(&session, VoiceCmd::Start { model: switch, reply: tx }).map_err(err)? {
            return Err("That conversation is open in another window or the CLI.".into());
        }
        let start: VoiceStart =
            rx.recv_timeout(Duration::from_secs(120)).map_err(|_| "The bot's chat didn't open".to_string())??;
        let setup = leeway_voice::proto::Setup {
            kind: picked.kind,
            provider: picked.provider_label.clone(),
            model: picked.model.clone(),
            voice: picked.kind.voice(&prefs.voice).to_string(),
            instructions: start.instructions,
            history: start.history,
            tools: start
                .tools
                .into_iter()
                .map(|t| leeway_voice::proto::ToolDef {
                    name: t.name,
                    description: t.description,
                    parameters: t.parameters,
                })
                .collect(),
        };
        // Tools, and the chat once the conversation ends, go on a text model, never a speech one.
        let text = if leeway_voice::is_speech_model(&start.before.model) {
            crate::worker::text_model(Some(&p)).map_err(err)?
        } else {
            start.before
        };
        let (etx, erx) = std::sync::mpsc::channel();
        let live =
            Arc::new(leeway_voice::live::start(setup, connect, leeway_providers::http::proxy_for(&api_base), etx));
        let (done, ended) = std::sync::mpsc::channel();
        self.forward(session.clone(), live.clone(), text, auth, erx, done);
        *self.voice.lock().map_err(err)? =
            Some(VoiceRun { bot: p.id.clone(), session: session.clone(), model: picked.value.clone(), live, ended });
        Ok(json!({"session": session, "model": picked.value}))
    }

    #[cfg(not(feature = "voice"))]
    pub fn voice_start(&self, _bot: &str) -> Res<Value> {
        Err("Voice mode runs in the desktop app".into())
    }

    /// What the conversation hands back goes into the bot's session, in order, on a thread of its own: the person's
    /// words, the model's, and the tools it calls (whose results go back to it). When it ends, the session goes back
    /// to text model `before`, and `done` hears.
    #[cfg(feature = "voice")]
    fn forward(
        &self,
        session: String,
        live: Arc<leeway_voice::live::Live>,
        before: Switch,
        auth: leeway_providers::helper::Auth,
        events: std::sync::mpsc::Receiver<leeway_voice::live::Event>,
        done: std::sync::mpsc::Sender<()>,
    ) {
        use leeway_voice::live::Event;
        let pool = self.pool.clone();
        std::thread::spawn(move || {
            for ev in events {
                let cmd = match ev {
                    Event::Heard(text) => VoiceCmd::Heard(text),
                    Event::Said(text) => VoiceCmd::Said(text),
                    Event::Tool { call_id, name, arguments } => {
                        let (tx, rx) = std::sync::mpsc::channel();
                        let cmd = VoiceCmd::Tool {
                            call_id: call_id.clone(),
                            name: name.clone(),
                            arguments,
                            text: before.clone(),
                            reply: tx,
                        };
                        if pool.voice(&session, cmd).is_err() {
                            live.tool_result(&call_id, &name, "the tool couldn't run");
                            continue;
                        }
                        let output = rx.recv().unwrap_or_else(|_| "the tool couldn't run".into());
                        live.tool_result(&call_id, &name, &output);
                        continue;
                    }
                    Event::Ended(_) => {
                        // A key from a command that was turned down is asked for afresh next time.
                        if live.status().refused == Some(leeway_voice::proto::Refused::Key) {
                            auth.forget();
                        }
                        break;
                    }
                };
                if let Err(e) = pool.voice(&session, cmd) {
                    tracing::warn!("voice mode: {e:#}");
                }
            }
            let _ = pool.voice(&session, VoiceCmd::End { back: Some(before) });
            let _ = done.send(());
        });
    }

    /// End voice mode: the reply stops, and what was said so far stays in the bot's chat.
    pub fn voice_stop(&self) -> Value {
        #[cfg(feature = "voice")]
        {
            let run = self.voice.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(run) = run {
                run.live.stop();
                // The session goes back to its text model before anything else reaches it, a new conversation's
                // start included.
                let _ = run.ended.recv_timeout(Duration::from_secs(5));
                return json!({"session": run.session});
            }
        }
        Value::Null
    }

    /// How the conversation is going, for the voice panel: the bot, the session, the model, and the live state.
    pub fn voice_poll(&self) -> Value {
        #[cfg(feature = "voice")]
        {
            let run = self.voice.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = run.as_ref() {
                let mut v = serde_json::to_value(r.live.status()).unwrap_or_default();
                v["bot"] = json!(r.bot);
                v["session"] = json!(r.session);
                v["model"] = json!(r.model);
                v["active"] = json!(!r.live.ended());
                return v;
            }
        }
        json!({"active": false})
    }

    /// Stop the reply playing now.
    pub fn voice_hush(&self) {
        #[cfg(feature = "voice")]
        if let Some(r) = self.voice.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            r.live.hush();
        }
    }

    /// A message typed in `session` while voice mode runs there: the model answers it out loud, and the chat keeps
    /// it (shown in the window as the person's message with `show`, for one typed somewhere else). False when voice
    /// mode isn't on in that session.
    pub(crate) fn voice_typed(&self, session: &str, text: &str, show: bool) -> bool {
        #[cfg(feature = "voice")]
        if let Some(r) = self.voice.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if r.session == session && !r.live.ended() {
                r.live.typed(text);
                let _ = self.pool.voice(session, VoiceCmd::Typed { text: text.to_string(), show });
                return true;
            }
        }
        let _ = (session, text, show);
        false
    }
}

/// The speech-to-speech models provider `name` offers, `extra` among the ones it lists.
fn speech_of(cfg: &Config, probe: &Registry, name: &str, extra: &[String]) -> Vec<SpeechModel> {
    let entries = catalog::provider_entries(cfg);
    let entry = entries.iter().find(|e| e.name == name);
    let Some((reached, api)) = leeway_providers::reach(cfg, name) else { return vec![] };
    let mut listed: Vec<String> = vec![];
    if let Some(e) = entry {
        listed.extend(e.models.iter().map(|m| m.id.clone()));
        listed.extend(e.picker.clone().unwrap_or_default());
        listed.extend(e.default_model.clone());
    }
    listed.extend(extra.iter().cloned());
    let provider_label = entry
        .and_then(|e| e.label.clone())
        .or_else(|| probe.provider_meta(name).map(|m| m.label))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| name.to_string());
    speech_offer(reached.api_base.as_deref(), &api, &listed)
        .into_iter()
        .map(|(id, label, kind)| SpeechModel {
            value: format!("{name}/{id}"),
            provider: name.to_string(),
            provider_label: provider_label.clone(),
            model: id,
            label,
            kind,
        })
        .collect()
}

/// Where each connection of a conversation goes: the provider's address, with its key and headers asked for afresh
/// each time (a key command's output may have run out).
#[cfg(feature = "voice")]
fn endpoint_of(
    auth: leeway_providers::helper::Auth,
    kind: Kind,
    api_base: String,
    model: String,
    key_in: leeway_voice::proto::KeyIn,
    provider: String,
) -> leeway_voice::live::Connect {
    Box::new(move || {
        let key = auth.key().map_err(|e| e.to_string())?;
        let headers = auth.headers().map_err(|e| e.to_string())?;
        leeway_voice::proto::endpoint(kind, &api_base, &model, key.as_deref(), key_in, &headers)
            .map_err(|e| e.replacen("The provider", &provider, 1))
    })
}

/// The speech-to-speech models a provider offers, with their names and the live API each speaks. On OpenAI's or
/// Google's own address: their live models, and any it lists whose names say they are ones. A provider that speaks
/// OpenAI's API elsewhere (a gateway, Azure OpenAI): the models it lists (`listed`, from config.json) whose names say
/// they are ones; a Gemini model there goes through the gateway to Google's live API.
fn speech_offer(api_base: Option<&str>, api: &str, listed: &[String]) -> Vec<(String, String, Kind)> {
    let mut out: Vec<(String, String, Kind)> = vec![];
    let official = api_base.and_then(Kind::of_base);
    if let Some(kind) = official {
        out.extend(kind.models().iter().map(|(id, label)| (id.to_string(), label.to_string(), kind)));
    } else {
        let speaks_openai =
            [leeway_providers::chat::NAME, leeway_providers::responses::NAME, leeway_providers::azure::NAME]
                .contains(&api);
        if !speaks_openai || !api_base.is_some_and(|b| b.trim().starts_with("https://")) {
            return out;
        }
    }
    for id in listed {
        if !leeway_voice::is_speech_model(id) || out.iter().any(|(i, ..)| i == id) {
            continue;
        }
        let kind = official.unwrap_or(if id.starts_with("gemini") { Kind::Gemini } else { Kind::OpenAi });
        out.push((id.clone(), id.clone(), kind));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[(String, String, Kind)]) -> Vec<(&str, Kind)> {
        v.iter().map(|(id, _, k)| (id.as_str(), *k)).collect()
    }

    #[test]
    fn speech_models_come_from_the_providers_address() {
        let listed = vec!["gpt-6-astra".to_string(), "gpt-realtime".to_string(), "gemini-live-2.5-flash".to_string()];
        // OpenAI's own address: its live models.
        let openai = speech_offer(Some("https://api.openai.com/v1"), "openai-responses", &[]);
        assert!(!openai.is_empty() && openai.iter().all(|(_, _, k)| *k == Kind::OpenAi));
        // A gateway: the speech models it lists, each on its own API.
        let gw = speech_offer(Some("https://llm.corp.example/v1"), "openai-chat", &listed);
        assert_eq!(ids(&gw), vec![("gpt-realtime", Kind::OpenAi), ("gemini-live-2.5-flash", Kind::Gemini)]);
        // Azure OpenAI: its deployments of a realtime model.
        let az = speech_offer(Some("https://res.openai.azure.com/openai/v1"), "azure-openai", &listed[..2]);
        assert_eq!(ids(&az), vec![("gpt-realtime", Kind::OpenAi)]);
        // Not over https, or another API: none.
        assert!(speech_offer(Some("http://localhost:4000/v1"), "openai-chat", &listed).is_empty());
        assert!(speech_offer(Some("https://api.anthropic.com"), "anthropic", &listed).is_empty());
        assert!(speech_offer(None, "openai-chat", &listed).is_empty());
    }
}
