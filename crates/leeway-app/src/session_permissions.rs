//! Explicit permission choices belong to one saved conversation, not its worker or forks.
//! A choice is valid only under the same underlying policy revision. A later default change
//! invalidates old choices even if the default is subsequently changed back.
use crate::settings::DesktopSettings;
use leeway_core::{permission::Mode, project::Projects, session::Session};
use serde::{Deserialize, Serialize};
use std::io::Write;

/// The relay owns its policy epoch. Desktop revisions are inputs, not the epoch itself:
/// replaying a previous desktop's settings after a different sync must never revalidate
/// a revoked grant. Keep the last input and a fresh, durable host-side revision.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct RelayPolicy {
    source_revision: Option<String>,
    default_mode: String,
    revision: String,
}

/// Serialize policy synchronization across relays sharing a home and keep the claim until
/// the new settings have been installed. Repeated identical synchronization and a host
/// restart preserve the same epoch; switching inputs always rotates it.
pub(crate) fn relay_revision(
    home: &std::path::Path,
    incoming: &DesktopSettings,
) -> anyhow::Result<(String, std::fs::File)> {
    std::fs::create_dir_all(home)?;
    let claim = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join("relay-permission-policy.lock"))?;
    claim.lock()?;
    let path = home.join("relay-permission-policy.json");
    let previous: Option<RelayPolicy> = match std::fs::read(&path) {
        Ok(raw) => Some(serde_json::from_slice(&raw)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let default_mode = incoming.permission_mode().as_str();
    // A directly saved policy on a live relay is also a revision change; do not restore an
    // older active grant if the next incoming tuple happens to match the persisted one.
    let held = crate::settings::held_permission_revision();
    if let Some(previous) = previous.filter(|p| {
        p.source_revision == incoming.permission_revision
            && p.default_mode == default_mode
            && held.as_ref().is_none_or(|revision| revision.as_deref() == Some(p.revision.as_str()))
    }) {
        return Ok((previous.revision, claim));
    }
    let next = RelayPolicy {
        source_revision: incoming.permission_revision.clone(),
        default_mode: default_mode.into(),
        revision: leeway_core::util::new_session_id(),
    };
    let mut tmp = tempfile::NamedTempFile::new_in(home)?;
    tmp.write_all(&serde_json::to_vec(&next)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok((next.revision, claim))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Policy {
    project: Option<String>,
    bot: bool,
    revision: Option<String>,
    default_mode: String,
}

impl Policy {
    fn current(project: Option<&str>, global: Mode) -> Self {
        let mut p = Self {
            project: project.map(str::to_string),
            bot: false,
            revision: DesktopSettings::load(&leeway_core::config::home()).permission_revision,
            default_mode: global.as_str().into(),
        };
        // A missing or broken Project policy must not silently grant the global default.
        let bot = project.and_then(|id| match Projects::load(&leeway_core::project::default_path()) {
            Ok(store) => match store.find(id) {
                Ok(project) if project.is_bot() => Some(leeway_core::bot::Bot::load(project)),
                Ok(_) => None,
                Err(e) => Some(Err(e)),
            },
            Err(e) => Some(Err(e)),
        });
        if let Some(bot) = bot {
            p.bot = true;
            match bot {
                Ok(b) => {
                    p.revision = b.permission_revision;
                    p.default_mode = b.permissions.mode().as_str().into();
                }
                Err(_) => {
                    p.revision = None;
                    p.default_mode = Mode::Ask.as_str().into();
                }
            }
        }
        p
    }

    fn mode(&self) -> Mode {
        Mode::parse(&self.default_mode).unwrap_or(Mode::Ask)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Choice {
    session: String,
    policy: Policy,
    mode: String,
}

impl Choice {
    fn path(session: &Session) -> std::path::PathBuf {
        session.state_dir().join("permission-choice.json")
    }

    fn load(session: &Session, policy: &Policy) -> anyhow::Result<Option<Mode>> {
        let raw = match std::fs::read(Self::path(session)) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let choice: Self = serde_json::from_slice(&raw)?;
        let id = session.load_meta()?.session_id;
        if choice.session != id {
            return Ok(None);
        }
        let mode = Mode::parse(&choice.mode).ok_or_else(|| anyhow::anyhow!("invalid saved session permission"))?;
        if &choice.policy == policy {
            Ok(Some(mode))
        } else {
            Ok(retain_caution(&choice.policy, policy, mode))
        }
    }

    fn save(session: &Session, policy: &Policy, mode: Mode) -> anyhow::Result<()> {
        let choice =
            Self { session: session.load_meta()?.session_id, policy: policy.clone(), mode: mode.as_str().into() };
        let mut tmp = tempfile::NamedTempFile::new_in(session.state_dir())?;
        tmp.write_all(&serde_json::to_vec(&choice)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(Self::path(session))?;
        Ok(())
    }
}

/// A transient inherited/carry-on policy may keep a conversation more cautious, but
/// never grant more than its current default. An explicitly saved choice is different.
fn restrict(mode: Mode, default: Mode) -> Mode {
    if mode == Mode::Ask || default == Mode::Ask {
        Mode::Ask
    } else if mode == Mode::Auto || default == Mode::Auto {
        Mode::Auto
    } else {
        Mode::Bypass
    }
}

/// Changing the global default must not widen an explicitly more cautious chat.
/// A stale revision can keep caution, but never an extra grant. Bot policy changes
/// deliberately apply to that bot's conversations, as they did before.
fn retain_caution(old: &Policy, new: &Policy, mode: Mode) -> Option<Mode> {
    (!old.bot && !new.bot && old.project == new.project && restrict(mode, new.mode()) != new.mode()).then_some(mode)
}

#[derive(Default)]
pub(crate) struct State {
    project: Option<String>,
    policy: Option<Policy>,
    session: Option<Session>,
    chosen: Option<Mode>,
    inherited: Option<Mode>,
}

impl State {
    pub fn bind(
        &mut self,
        project: Option<&str>,
        session: Option<&Session>,
        global: Mode,
        inherited: Option<Mode>,
    ) -> anyhow::Result<()> {
        self.project = project.map(str::to_string);
        self.session = session.cloned();
        let policy = Policy::current(project, global);
        self.chosen = match session {
            Some(session) => Choice::load(session, &policy)?,
            None => None,
        };
        self.inherited = inherited.map(|mode| restrict(mode, policy.mode()));
        self.policy = Some(policy);
        Ok(())
    }

    fn refresh(&mut self, global: Mode) -> &Policy {
        let current = Policy::current(self.project.as_deref(), global);
        if self.policy.as_ref() != Some(&current) {
            let retain = |mode: Mode| self.policy.as_ref().and_then(|old| retain_caution(old, &current, mode));
            self.chosen = self.chosen.and_then(retain);
            self.inherited = self.inherited.and_then(retain);
            self.policy = Some(current);
        }
        self.policy.as_ref().expect("policy just set")
    }

    pub fn mode(&mut self, global: Mode) -> (Mode, bool) {
        // Act on the trusted in-memory choice, not a file edited while a model is running.
        // A global setting change also reaches default-following sessions through the atomic.
        if self.policy.as_ref().is_none_or(|p| !p.bot && p.mode() != global) {
            self.refresh(global);
        }
        let policy = self.policy.as_ref().expect("policy just set");
        (
            self.chosen.or(self.inherited).unwrap_or_else(|| policy.mode()),
            self.chosen.is_some() || self.inherited.is_some() || policy.bot,
        )
    }

    pub fn policy_changed(&mut self, global: Mode) {
        self.refresh(global);
    }

    /// The worker has just been registered with the pool; a side-panel pick made during
    /// its opening may have arrived before it was visible in the pool.
    pub fn restore_after_open(&mut self, global: Mode) {
        self.refresh(global);
        if let Some(session) = &self.session {
            self.chosen =
                Choice::load(session, self.policy.as_ref().expect("policy just set")).unwrap_or(Some(Mode::Ask));
        }
    }

    pub fn choose(&mut self, session: Option<&Session>, mode: Mode, global: Mode) -> anyhow::Result<()> {
        let policy = self.refresh(global);
        if let Some(session) = session {
            Choice::save(session, policy, mode)?;
        }
        self.chosen = Some(mode);
        Ok(())
    }

    pub fn materialize(&mut self, session: &Session, global: Mode) -> anyhow::Result<()> {
        self.refresh(global);
        if let Some(mode) = self.chosen {
            Choice::save(session, self.policy.as_ref().expect("policy just set"), mode)?;
        }
        self.session = Some(session.clone());
        Ok(())
    }
}

/// A side-panel pick can be made with no worker; write the exact local session.
pub(crate) fn choose_saved(session: &Session, mode: Mode, global: Mode) -> anyhow::Result<()> {
    let meta = session.load_meta()?;
    Choice::save(session, &Policy::current(meta.project.as_deref(), global), mode)
}

pub(crate) fn saved_mode(session: &Session, global: Mode, inherited: Option<Mode>) -> anyhow::Result<Mode> {
    let meta = session.load_meta()?;
    let mut state = State::default();
    state.bind(meta.project.as_deref(), Some(session), global, inherited)?;
    Ok(state.mode(global).0)
}
