//! `leeway bot`: list, show, add and remove bots (see `leeway_core::bot`).

use clap::Subcommand;
use leeway_core::bot::{self, Bot, BotDraft, Picture};
use leeway_core::project::{default_path, Folder, Projects};
use leeway_core::session::Session;
use std::path::PathBuf;

#[derive(Subcommand, Debug)]
pub enum BotCmd {
    /// The bots, with what each is for.
    List,
    /// One bot (by name or id): its purpose, home folder, workbench, model and chats.
    Show { bot: String },
    /// Add a bot on this computer.
    Add {
        name: String,
        /// What the bot is for.
        #[arg(long)]
        purpose: String,
        /// Its home folder (made if missing); left out: ~/leeway-bots/NAME.
        #[arg(long)]
        folder: Option<PathBuf>,
        /// The installed workbench its chats use; left out: none.
        #[arg(long)]
        workbench: Option<String>,
        /// The model its chats start on, as provider/model; left out: the one in your settings.
        #[arg(long)]
        model: Option<String>,
        /// The tone of its picture: 0 (darkest) to 2.
        #[arg(long, default_value_t = 0)]
        tone: u8,
    },
    /// Remove a bot (by name or id). Its home folder, memory and chats stay.
    Remove { bot: String },
}

pub fn run(action: &BotCmd) -> anyhow::Result<i32> {
    let path = default_path();
    let mut store = Projects::load(&path)?;
    match action {
        BotCmd::List => {
            let bots: Vec<_> = store.projects.iter().filter(|p| p.is_bot()).collect();
            if bots.is_empty() {
                println!("No bots. Add one with `leeway bot add NAME --purpose \"...\"`, or in the app.");
            }
            for p in bots {
                let b = Bot::load(p).unwrap_or_default();
                println!("{}  ({})\n  {}", p.name, p.id, b.purpose);
            }
        }
        BotCmd::Show { bot } => {
            let p = bot::find(&store, bot)?;
            let b = Bot::load(p)?;
            let chats = Session::list_visible(&Session::root())
                .iter()
                .filter(|(_, m)| {
                    m.project.as_ref() == Some(&p.id) && m.thread_of.is_none() && !store.is_archived(&m.session_id)
                })
                .count();
            println!("{}  ({})", p.name, p.id);
            println!("  purpose: {}", b.purpose);
            println!("  home folder: {}", p.workdir.label());
            println!("  workbench: {}", p.workbench.as_deref().unwrap_or("none"));
            println!("  model: {}", p.model.as_deref().unwrap_or("from your settings"));
            println!("  chats: {chats}");
        }
        BotCmd::Add { name, purpose, folder, workbench, model, tone } => {
            let workdir = match folder {
                Some(f) => Some(Folder::local(std::path::absolute(f)?)),
                None => None,
            };
            let draft = BotDraft {
                name: name.clone(),
                purpose: purpose.clone(),
                picture: Some(Picture::Letter { tone: *tone }),
                workdir,
                workbench: workbench.clone(),
                model: model.clone(),
            };
            let (p, _) = bot::create(&mut store, draft)?;
            store.save(&path)?;
            println!("Added {} ({}), at home in {}.", p.name, p.id, p.workdir.label());
        }
        BotCmd::Remove { bot } => {
            let p = bot::remove(&mut store, bot)?;
            store.save(&path)?;
            let sched = leeway_app::schedules::default_path();
            let routines = leeway_app::schedules::Schedules::update(&sched, |all| Ok(all.remove_bot(&p.id)))?;
            let gone = if routines > 0 {
                format!(
                    " Its {} went with it.",
                    if routines == 1 { "routine".to_string() } else { format!("{routines} routines") }
                )
            } else {
                String::new()
            };
            println!("Removed {}.{gone} Its home folder, memory and chats stay.", p.name);
        }
    }
    Ok(0)
}
