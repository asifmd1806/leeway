//! Profiles: which one a chat's tabs use, clearing one (signing it out of every site), and showing a profile's
//! Chrome in a window of its own for what the panel can't do (passkeys, checks that want a real window).

use super::{global, stop, Browsers};
use crate::sites;
use anyhow::{anyhow, bail, Result};
use serde_json::json;
use std::path::Path;
use std::time::Duration;

/// The profile a chat of `project` uses: the project's own, or the one shared by everything.
pub fn profile_key(project: Option<&str>) -> Result<String> {
    let project = project.ok_or_else(|| anyhow!("The browser works in project chats; this chat has no project."))?;
    // In the person's own Chrome, every project's tabs share its sign-ins.
    if crate::extension::in_use() {
        return Ok(crate::extension::KEY.into());
    }
    Ok(match sites::current().profiles {
        sites::Profiles::Shared => "_shared".into(),
        sites::Profiles::Project => format!("p-{project}"),
    })
}

/// How much a profile keeps on disk (sign-ins, cookies, cache), in bytes.
pub fn data_size(key: &str) -> u64 {
    dir_size(&crate::chrome::profile_dir(key))
}

fn dir_size(p: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(p) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

impl Browsers {
    /// Clear a profile: close its tabs and its Chrome, then delete its folder, which signs it out of every site and
    /// empties its cache, cookies and storage. The next tab starts a fresh profile.
    pub fn clear_data(&'static self, key: &str) -> Result<()> {
        if key == crate::extension::KEY {
            bail!("Leeway doesn't clear your own Chrome's data.");
        }
        let starting = {
            let st = self.lock();
            st.launching.contains(key) || st.restarting.contains(key)
        };
        if starting {
            bail!("The browser is starting; try again in a moment.");
        }
        let tabs: Vec<String> = self.lock().tabs.values().filter(|t| t.chrome == key).map(|t| t.id.clone()).collect();
        for t in tabs {
            let _ = self.close(&t);
        }
        let chrome = {
            let mut st = self.lock();
            st.windowed.remove(key);
            st.chromes.remove(key)
        };
        if let Some(c) = chrome {
            stop(&c);
        }
        let dir = crate::chrome::profile_dir(key);
        // Chrome may take a moment to let go of its files.
        for i in 0..10 {
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) if i == 9 => return Err(anyhow!("Couldn't delete the browser data: {e}")),
                Err(_) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
        Ok(())
    }

    /// Show the tab's Chrome in a window (`open`), or put it back in the panel only. Every tab of that profile goes
    /// along, keeping its page; closing the window puts them back too.
    pub fn set_window(&'static self, tab: &str, open: bool) -> Result<()> {
        let t = self.tab(tab).ok_or_else(|| anyhow!("That browser tab is closed."))?;
        if !open && t.chrome == crate::extension::KEY {
            bail!("This tab is in your own Chrome.");
        }
        if open && t.window {
            // Already in a window: bring this tab to the front.
            if let Some(c) = self.lock().chromes.get(&t.chrome).map(|c| c.conn.clone()) {
                let _ = c.call(None, "Target.activateTarget", json!({"targetId": t.target}));
            }
            return Ok(());
        }
        self.restart(&t.chrome, open)
    }

    /// Start a profile's Chrome again, in a window or not, and move its tabs to it at the pages they showed.
    pub(super) fn restart(&'static self, key: &str, window: bool) -> Result<()> {
        {
            let mut st = self.lock();
            if st.restarting.contains(key) || st.launching.contains(key) {
                bail!("The browser is starting; try again in a moment.");
            }
            let running = st.chromes.get(key).is_some_and(|c| !c.conn.is_closed());
            if running && st.windowed.contains(key) == window {
                return Ok(());
            }
            st.restarting.insert(key.to_string());
        }
        let mut done = self.restart_now(key, window);
        if let Err(e) = &done {
            if window {
                // No window could open (no display, say): keep the tabs in the panel.
                let _ = self.restart_now(key, false);
                done = Err(anyhow!("Couldn't open a window: {e}"));
            }
        }
        let mut st = self.lock();
        st.restarting.remove(key);
        self.changed.notify_all();
        done
    }

    fn restart_now(&'static self, key: &str, window: bool) -> Result<()> {
        let old = self.lock().chromes.remove(key);
        if let Some(c) = old {
            stop(&c);
        }
        let tabs: Vec<(String, String)> = {
            let st = self.lock();
            let mut t: Vec<_> = st.tabs.values().filter(|t| t.chrome == key).map(|t| (t.id.clone(), t.url.clone())).collect();
            t.sort_by_key(|(id, _)| id[1..].parse::<u64>().unwrap_or(0));
            t
        };
        let chrome = self.launch(key, window)?;
        {
            let mut st = self.lock();
            st.chromes.insert(key.to_string(), chrome.clone());
            if window {
                st.windowed.insert(key.to_string());
            } else {
                st.windowed.remove(key);
            }
        }
        if !tabs.is_empty() {
            if let Ok(mut idle) = chrome.idle_since.lock() {
                *idle = None;
            }
        }
        for (id, url) in tabs {
            let Ok((target, cdp)) = self.new_target(&chrome) else {
                self.forget(&id);
                continue;
            };
            self.update(&id, |t| {
                t.target = target;
                t.cdp = cdp;
                t.window = window;
                t.refs.clear();
                t.mark = None;
                t.pending = None;
                t.chooser = None;
                t.blocked = None;
                t.visible = false;
            });
            if !url.is_empty() && url != "about:blank" {
                let _ = self.go(&id, &url);
            }
            if let Some((w, h, s)) = self.tab(&id).and_then(|t| t.panel) {
                let _ = self.show(&id, w, h, s);
            }
        }
        let initial = chrome.initial.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for t in initial {
            chrome.conn.post(None, "Target.closeTarget", json!({"targetId": t}));
        }
        Ok(())
    }

    /// A tab's page closed in Chrome. In a window, closing the window's last page (or the window) puts the tabs
    /// back in the panel; closing one page among others closes that tab.
    pub(super) fn on_target_gone(&'static self, chrome: &str, tab: &str) {
        let (windowed, restarting) = {
            let st = self.lock();
            (st.windowed.contains(chrome), st.restarting.contains(chrome))
        };
        if restarting {
            return;
        }
        if !windowed {
            self.forget(tab);
            return;
        }
        let (key, tab) = (chrome.to_string(), tab.to_string());
        let _ = std::thread::Builder::new().name("leeway-browser-window".into()).spawn(move || {
            let b = global();
            std::thread::sleep(Duration::from_millis(600));
            let conn = b.lock().chromes.get(&key).map(|c| c.conn.clone());
            let Some(conn) = conn.filter(|c| !c.is_closed()) else {
                // Chrome quit with its window; its "closed" puts the tabs back.
                return;
            };
            let pages = conn.call(None, "Target.getTargets", json!({})).ok().map(|t| t["targetInfos"].as_array().into_iter().flatten().filter(|t| t["type"] == "page").count());
            if pages == Some(0) {
                let _ = b.restart(&key, false);
            } else {
                b.forget(&tab);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_add_up_the_profile_folder() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("p-x");
        assert_eq!(dir_size(&dir), 0);
        std::fs::create_dir_all(dir.join("Default/Cache")).unwrap();
        std::fs::write(dir.join("Default/Cookies"), vec![0u8; 1000]).unwrap();
        std::fs::write(dir.join("Default/Cache/a"), vec![0u8; 500]).unwrap();
        assert_eq!(dir_size(&dir), 1500);
    }
}
