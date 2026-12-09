//! Plugin marketplaces and plugins made for other agent harnesses, read into Leeway.
//!
//! Leeway reads the plugin and marketplace files of Claude Code (`.claude-plugin/`), Codex (`.codex-plugin/`,
//! `.agents/plugins/marketplace.json`), the open Agent Plugins format (a root `plugin.json` with its `$schema`),
//! Cursor (`.cursor-plugin/`) and OpenCode (`opencode.json`, `.opencode/`), as well as its own plugin folders.
//!
//! * [`market`] reads marketplace files and the plugin sources they list.
//! * [`bundle`] reads one plugin folder in any of those formats into skills, commands, agents, hooks, MCP servers
//!   and instructions, and notes what Leeway can't use.
//! * [`hooks`] runs Claude Code and Codex style command hooks from Leeway's hook points.
//! * [`fetch`] gets files: git clones, https downloads, `npm pack` (scripts never run), archives.
//! * [`store`] keeps what is added and installed under `~/.leeway`.
//! * [`plugin`] turns an installed plugin into a Leeway [`leeway_core::plugin::Plugin`].

pub mod bundle;
pub mod fetch;
pub mod hooks;
pub mod market;
pub mod plugin;
pub mod store;
pub mod util;

pub use bundle::{Bundle, Format, Summary};
pub use market::{MarketSource, Marketplace, PluginSource};
pub use plugin::MarketPlugin;
pub use store::{InstalledRow, Listing, MarketRow, Report, Store};
