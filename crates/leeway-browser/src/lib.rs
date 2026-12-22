//! Leeway's browser: whichever browser is installed on the computer (Chrome, Chromium, Edge or Brave, driven over the
//! Chrome DevTools Protocol, or Firefox, over WebDriver BiDi), opened in a window of its own and used by the agent
//! through the `browser` command, as the browser skill says. See docs/browser.md.

pub mod cdp;
pub mod chrome;
pub mod cli;
pub mod driver;
pub mod firefox;
pub mod keys;
pub mod launch;
pub mod skill;
pub mod system;
pub mod ws;
