//! Providers and models: the models a session can pick, Settings > Providers (adding, changing, testing and removing a
//! provider, and its models), switching the open session's model, and signing in to ChatGPT.

use super::*;

impl Backend {
    /// The models the message box's picker offers: the session's own, the one Settings picks for new sessions, the
    /// `models` list in config.json ("provider/model" strings, as for ACP), and the default model of each provider
    /// that is ready to use (its key is saved or in the environment, or the ChatGPT account is signed in). Cloud
    /// providers need their own settings, so they appear only from those lists. The session's own model comes first.
    pub fn model_choices(&self, provider: &str, model: &str, cwd: &Path) -> Vec<ModelChoice> {
        self.model_choices_in(provider, model, cwd, None)
    }

    pub(super) fn model_choices_in(&self, provider: &str, model: &str, cwd: &Path, space: Option<&str>) -> Vec<ModelChoice> {
        let own = ModelChoice::new(provider, model);
        self.choices_checked(Some(own.clone()), cwd, space).unwrap_or_else(|_| vec![own])
    }

    /// Only the models of providers the person set up, for an override such as a project's model.
    pub fn configured_models(&self, cwd: &Path) -> Vec<ModelChoice> {
        self.choices(None, cwd)
    }

    /// The providers the person added: in config.json, or set up here (a saved key, or signed in), and not hidden.
    /// The settings a new session would get, and the providers they register.
    #[cfg_attr(not(feature = "studio"), allow(dead_code))]
    pub(super) fn probe_config(&self) -> Res<(Config, Registry)> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        Ok((cfg, probe))
    }

    pub(super) fn added_providers(&self, cfg: &Config, probe: &Registry) -> Vec<String> {
        let keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
        let signed_in = account_info(false).signed_in;
        let entries = catalog::provider_entries(cfg);
        probe
            .provider_names()
            .iter()
            .filter(|n| {
                cfg.providers.get(n.as_str()).and_then(|v| v.get("hidden")).and_then(Value::as_bool) != Some(true)
            })
            .filter(|n| entries.iter().any(|e| &e.name == *n) || set_up_here(probe, &keys, n, signed_in))
            .cloned()
            .collect()
    }

    pub(super) fn choices(&self, own: Option<ModelChoice>, cwd: &Path) -> Vec<ModelChoice> {
        self.choices_checked(own.clone(), cwd, None).unwrap_or_else(|_| own.into_iter().collect())
    }

    /// Re-read the configured picker for the open worker on its own host. A refresh never opens or changes a
    /// conversation, and a disconnected host cannot fall back to the local computer's models.
    pub fn session_model_choices(&self) -> Res<Value> {
        if let Some(r) = self.open_host_call("session_model_choices", json!({})) {
            return r;
        }
        let (worker, space, cwd) = {
            let slot = self.pool.open();
            let open = slot.as_ref().ok_or("no session is open")?;
            (open.id, open.space.clone(), open.workdir())
        };
        let _claim = space.as_deref().map(|id| worker::space_claim(id, false)).transpose().map_err(err)?;
        Ok(json!({"worker": worker, "models": self.choices_checked(None, &cwd, space.as_deref())?}))
    }

    pub(super) fn choices_checked(&self, own: Option<ModelChoice>, cwd: &Path, space: Option<&str>) -> Res<Vec<ModelChoice>> {
        let s = DesktopSettings::load(&home());
        let mut out: Vec<ModelChoice> = own.into_iter().collect();
        let space = space.map(|id| self.load_space(id)).transpose()?;
        let cfg = session_config_scoped(&self.registry, &s, cwd, space.as_ref()).map_err(err)?;
        let probe = (self.registry)(&cfg, cwd, Use::Probe).map_err(err)?;
        let names = probe.provider_names();
        let entries = catalog::provider_entries(&cfg);
        // Only providers the person added offer models; the open session's own model is always there.
        let added = self.added_providers(&cfg, &probe);
        let mut rest = vec![ModelChoice::new(&cfg.provider, &cfg.model)];
        // config.json's own `models` list is the person's pick, whatever is added.
        let mut listed = vec![];
        if let Some(list) = cfg.extra.get("models").and_then(Value::as_array) {
            for v in list.iter().filter_map(Value::as_str) {
                if let Some((p, m)) = v.split_once('/') {
                    listed.push(ModelChoice::new(p, m));
                }
            }
        }
        for name in &added {
            // The models the person ticked for the picker in Settings > Providers.
            if let Some(ids) = entries.iter().find(|e| &e.name == name).and_then(|e| e.picker.as_ref()) {
                for id in ids {
                    rest.push(ModelChoice::new(name, id));
                }
                continue;
            }
            if let Some(m) = probe.provider_factory(name).and_then(|f| f.default_model().map(str::to_string)) {
                rest.push(ModelChoice::new(name, &m));
            }
        }
        rest.retain(|c| added.contains(&c.provider));
        listed.retain(|c| names.contains(&c.provider));
        rest.extend(listed);
        // Speech-to-speech models talk over a live connection, in voice mode only (see Settings > Voice).
        rest.retain(|c| !c.model.trim().is_empty() && !leeway_voice::is_speech_model(&c.model));
        rest.sort_by(|a, b| (&a.provider, &a.model).cmp(&(&b.provider, &b.model)));
        if let Some(own) = out.first_mut() {
            own.unlisted = !rest.iter().any(|c| c.value == own.value);
        }
        for c in rest {
            if !out.iter().any(|o| o.value == c.value) {
                out.push(c);
            }
        }
        for c in out.iter_mut() {
            c.name = catalog::lookup(&cfg, &c.provider, &c.model).name.filter(|n| n != &c.model);
        }
        Ok(out)
    }

    /// Settings > Providers: send `model` on `provider` one tiny request before it joins the model picker.
    /// `{"ok": true}`, or `{"ok": false, "error": "why, in a line"}`.
    pub fn check_model(&self, provider: &str, model: &str) -> Res<Value> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        if !probe.provider_names().iter().any(|n| n == provider) {
            return Err(format!("unknown provider {provider:?}"));
        }
        Ok(match catalog::check_model(&probe, &cfg, provider, model) {
            Ok(()) => json!({"ok": true}),
            Err(e) => json!({"ok": false, "error": e}),
        })
    }

    /// Settings > Providers: `provider`'s models with what is known of each (context size, prices, abilities),
    /// fetched from its API when the cached list is a day old, or now with `refresh`. A failed fetch keeps the
    /// cached or built-in list and says why in `error`.
    pub fn provider_models(&self, provider: &str, refresh: bool) -> Res<Value> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        if !probe.provider_names().iter().any(|n| n == provider) {
            return Err(format!("unknown provider {provider:?}"));
        }
        // Prices and sizes the provider's own list leaves out come from models.dev's catalog; offline, the cached copy.
        let _ = leeway_providers::models::refresh_models_dev(refresh);
        let list = catalog::models(&probe, &cfg, provider, if refresh { Fetch::Always } else { Fetch::IfStale })
            .map_err(err)?;
        // Chat and media models alike, each saying what it takes in and makes where it makes media.
        Ok(json!({
            "provider": list.provider,
            "fetched_at": list.fetched_at,
            "error": list.error,
            "models": list.models.iter().map(catalog::to_display).collect::<Vec<_>>(),
        }))
    }

    /// Settings > Providers: add a provider, or change one, in `~/.leeway/config.json`. A built-in or a preset keeps
    /// its API and is adjusted in place (an entry without `type`); a new one speaks one of [`ENDPOINT_KINDS`].
    pub fn save_provider(&self, edit: ProviderEdit) -> Res<AppInfo> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let name = edit.name.trim().to_string();
        if !valid_provider_name(&name) {
            return Err("Use lowercase letters, digits, - or _ for the name, starting with a letter or digit.".into());
        }
        let original = edit.original.as_deref().map(str::trim).filter(|o| !o.is_empty()).unwrap_or(&name).to_string();
        let meta = |n: &str| probe.provider_meta(n);
        let builtin = |n: &str| meta(n).is_some_and(|m| !m.custom);
        if original != name {
            if builtin(&original) {
                return Err(format!("{original} is built in, so it can't be renamed."));
            }
            if meta(&name).is_some() {
                return Err(format!("There is already a provider named {name}."));
            }
        }
        let mut entry = edit.entry.clone();
        if let Some(u) = entry.get("models_url").and_then(Value::as_str).map(str::trim).filter(|u| !u.is_empty()) {
            if !(u.starts_with("http://") || u.starts_with("https://")) || u.contains(char::is_whitespace) {
                return Err("The models URL must be a whole address, starting with http:// or https://.".into());
            }
        }
        if builtin(&name) {
            // A built-in keeps its own API.
            entry.remove("type");
        } else {
            let existing =
                cfg.providers.get(&original).and_then(|v| v.get("type")).and_then(Value::as_str).map(str::to_string);
            let kind = entry.get("type").and_then(Value::as_str).map(str::to_string).or(existing);
            match kind {
                Some(k) if ENDPOINT_KINDS.contains(&k.as_str()) => {}
                // A media service's own API, for an endpoint that was set up for it in config.json or by Studio.
                Some(k)
                    if !edit.entry.contains_key("type") && leeway_providers::media::Protocol::from_id(&k).is_some() => {
                }
                Some(k) => return Err(format!("{k} isn't an API a new provider can speak.")),
                None => return Err("Pick the API the endpoint speaks.".into()),
            }
            // Only adding a provider (the add form names its API) can clash with one already there. A save that
            // changes one without naming it as `original` (a window built before it did) changes it in place.
            if edit.original.is_none() && edit.entry.contains_key("type") && meta(&name).is_some() {
                return Err(format!("There is already a provider named {name}."));
            }
        }
        let mut config = read_home_config()?;
        let mut providers = match config.remove("providers") {
            Some(Value::Object(p)) => p,
            _ => serde_json::Map::new(),
        };
        let mut e = match providers.remove(&original) {
            Some(Value::Object(o)) => o,
            _ => serde_json::Map::new(),
        };
        e.remove("hidden");
        patch_entry(&mut e, &entry);
        let mut ks = self.keys.lock().map_err(err)?;
        let mut keys_changed = false;
        // A new endpoint gets a key variable of its own, so it never borrows another service's key.
        if !builtin(&name) && e.get("api_key_env").and_then(Value::as_str).is_none_or(|v| v.trim().is_empty()) {
            e.insert("api_key_env".into(), json!(format!("{}_API_KEY", env_part(&name))));
        }
        if !edit.secret_headers.is_empty() {
            let mut headers = e.get("headers").and_then(Value::as_object).cloned().unwrap_or_default();
            for (h, v) in &edit.secret_headers {
                let h = h.trim();
                if h.is_empty() || v.trim().is_empty() {
                    continue;
                }
                let var = format!("LEEWAY_{}_{}", env_part(&name), env_part(h));
                ks.set(&var, v);
                leeway_providers::http::set_api_key(&var, Some(v.trim().to_string()));
                headers.insert(h.to_string(), json!(format!("${var}")));
                keys_changed = true;
            }
            e.insert("headers".into(), Value::Object(headers));
        }
        if let Some(key) = edit.key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            let var = e
                .get("api_key_env")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| provider_key_env(&probe, &name, None));
            if var.is_empty() || !var.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(format!("{var:?} is not an environment variable name"));
            }
            ks.set(&var, key);
            leeway_providers::http::set_api_key(&var, Some(key.to_string()));
            keys_changed = true;
        }
        if keys_changed {
            ks.save(&home()).map_err(err)?;
        }
        drop(ks);
        providers.insert(name.clone(), Value::Object(e));
        config.insert("providers".into(), Value::Object(providers));
        write_home_config(&config)?;
        catalog::clear_cache(&name);
        catalog::clear_cache(&original);
        if original != name && s.provider.as_deref() == Some(original.as_str()) {
            let mut s = s.clone();
            s.provider = Some(name.clone());
            s.save(&home()).map_err(err)?;
        }
        self.app_info()
    }

    /// Settings > Providers: take a provider off the list. One added there is deleted with the keys saved for it;
    /// a built-in loses its adjustments and is hidden until it is added again. The default model's provider stays.
    pub fn remove_provider(&self, name: &str) -> Res<AppInfo> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let Some(meta) = probe.provider_meta(name) else { return Err(format!("unknown provider {name:?}")) };
        if cfg.provider == name {
            return Err("New sessions use this provider. Pick another default model first.".into());
        }
        let mut config = read_home_config()?;
        let mut providers = match config.remove("providers") {
            Some(Value::Object(p)) => p,
            _ => serde_json::Map::new(),
        };
        let old = providers.remove(name);
        if meta.custom {
            // Forget the keys that belong to it alone.
            let mut ks = self.keys.lock().map_err(err)?;
            let mut vars: Vec<String> = vec![];
            if let Some(v) = old.as_ref().and_then(|o| o.get("api_key_env")).and_then(Value::as_str) {
                let shared = providers.values().any(|p| p.get("api_key_env").and_then(Value::as_str) == Some(v));
                if !shared && v.starts_with(&env_part(name)) {
                    vars.push(v.to_string());
                }
            }
            if let Some(h) = old.as_ref().and_then(|o| o.get("headers")).and_then(Value::as_object) {
                let own = format!("$LEEWAY_{}_", env_part(name));
                vars.extend(
                    h.values().filter_map(Value::as_str).filter(|v| v.starts_with(&own)).map(|v| v[1..].to_string()),
                );
            }
            for v in &vars {
                ks.set(v, "");
                leeway_providers::http::set_api_key(v, None);
            }
            if !vars.is_empty() {
                ks.save(&home()).map_err(err)?;
            }
        } else {
            providers.insert(name.to_string(), json!({"hidden": true}));
        }
        config.insert("providers".into(), Value::Object(providers));
        write_home_config(&config)?;
        catalog::clear_cache(name);
        self.app_info()
    }

    /// Settings > Providers: ask a provider's API for its models with settings not saved yet, and say what came back.
    pub fn test_provider(&self, edit: ProviderEdit) -> Res<Value> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let mut cfg = self.new_config(&s, &cwd).map_err(err)?;
        let name = edit.name.trim().to_string();
        let name = if valid_provider_name(&name) { name } else { "leeway-test-endpoint".to_string() };
        let original = edit.original.clone().unwrap_or_else(|| name.clone());
        let mut e = cfg.providers.get(&original).and_then(Value::as_object).cloned().unwrap_or_default();
        e.remove("hidden");
        patch_entry(&mut e, &edit.entry);
        // Keys typed into the form but not saved yet live in memory for the test only.
        let n = TEST_KEYS.fetch_add(1, Ordering::SeqCst);
        let mut temp: Vec<String> = vec![];
        if let Some(key) = edit.key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            let var = format!("LEEWAY_TEST_KEY_{n}");
            leeway_providers::http::set_api_key(&var, Some(key.to_string()));
            e.insert("api_key_env".into(), json!(var));
            temp.push(var);
        }
        if !edit.secret_headers.is_empty() {
            let mut headers = e.get("headers").and_then(Value::as_object).cloned().unwrap_or_default();
            for (i, (h, v)) in edit.secret_headers.iter().enumerate() {
                if h.trim().is_empty() || v.trim().is_empty() {
                    continue;
                }
                let var = format!("LEEWAY_TEST_HEADER_{n}_{i}");
                leeway_providers::http::set_api_key(&var, Some(v.trim().to_string()));
                headers.insert(h.trim().to_string(), json!(format!("${var}")));
                temp.push(var);
            }
            e.insert("headers".into(), Value::Object(headers));
        }
        if original != name {
            cfg.providers.remove(&original);
        }
        cfg.providers.insert(name.clone(), Value::Object(e));
        let result = (|| -> Res<Value> {
            let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
            let factory =
                probe.provider_factory(&name).ok_or_else(|| "Pick the API the endpoint speaks.".to_string())?;
            if !factory.meta(&name).lists_models {
                return Ok(
                    json!({"ok": false, "error": "This API doesn't list its models, so it can't be tested without sending a request."}),
                );
            }
            Ok(match factory.list_models(&catalog::config_for(&cfg, &name)) {
                Ok(list) => {
                    json!({"ok": true, "count": list.len(), "models": list.iter().take(8).map(|m| m.id.clone()).collect::<Vec<_>>()})
                }
                Err(e) => json!({"ok": false, "error": e}),
            })
        })();
        for v in temp {
            leeway_providers::http::set_api_key(&v, None);
        }
        result
    }

    /// Start a project's new chat on the project's own model (`provider/model`). A provider that is no longer set up
    /// is skipped, so the chat starts on the settings' model instead.
    pub(super) fn use_project_model(&self, config: &mut Config, dir: &Path, value: &str) {
        let Some((provider, model)) = value.split_once('/').map(|(p, m)| (p.trim(), m.trim())) else { return };
        let Ok(probe) = (self.registry)(config, dir, Use::Probe) else { return };
        if !probe.provider_names().iter().any(|n| n == provider) || model.is_empty() {
            return;
        }
        config.select_provider(provider);
        config.model = model.to_string();
    }

    /// Switch the open session to `value` ("provider/model"), from the next model call on. A session that has not
    /// sent its first message starts with it. The window hears a `model` event once the switch is made.
    pub fn set_model(&self, value: &str) -> Res<()> {
        if let Some(r) = self.open_host_call("set_model", json!({"model": value})) {
            return on_host::typed(r);
        }
        let (cwd, space) = {
            let slot = self.pool.open();
            let open = slot.as_ref().ok_or("no session is open")?;
            (open.workdir(), open.space.clone())
        };
        let _claim = space.as_deref().map(|id| worker::space_claim(id, false)).transpose().map_err(err)?;
        let switch = self.switch_to_at(value, &cwd, true, space.as_deref())?;
        self.command(Cmd::SetModel(switch))
    }

    /// Start signing in with a ChatGPT account: the browser opens OpenAI's sign-in page, and an `account` event
    /// reports how it ended. Returns the sign-in address, for a window that cannot open a browser itself.
    pub fn chatgpt_login(&self) -> Res<Option<String>> {
        if self.signing_in.swap(true, Ordering::SeqCst) {
            return Err("a sign-in is already waiting in the browser".into());
        }
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let busy = self.signing_in.clone();
        let sink = self.sink.clone();
        std::thread::Builder::new()
            .name("leeway-login".into())
            .spawn(move || {
                let open = |url: &str| {
                    let _ = tx.send(url.to_string());
                    open_url(url);
                };
                let got = chatgpt::login(
                    &chatgpt::Endpoints::default(),
                    &chatgpt::default_path(),
                    None,
                    false,
                    &open,
                    Duration::from_secs(600),
                );
                busy.store(false, Ordering::SeqCst);
                let info = account_info(false);
                sink(match got {
                    Ok(_) => json!({"kind": "account", "account": info}),
                    Err(e) => json!({"kind": "account", "account": info, "error": e}),
                });
            })
            .map_err(err)?;
        Ok(rx.recv_timeout(Duration::from_secs(20)).ok())
    }

    pub fn chatgpt_logout(&self) -> Res<AccountInfo> {
        chatgpt::logout(&chatgpt::Endpoints::default(), &chatgpt::default_path())?;
        Ok(account_info(self.signing_in.load(Ordering::SeqCst)))
    }
}
