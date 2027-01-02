//! What the workbenches' side panels read from the open session: its folders and files, the Dev workbench's review
//! panel, the Research workbench's library, experiments and papers, and the Security workbench's findings.

use super::*;

#[path = "alphaxiv.rs"]
mod alphaxiv;

impl Backend {
    /// Show one of the open session's folders in the file manager (see [`crate::reveal`]). Desktop only: it is not
    /// among [`Backend::call`]'s commands, so the web app's server can't be asked for it.
    pub fn open_folder(&self, path: &str) -> Res<()> {
        let activity = self.session_activity()?;
        let dir = crate::reveal::allowed(&activity, path)?;
        crate::reveal::open(&dir)
    }

    /// The open session's folders: its working folder, then its source folders. The review panel reads only these.
    pub(crate) fn session_folders(&self) -> Res<Vec<PathBuf>> {
        let open = self.pool.open();
        let open = open.as_ref().ok_or("no session is open")?;
        let workdir = open.workdir();
        let mut out = vec![workdir.clone()];
        out.extend(open.sources().into_iter().filter(|s| *s != workdir));
        Ok(out)
    }

    /// The hooks of the open session, for the events the app runs itself (see [`crate::app_hooks`]).
    pub(crate) fn open_session_hooks(&self) -> Res<Option<crate::app_hooks::AppHooks>> {
        let (config, workdir, id) = {
            let open = self.pool.open();
            let Some(open) = open.as_ref() else {
                return Ok(None);
            };
            (open.config.clone(), open.workdir(), open.session_id())
        };
        let session = id.and_then(|id| Session::find_exact(&Session::root(), &id));
        crate::app_hooks::AppHooks::new(&self.registry, &config, &workdir, session).map_err(err)
    }

    /// The Dev workbench's review panel: branches, the files that differ between two sides and one file's diff.
    /// See [`crate::review`] for the actions.
    pub fn review(&self, action: &str, args: Value) -> Res<Value> {
        crate::review::run(self, action, &args)
    }

    /// The open session's folders for the Dev workbench's Files view (see [`crate::files`]): a project's own folders,
    /// on whichever computer they are, or the session's working folder and source folders.
    pub(super) fn file_roots(&self) -> Res<Vec<crate::files::Root>> {
        let (workdir, project, space, sources) = {
            let open = self.pool.open();
            let open = open.as_ref().ok_or("no session is open")?;
            // A session in a worktree shows it first, then its other folders, the project's checkout among them.
            let sources = open.in_worktree().then(|| open.sources());
            (open.workdir(), open.project.clone(), open.config.space.clone(), sources)
        };
        let mut folders: Vec<(project::Folder, &str)> = vec![];
        if let Some(sources) = sources {
            folders.push((project::Folder::local(workdir), "working"));
            folders.extend(sources.into_iter().map(|d| (project::Folder::local(d), "source")));
        } else if let Some(id) = space {
            let s = self.load_space(&id)?;
            if !s.workdir.is_local() {
                return Err("remote Space folders are not supported".into());
            }
            folders.push((s.workdir, "working"));
            folders.extend(s.sources.into_iter().map(|f| (f, "source")));
        } else if let Some(p) = project.and_then(|id| Projects::load(&project::default_path()).ok()?.get(&id).cloned())
        {
            folders.push((p.workdir.clone(), "working"));
            folders.extend(p.sources.iter().map(|f| (f.clone(), "source")));
        } else {
            folders.push((project::Folder::local(workdir), "working"));
            let activity = self.session_activity().unwrap_or(Value::Null);
            for d in activity["source_dirs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                folders.push((project::Folder::local(d), "source"));
            }
        }
        Ok(crate::files::roots(&folders))
    }

