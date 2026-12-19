//! Leeway's browser: whichever browser is installed on the computer (Chrome, Chromium, Edge or Brave, driven over the
//! Chrome DevTools Protocol, or Firefox, over WebDriver BiDi), held to the site list in Settings > Browser, shown live
//! in the side panel, and used by the agent through its browser tools and the browser skill. See docs/browser.md.

pub mod bidi;
pub mod browser;
pub mod cdp;
pub mod chrome;
pub mod firefox;
pub mod pipe;
pub mod sites;
pub mod skill;
pub mod snapshot;
pub mod system;
pub mod tools;
pub mod ws;

use std::sync::Arc;

/// Where the browser sends events for the app (JSON objects with a `kind`).
pub type Sink = Arc<dyn Fn(serde_json::Value) + Send + Sync>;

pub use browser::{global, Owner};
