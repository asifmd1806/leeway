//! Plugin marketplaces, and the plugins installed from them.
//!
//! * [`market`] reads `marketplace.json` files and the plugin sources they list.
//! * [`bundle`] reads one plugin folder (`plugin.json`, `commands/`, `agents/`, `hooks/hooks.json`) into tools,
//!   skills, commands, agents, hooks, MCP servers and instructions, and notes what Leeway can't use.
//! * [`hooks`] runs event hooks, from plugins and config.json, at Leeway's hook points.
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

pub use bundle::{Bundle, Summary};
pub use market::{MarketSource, Marketplace, PluginSource};
pub use plugin::MarketPlugin;
pub use store::{InstalledRow, Listing, MarketRow, Report, Store};