    /// The Dev workbench's Files view: `roots`, `list {root, path}`, `read {root, path}`, `pdf {root, path}` (a PDF's
    /// bytes as base64, for the PDF viewer),
    /// `save {root, path, text, crlf, version, force}` and `find {query}`. Paths are inside a root, with `/`.
    /// The Research workbench's paper library (one for all projects, in `~/.leeway/library`; see
    /// `leeway_workbench_research::library`):
    /// `list {project?}` (pinned in `project` first, each with `notes`, its notes count), `lookup {ref}` (an arXiv id
    /// or link, or a DOI, looked up on arXiv or Crossref), `add {title, authors, year?, venue?, arxiv?, doi?, url?,
    /// pdf? (base64), project? (pins it there)}` (an arXiv paper without a PDF gets arXiv's), `edit {id, title,
    /// authors, year?, venue?}`, `remove {id}`, `pin {id, project, pinned}`, `set_pdf {id, data}`, `pdf {id}`,
    /// `bibtex {id}`, `notes {id}`, `add_note {id, page, quote?, text?}`, `edit_note {id, note, text}` and
    /// `remove_note {id, note}`.
    pub fn library(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_research::library as lib;
        let home = home();
        let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let pin_owner = || -> Res<String> {
            let project = s("project");
            let space = s("space");
            use leeway_core::config::WorkspaceOwner;
            let owner = WorkspaceOwner::checked(
                Some(project.as_str()).filter(|v| !v.is_empty()),
                Some(space.as_str()).filter(|v| !v.is_empty()),
            )
            .map_err(err)?;
            match owner {
                WorkspaceOwner::Space(id) => {
                    self.load_space(id)?;
                    Ok(format!("space:{id}"))
                }
                WorkspaceOwner::Project(id) => {
                    if id.starts_with("space:") {
                        return Err("invalid Project pin owner".into());
                    }
                    Ok(id.into())
                }
                WorkspaceOwner::Standalone => Ok(String::new()),
            }
        };
        let id = s("id");
        let details = || lib::Details {
            title: s("title"),
            authors: args
                .get("authors")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter().filter_map(Value::as_str).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
                })
                .unwrap_or_default(),
            year: args.get("year").and_then(Value::as_u64).and_then(|y| u32::try_from(y).ok()),
            venue: s("venue"),
            arxiv: s("arxiv"),
            doi: s("doi"),
            url: s("url"),
        };
        let bytes = |k: &str| -> Res<Option<Vec<u8>>> {
            use base64::Engine as _;
            match args.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()) {
                None => Ok(None),
                Some(v) => base64::engine::general_purpose::STANDARD
                    .decode(v)
                    .map(Some)
                    .map_err(|_| "the PDF didn't come through".to_string()),
            }
        };
        let paper = |p: &lib::Paper| {
            let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
            v["notes"] = json!(lib::notes(&home, &p.id).len());
            v
        };
        match action {
            "list" => {
                let project = pin_owner()?;
                let mut list = lib::papers(&home);
                lib::sort(&mut list, Some(project.as_str()).filter(|p| !p.is_empty()));
                let counts = lib::note_counts(&home);
                let papers: Vec<Value> = list
                    .iter()
                    .map(|p| {
                        let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
                        v["notes"] = json!(counts.get(&p.id).copied().unwrap_or(0));
                        v
                    })
                    .collect();
                Ok(json!({"papers": papers}))
            }
            "alphaxiv_folders" => self.alphaxiv_read(None),
            "alphaxiv_search" => self.alphaxiv_read(Some(&s("query"))),
            "alphaxiv_import" => {
                let arxiv = alphaxiv::public_arxiv_id(&id)
                    .ok_or("Only a public arXiv paper can be imported here. Open other papers on alphaXiv.")?;
                let owner = pin_owner()?;
                // Preserve existing hand-edited metadata, PDF and notes; no remote writes.
                if let Some(p) = lib::papers(&home).into_iter().find(|p| p.arxiv.eq_ignore_ascii_case(&arxiv)) {
                    // The UI labels an existing paper Open, not Pin.
                    return Ok(json!({"paper": paper(&p), "added": false}));
                }
                let mut d = lib::lookup(&lib::Ref::Arxiv(arxiv.clone()))?;
                d.url = format!("https://www.alphaxiv.org/abs/{arxiv}");
                let (p, fresh) = lib::import_alphaxiv(&home, d, Some(owner.as_str()).filter(|v| !v.is_empty()))?;
                let p = if fresh {
                    match lib::fetch_arxiv_pdf(&arxiv) {
                        Ok(bytes) => {
                            lib::set_pdf_if_missing(&home, &p.id, &bytes).or_else(|_| lib::get(&home, &p.id))?
                        }
                        // Keep metadata when the public PDF cannot be fetched. Re-read
                        // the record in case the person edited or removed it meanwhile.
                        Err(_) => lib::get(&home, &p.id)?,
                    }
                } else {
                    p
                };
                Ok(json!({"paper": paper(&p), "added": fresh}))
            }
            "lookup" => {
                let r = s("ref");
                let parsed = lib::parse_ref(&r).ok_or("That isn't an arXiv link or id, or a DOI.")?;
                serde_json::to_value(lib::lookup(&parsed)?).map_err(err)
            }
            "add" => {
                let d = details();
                let mut pdf = bytes("pdf")?;
                let source = if pdf.is_some() && d.arxiv.is_empty() && d.doi.is_empty() {
                    "pdf"
                } else if !d.arxiv.is_empty() {
                    "arxiv"
                } else if !d.doi.is_empty() {
                    "doi"
                } else {
                    "manual"
                };
                if pdf.is_none() && !d.arxiv.is_empty() {
                    pdf = lib::fetch_arxiv_pdf(&d.arxiv).ok();
                }
                let project = pin_owner()?;
                let (p, fresh) =
                    lib::add(&home, d, source, pdf.as_deref(), Some(project.as_str()).filter(|p| !p.is_empty()))?;
                Ok(json!({"paper": paper(&p), "added": fresh}))
            }
            "edit" => Ok(paper(&lib::edit(&home, &id, details())?)),
            "remove" => lib::remove(&home, &id).map(|()| Value::Null),
            "pin" => {
                let on = args.get("pinned").and_then(Value::as_bool).unwrap_or(true);
                Ok(paper(&lib::pin(&home, &id, &pin_owner()?, on)?))
            }
            "set_pdf" => {
                let data = bytes("data")?.ok_or("no PDF was chosen")?;
                Ok(paper(&lib::set_pdf(&home, &id, &data)?))
            }
            "pdf" => {
                let p = lib::get(&home, &id)?;
                if !p.pdf {
                    return Err(format!("{} has no PDF yet", p.title));
                }
                let data = std::fs::read(lib::pdf_path(&home, &id)).map_err(|e| format!("can't read its PDF: {e}"))?;
                Ok(json!({"data": b64(&data)}))
            }
            "bibtex" => Ok(json!({"text": lib::bibtex(&lib::get(&home, &id)?)})),
            "notes" => serde_json::to_value(lib::notes(&home, &id)).map_err(err),
            "add_note" => {
                let page = args.get("page").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
                serde_json::to_value(lib::add_note(&home, &id, page, &s("quote"), &s("text"))?).map_err(err)
            }
            "edit_note" => serde_json::to_value(lib::edit_note(&home, &id, &s("note"), &s("text"))?).map_err(err),
            "remove_note" => lib::remove_note(&home, &id, &s("note")).map(|()| Value::Null),
            other => Err(format!("unknown library action {other}")),
        }
    }

    fn panel_owner(&self, args: &Value) -> Res<(String, bool, PathBuf)> {
        let field = |key: &str| args.get(key).and_then(Value::as_str).filter(|v| !v.is_empty());
        use leeway_core::config::WorkspaceOwner;
        match WorkspaceOwner::checked(field("project"), field("space")).map_err(err)? {
            WorkspaceOwner::Space(id) => {
                let s = self.load_space(id)?;
                let dir = s.workdir.local_path().ok_or("remote Space resources are not supported")?.to_path_buf();
                Ok((id.into(), true, dir))
            }
            WorkspaceOwner::Project(id) => {
                let store = Projects::load(&project::default_path()).map_err(err)?;
                let p = store.get(id).ok_or("no such project")?;
                let dir = p.workdir.local_path().ok_or("remote bot resources are not supported")?.to_path_buf();
                Ok((id.into(), false, dir))
            }
            WorkspaceOwner::Standalone => Err("this resource needs a workspace".into()),
        }
    }

    /// The Research workbench's experiments of one project (see `leeway_workbench_research::experiments`). Actions:
    /// `list {project}` (each without its blocks), `get {project, id}` (with its blocks, media filled in), `create
    /// {project, title, question?}`, `edit {project, id, title?, question?}`, `status {project, id, status, note?}` and
    /// `remove {project, id}`. Changes made here are by `you`.
    pub fn experiments(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_research::experiments as xp;
        let home = home();
        let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let opt = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
        let field = |key: &str| args.get(key).and_then(Value::as_str).filter(|v| !v.is_empty());
        let project =
            match leeway_core::config::WorkspaceOwner::checked(field("project"), field("space")).map_err(err)? {
                leeway_core::config::WorkspaceOwner::Space(id) => {
                    let s = self.load_space(id)?;
                    if !s.workdir.is_local() {
                        return Err("remote Space experiments are not supported".into());
                    }
                    format!("space:{id}")
                }
                leeway_core::config::WorkspaceOwner::Project(id) if !id.starts_with("space:") => id.into(),
                _ => return Err("experiments belong to a project or Space".into()),
            };
        let id = s("id");
        let brief = |x: &xp::Experiment| {
            let mut v = serde_json::to_value(x).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                o.remove("blocks");
            }
            v
        };
        match action {
            "list" => Ok(json!({"experiments": xp::list(&home, &project).iter().map(brief).collect::<Vec<_>>()})),
            "get" => {
                let x = xp::get(&home, &project, &id)?;
                Ok(xp::shown(&x, &Session::root(), &project, TEXT_SHOW_MAX))
            }
            "create" => Ok(brief(&xp::create(&home, &project, &s("title"), &s("question"), xp::YOU, |_| Ok(()))?)),
            "edit" => Ok(brief(&xp::edit(
                &home,
                &project,
                &id,
                opt("title").as_deref(),
                opt("question").as_deref(),
                xp::YOU,
            )?)),
            "status" => {
                Ok(brief(&xp::set_status(&home, &project, &id, &s("status"), opt("note").as_deref(), None, xp::YOU)?))
            }
            "remove" => {
                xp::remove(&home, &project, &id)?;
                Ok(json!({"removed": id}))
            }
            other => Err(format!("unknown experiments action {other:?}")),
        }
    }

    /// The Research workbench's paper editor: `build {root, path}` builds the LaTeX paper a file of the session's
    /// folders is part of (see [`leeway_workbench_research::paper::build`]), and answers whether it built, the PDF's
    /// path in that folder, the errors and warnings and the end of Tectonic's output; `cites` lists the library's papers
    /// for `\cite{` completion; `tectonic` says whether Tectonic is downloaded yet. Papers on another computer aren't
    /// built yet.
    pub fn paper(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_research::paper;
        match action {
            "cites" => Ok(json!({"papers": paper::citable(&home())})),
            "tectonic" => {
                Ok(json!({"ready": paper::tectonic_ready(&home()).is_some(), "version": paper::TECTONIC_VERSION}))
            }
            "build" => {
                let roots = self.file_roots()?;
                let id = args.get("root").and_then(Value::as_u64).unwrap_or(0) as usize;
                let r = roots.get(id).ok_or_else(|| format!("no folder {id} in this session"))?;
                if r.info.host != "local" {
                    return Err("papers on another computer can't be built from here yet".into());
                }
                let path = args.get("path").and_then(Value::as_str).unwrap_or("");
                let rel = crate::files::components(path)?;
                let top = std::fs::canonicalize(&r.path).map_err(|_| format!("{} doesn't exist", r.path))?;
                let file = std::fs::canonicalize(rel.iter().fold(top.clone(), |p, c| p.join(c)))
                    .map_err(|_| format!("{path} doesn't exist"))?;
                if !file.starts_with(&top) {
                    return Err(format!("{path} leads outside the folder"));
                }
                let run = paper::Runner { command: &paper::plain, cancel: None };
                let b = paper::build(&home(), &file, &top, &run)?;
                let rel_of = |p: &Path| {
                    p.strip_prefix(&top)
                        .map(|r| {
                            r.components()
                                .map(|c| c.as_os_str().to_string_lossy().to_string())
                                .collect::<Vec<_>>()
                                .join("/")
                        })
                        .ok()
                };
                Ok(json!({
                    "ok": b.ok,
                    "summary": paper::summary(&b),
                    "root": rel_of(&b.root),
                    "pdf": b.pdf.as_deref().and_then(rel_of),
                    "issues": b.issues,
                    "bib": {"file": b.bib.file.as_deref().and_then(rel_of), "added": b.bib.added, "missing": b.bib.missing},
                    "log": b.log,
                    "secs": b.secs,
                    "at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0),
                }))
            }
            other => Err(format!("unknown paper action {other:?}")),
        }
    }

    /// The Security workbench's vulnerability database, shared by every security project (see
    /// `leeway_workbench_security::vulndb`). Actions: `vulns_status` (when each source was read, whether an update is
    /// running, the products with the most entries; it starts the daily update when the copy is a day old),
    /// `vulns_search {query, version, severity, known_exploited, exploit, limit}`, `vuln_get {id}`, `vuln_write
    /// {change, add}` (the person's entry or change) and `vulns_update` (reads the public feeds in the background).
    pub fn vulns(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_security::vulndb as vdb;
        let home = home();
        let shown = |v: &vdb::Vuln| {
            let mut j = serde_json::to_value(v).unwrap_or(Value::Null);
            j["nvd"] = v.nvd_url().into();
            j["headline"] = v.headline().into();
            j["fixed"] = json!(v.fixed());
            if let Some(list) = j.get_mut("exploits").and_then(Value::as_array_mut) {
                for (e, x) in list.iter_mut().zip(&v.exploits) {
                    e["url"] = x.url().into();
                    e["label"] = x.label().into();
                }
            }
            if let Some(list) = j.get_mut("affected").and_then(Value::as_array_mut) {
                for (a, x) in list.iter_mut().zip(&v.affected) {
                    a["versions"] = x.versions().into();
                    a["name"] = x.name().into();
                    a["fixed_in"] = x.fixed_in().into();
                }
            }
            j
        };
        match action {
            "vulns_status" => {
                // Desktop owns the explicit catalog preparation step. The CLI
                // and agent's ordinary reads never create or repair catalog files.
                vdb::prepare(&home)?;
                if vdb::due(&home)? {
                    vdb::start(home.clone())?;
                }
                let st = vdb::status(&home)?;
                let products: Vec<Value> =
                    vdb::products(&home, 12)?.into_iter().map(|(k, n)| json!({"key": k, "count": n})).collect();
                Ok(json!({"status": st, "products": products, "empty": vdb::is_empty(&home)?}))
            }
            "vulns_search" => {
                let q: vdb::Query = serde_json::from_value(args).map_err(|e| format!("not a search: {e}"))?;
                let f = vdb::search(&home, &q)?;
                Ok(
                    json!({"entries": f.entries.iter().map(shown).collect::<Vec<_>>(), "total": f.total, "products": f.products}),
                )
            }
            "vuln_get" => {
                let id = args.get("id").and_then(Value::as_str).unwrap_or("");
                Ok(shown(&vdb::get(&home, id)?))
            }
            "vuln_write" => {
                let c: vdb::Change = serde_json::from_value(args.get("change").cloned().unwrap_or(Value::Null))
                    .map_err(|e| format!("not an entry: {e}"))?;
                let add = args.get("add").and_then(Value::as_bool).unwrap_or(false);
                Ok(shown(&vdb::write(&home, c, vdb::YOU, add)?))
            }
            "vulns_update" => {
                let started = vdb::start(home.clone())?;
                let st = vdb::status(&home)?;
                if !started && !st.running && vdb::updating() {
                    return Err("The previous catalog refresh is still finishing. Try again shortly.".into());
                }
                Ok(json!({"status": st}))
            }
            other => Err(format!("unknown security action {other:?}")),
        }
    }

    /// The Security workbench's engagement of one project (see `leeway_workbench_security::engagement`). Actions:
    /// `get {project}` (its `engagement.md`: the text, empty when there is none yet, and the targets read from it) and
    /// `create {project}` (start the file from the template); the project's assessments and reports are below.
    pub fn security(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_security::engagement as eng;
        let home = home();
        if action.starts_with("vuln") {
            return self.vulns(action, args);
        }
        let (project, is_space, dir) = self.panel_owner(&args)?;
        if !is_space {
            eng::migrate(&home, &project, &dir);
        }
        let folder = || -> Res<PathBuf> { Ok(dir.clone()) };
        match action {
            "get" | "create" => {
                let dir = folder()?;
                if action == "create" {
                    eng::create(&dir)?;
                }
                let e = eng::read(&dir);
                Ok(json!({"text": e.text, "file": eng::FILE, "targets": e.targets}))
            }
            // The project's assessments and findings (files in its folder), with the engagement's targets for the
            // coverage grid.
            "assessments" => {
                use leeway_workbench_security::assessments as asm;
                let dir = folder()?;
                let dir = dir.as_path();
                let targets = eng::read(dir).targets;
                // With each file's text, so the panel can show it as it was written.
                let with_text = |v: Result<Value, serde_json::Error>, text: String| {
                    v.map(|mut v| {
                        v["text"] = text.into();
                        v
                    })
                };
                let assessments = asm::assessments(dir)
                    .into_iter()
                    .map(|a| with_text(serde_json::to_value(&a), a.text))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                let findings = asm::findings(dir)
                    .into_iter()
                    .map(|f| with_text(serde_json::to_value(&f), f.text))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                Ok(json!({"assessments": assessments, "findings": findings, "targets": targets}))
            }
            // The project's reports (`reports`: each without its blocks, with how many live parts are out of date),
            // one report as the app shows it (`report {id}`: its blocks, media filled in, and `stale`, the live
            // blocks out of date), and the person's Update of a report's live parts (`report_update {id}`).
            "reports" | "report" | "report_update" => {
                use leeway_workbench_security::reports as rp;
                let dir = folder()?;
                let dir = dir.as_path();
                let e = Some(eng::read(dir)).filter(|e| !e.is_empty());
                let src = if is_space {
                    rp::Sources::read(dir, e).with_space_chats(&home, &project)
                } else {
                    rp::Sources::read(dir, e).with_chats(&home, &project)
                };
                let shown = |r: &rp::Report, blocks: bool| {
                    let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
                    v["file"] = r.file().into();
                    v["stale"] = json!(rp::stale(r, &src));
                    if let Some(o) = v.as_object_mut() {
                        if !blocks {
                            o.remove("blocks");
                        } else if let Some(b) = o.get_mut("blocks").and_then(Value::as_array_mut) {
                            let all = if is_space {
                                leeway_core::artifact::in_space(&Session::root(), &project)
                            } else {
                                leeway_core::artifact::in_project(&Session::root(), &project)
                            };
                            let mut lookup =
                                |aid: &str| all.iter().find(|f| f.entry.id == aid).map(|f| (f.entry.clone(), f.path()));
                            leeway_core::canvas::fill_media(b, &mut lookup, TEXT_SHOW_MAX);
                        }
                    }
                    v
                };
                let id = args.get("id").and_then(Value::as_str).unwrap_or("");
                match action {
                    "reports" => {
                        Ok(json!({"reports": rp::list(dir).iter().map(|r| shown(r, false)).collect::<Vec<_>>()}))
                    }
                    "report" => Ok(shown(&rp::get(dir, id)?, true)),
                    _ => {
                        let (r, changed) = rp::refresh(dir, id, &src, rp::YOU)?;
                        let mut v = shown(&r, true);
                        v["changed"] = json!(changed);
                        Ok(v)
                    }
                }
            }
            other => Err(format!("unknown security action {other:?}")),
        }
    }

    pub fn files(&self, action: &str, args: Value) -> Res<Value> {
        use crate::files;
        // A chat on an SSH host reads its own folders there.
        if let Some(on) = self.open_on_host() {
            return self.files_on_host(on?, action, args);
        }
        let roots = self.file_roots()?;
        let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let b = |k: &str| args.get(k).and_then(Value::as_bool).unwrap_or(false);
        let root = args.get("root").and_then(Value::as_u64).unwrap_or(0) as usize;
        let to = |v: Result<Value, serde_json::Error>| v.map_err(err);
        match action {
            "roots" => to(serde_json::to_value(roots.iter().map(|r| &r.info).collect::<Vec<_>>())),
            "list" => to(serde_json::to_value(files::list(&roots, root, &s("path"))?)),
            "read" => to(serde_json::to_value(files::read(&roots, root, &s("path"))?)),
            "pdf" => Ok(json!({"data": b64(&files::pdf(&roots, root, &s("path"))?)})),
            "save" => {
                let text = args.get("text").and_then(Value::as_str).ok_or("save needs text")?;
                to(serde_json::to_value(files::save(
                    &roots,
                    root,
                    &s("path"),
                    text,
                    b("crlf"),
                    &s("version"),
                    b("force"),
                )?))
            }
            "copy" => {
                let to = args.get("to_root").and_then(Value::as_u64).unwrap_or(0) as usize;
                Ok(json!({"path": files::copy(&roots, root, &s("path"), to, &s("to"), b("dir"))?}))
            }
            "find" => {
                let (found, more) = files::find(&roots, &s("query"))?;
                to(Ok(json!({"found": found, "more": more})))
            }
            "part" => {
                // A part of a picture, recording or video, for a window on another computer (see
                // [`crate::media::file_part`]).
                let from = args.get("from").and_then(Value::as_u64).unwrap_or(0);
                let length = args.get("length").and_then(Value::as_u64).unwrap_or(0);
                let (size, bytes) = crate::media::file_part(&roots, &s("path"), from, length, &self.media)?;
                Ok(json!({"size": size, "data": b64(&bytes)}))
            }
            "mention" => {
                let mut lists = vec![];
                for r in &roots {
                    lists.push(self.walked(r)?);
                }
                let infos: Vec<files::RootInfo> = roots.iter().map(|r| r.info.clone()).collect();
                let paths: Vec<String> = roots.iter().map(|r| r.path.clone()).collect();
                let found = files::mentions(&infos, &paths, &lists, &s("query"), files::MENTION_LIMIT);
                to(Ok(json!({"roots": infos, "found": found})))
            }
            other => Err(format!("unknown files action {other}")),
        }
    }

    /// One of the open session's pictures, recordings or videos for the window (`path` is what follows
    /// `leeway-media://localhost/file`; see [`crate::media::serve_file`]).
    pub fn serve_file(&self, path: &str, range: Option<&str>) -> crate::media::Reply {
        // A project's own files for the Studio panels, on this computer or its host: `/p/<project>/<path>`.
        if let Some((space, enc)) = path.strip_prefix("/s/").and_then(|r| r.split_once('/')) {
            return self.serve_space_file(space, enc.split(['?', '#']).next().unwrap_or(""), range);
        }
        if let Some((project, enc)) = path.strip_prefix("/p/").and_then(|r| r.split_once('/')) {
            return self.serve_project_file(project, enc.split(['?', '#']).next().unwrap_or(""), range);
        }
        if let Some(on) = self.open_on_host() {
            return self.serve_file_on_host(on, path, range);
        }
        match self.file_roots() {
            Ok(roots) => crate::media::serve_file(&roots, path, range, &self.media),
            Err(_) => crate::media::Reply {
                status: 404,
                headers: vec![("Content-Type", "text/plain; charset=utf-8".into())],
                body: b"no session is open".to_vec(),
            },
        }
    }

    /// A folder's files for the @ menu: the walk from the last few seconds, else a new one.
    pub(super) fn walked(&self, r: &crate::files::Root) -> Res<Vec<String>> {
        let key = r.info.label.clone();
        if let Some((at, files)) = self.walks.lock().map_err(err)?.get(&key) {
            if at.elapsed() < WALK_FRESH {
                return Ok(files.clone());
            }
        }
        let (files, _) = r.host.walk(&r.path, crate::files::WALK_LIMIT)?;
        let mut walks = self.walks.lock().map_err(err)?;
        walks.retain(|_, (at, _)| at.elapsed() < WALK_FRESH);
        walks.insert(key, (std::time::Instant::now(), files.clone()));
        Ok(files)
    }
}
