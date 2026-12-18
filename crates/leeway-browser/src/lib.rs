//! Leeway's browser: Chrome (the one installed on the computer, or Chrome for Testing downloaded and kept up to date,
//! as the person picks), driven over the Chrome DevTools Protocol, held to the site list in Settings > Browser, shown
//! live in the side panel, and used by the agent through its browser tools. See docs/browser.md.

pub mod browser;
pub mod cdp;
pub mod chrome;
pub mod extension;
pub mod install;
pub mod pipe;
pub mod sites;
pub mod snapshot;
pub mod system;
pub mod tools;
pub mod ws;
pub mod zip;

use std::sync::Arc;

/// Where the browser sends events for the app (JSON objects with a `kind`).
pub type Sink = Arc<dyn Fn(serde_json::Value) + Send + Sync>;

pub use browser::{global, Owner};
