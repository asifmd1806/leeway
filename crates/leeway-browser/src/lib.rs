//! Leeway's browser: its own Chrome (Chrome for Testing, downloaded after install and kept up to date), driven over
//! the Chrome DevTools Protocol, held to the site list in Settings > Browser, shown live in the side panel, and
//! used by the agent through its browser tools. See docs/browser.md.

pub mod browser;
pub mod cdp;
pub mod chrome;
pub mod install;
pub mod pipe;
pub mod sites;
pub mod snapshot;
pub mod tools;
pub mod ws;
pub mod zip;

use std::sync::Arc;

/// Where the browser sends events for the app (JSON objects with a `kind`).
pub type Sink = Arc<dyn Fn(serde_json::Value) + Send + Sync>;

pub use browser::{global, Owner};
