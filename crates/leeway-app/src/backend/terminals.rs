//! The window's terminals, on this computer or on the host a project's folder is on.

use super::*;

impl Backend {
    /// Where a new terminal opens: a project's working folder (on this computer or, for a project kept on another
    /// computer, there over SSH), else the open session's working folder, else the last folder used, else the home
    /// folder. Its title and project come with it.
    pub(super) fn terminal_place(&self, project: Option<&str>) -> Res<(HostPlace, String, Option<String>)> {
        if let Some(id) = project.map(str::trim).filter(|p| !p.is_empty()) {
            let store = Projects::load(&project::default_path()).map_err(err)?;
            let p = store.find(id).map_err(err)?;
            return Ok((p.workdir.place(), p.name.clone(), Some(p.id.clone())));
        }
        if let Some(open) = self.pool.open().as_ref() {
            let place = HostPlace::local(open.workdir());
            let title = place.name();
            return Ok((place, title, None));
        }
        let dir =
            DesktopSettings::load(&home()).last_workdir.filter(|d| d.is_dir()).unwrap_or_else(leeway_host::home_dir);
        let place = HostPlace::local(&dir);
        let title = place.name();
        Ok((place, title, None))
    }

    /// Open a terminal (see [`Backend::terminal_place`] for where; in `folder` instead when it names a folder on that
    /// computer, as the window asks for the folder the terminal in front is in), sized `cols`×`rows` cells. The
    /// window's Settings > Appearance > Terminal say how many lines it keeps (`scrollback`, 10,000 when unset) and its
    /// character set; a terminal in UTF-8 gets a UTF-8 locale when the app has none.
    pub fn terminal_open(
        &self,
        project: Option<&str>,
        folder: Option<&str>,
        cols: u16,
        rows: u16,
        scrollback: Option<u32>,
        charset: Option<&str>,
    ) -> Res<TerminalInfo> {
        self.terminal_open_for(project, None, folder, cols, rows, scrollback, charset)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn terminal_open_for(
        &self,
        project: Option<&str>,
        space: Option<&str>,
        folder: Option<&str>,
        cols: u16,
        rows: u16,
        scrollback: Option<u32>,
        charset: Option<&str>,
    ) -> Res<TerminalInfo> {
        let project = project.filter(|v| !v.is_empty());
        let space = space.filter(|v| !v.is_empty());
        leeway_core::config::WorkspaceOwner::checked(project, space).map_err(err)?;
        if let Some(p) = self.project_on_host(project)? {
            return self.host_terminal_open(
                &p,
                json!({"cols": cols, "rows": rows, "scrollback": scrollback, "charset": charset, "folder": folder}),
            );
        }
        let (mut place, mut title, project) = if let Some(id) = space {
            let s = self.load_space(id)?;
            if !s.workdir.is_local() {
                return Err("remote Space terminals are not supported".into());
            }
            (s.workdir.place(), s.name, None)
        } else {
            self.terminal_place(project)?
        };
        let space = space.map(str::to_string);
        if let Some(dir) = folder.map(Path::new).filter(|d| d.is_absolute() && d.is_dir()) {
            if place.host.is_local() {
                place = HostPlace::local(dir);
                if project.is_none() && space.is_none() {
                    title = place.name();
                }
            }
        }
        let utf8 = charset.is_none_or(|c| c.trim().eq_ignore_ascii_case("utf-8"));
        let shell = Shell { locale: utf8.then(leeway_host::pty::utf8_locale).flatten(), ..Shell::default() };
        let keep = crate::terminals::kept_bytes(scrollback.unwrap_or(10_000));
        let size = Size { cols, rows };
        if let Some(k) = self.keeper.get() {
            match k.open_for(
                self.terminals.new_id(),
                &place,
                &title,
                project.clone(),
                space.clone(),
                size,
                &shell,
                keep,
            ) {
                Ok(opened) => return opened,
                // Without the keeper the terminal still opens, here; it ends when the app quits.
                Err(e) => tracing::warn!("terminal keeper: {e}"),
            }
        }
        self.terminals.open_for(&place, &title, project, space, size, &shell, keep)
    }

    /// Run the window's terminals on this computer in the terminal keeper (see [`crate::keeper`]), so they keep
    /// running when the app quits and come back when it opens again. The desktop app's daemon does this once, at start.
    pub fn keep_terminals(&self) {
        let _ = self.keeper.set(crate::keeper::Keeper::standard(self.sink.clone()));
    }

    /// Type into a terminal; `charset` is the terminal's character set (Settings > Appearance > Terminal).
    pub fn terminal_write(&self, id: u64, data: &str, charset: Option<&str>) -> Res<()> {
        if let Some(r) = self.host_terminal_call(id, "terminal_write", json!({"data": data, "charset": charset})) {
            return r.map(drop);
        }
        if let Some(r) = self.keeper.get().and_then(|k| k.write(id, data, charset)) {
            return r;
        }
        self.terminals.write(id, data, charset)
    }

    pub fn terminal_resize(&self, id: u64, cols: u16, rows: u16) -> Res<()> {
        if let Some(r) = self.host_terminal_call(id, "terminal_resize", json!({"cols": cols, "rows": rows})) {
            return r.map(drop);
        }
        if let Some(r) = self.keeper.get().and_then(|k| k.resize(id, Size { cols, rows })) {
            return r;
        }
        self.terminals.resize(id, Size { cols, rows })
    }

    /// Close a terminal; one on a host ends there, so it can be closed only while the host is connected.
    pub fn terminal_close(&self, id: u64) -> Res<()> {
        if let Some(r) = self.host_terminal_call(id, "terminal_close", json!({})) {
            r?;
            self.host_terms.remove(id);
            return Ok(());
        }
        if let Some(r) = self.keeper.get().and_then(|k| k.close(id)) {
            return r;
        }
        self.terminals.close(id)
    }

    /// This computer's terminals (the app's own and the keeper's) and those of connected hosts, oldest first.
    pub fn terminal_list(&self) -> Res<Vec<TerminalInfo>> {
        let mut list = self.terminals.list()?;
        if let Some(k) = self.keeper.get() {
            list.extend(k.list(&|| self.terminals.new_id()));
        }
        list.extend(self.host_terminals());
        list.sort_by_key(|t| t.id);
        Ok(list)
    }

    pub fn terminal_buffer(&self, id: u64) -> Res<Buffer> {
        if let Some(r) = self.host_terminal_call(id, "terminal_buffer", json!({})) {
            return serde_json::from_value(r?).map_err(err);
        }
        if let Some(r) = self.keeper.get().and_then(|k| k.buffer(id)) {
            return r;
        }
        self.terminals.buffer(id)
    }

    /// How many shells still run in this backend's terminals.
    pub fn terminals_running_here(&self) -> usize {
        self.terminals.running()
    }
}
