//! [`Backend::call`]: every command by name, with its arguments as a JSON object, the way the web app's server and the
//! desktop app's `through_call` commands reach the backend.

use super::*;

impl Backend {
    /// Run a command by name, with its arguments as a JSON object: how the web app calls the backend.
    pub fn call(&self, cmd: &str, args: Value) -> Res<Value> {
        fn arg<T: for<'de> Deserialize<'de>>(args: &Value) -> Res<T> {
            serde_json::from_value(if args.is_null() { json!({}) } else { args.clone() })
                .map_err(|e| format!("bad arguments: {e}"))
        }
        fn out<T: Serialize>(v: T) -> Res<Value> {
            serde_json::to_value(v).map_err(err)
        }
        #[derive(Deserialize)]
        struct Save {
            settings: DesktopSettings,
            #[serde(default)]
            keys: BTreeMap<String, String>,
        }
        #[derive(Deserialize)]
        struct Dir {
            #[serde(default)]
            workdir: String,
            project: Option<String>,
            space: Option<String>,
        }
        #[derive(Deserialize)]
        struct ProjectEdit {
            id: String,
            edit: Edit,
        }
        #[derive(Deserialize)]
        struct Archive {
            id: String,
            archived: bool,
        }
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        #[derive(Deserialize)]
        struct AddTask {
            chat: String,
            text: String,
        }
        #[derive(Deserialize)]
        struct Chat {
            chat: String,
        }
        #[derive(Deserialize)]
        struct BotDismiss {
            id: String,
            key: String,
        }
        #[derive(Deserialize)]
        struct Ids {
            ids: Vec<String>,
            #[serde(default)]
            archived: bool,
        }
        #[derive(Deserialize)]
        struct SectionName {
            #[serde(default)]
            id: String,
            name: String,
        }
        #[derive(Deserialize)]
        struct SectionMove {
            id: String,
            to: usize,
        }
        #[derive(Deserialize)]
        struct Name {
            name: String,
        }
        #[derive(Deserialize)]
        struct InstallWorkbench {
            #[serde(default)]
            name: Option<String>,
            #[serde(default)]
            path: Option<String>,
            #[serde(default)]
            replace: bool,
        }
        #[derive(Deserialize)]
        struct PanelArgs {
            workbench: String,
            panel: String,
        }
        #[derive(Deserialize)]
        struct Rename {
            id: String,
            title: String,
        }
        #[derive(Deserialize)]
        struct Pin {
            id: String,
            pinned: bool,
        }
        #[derive(Deserialize)]
        struct View {
            id: String,
            view: Option<String>,
        }
        #[derive(Deserialize)]
        struct Text {
            text: String,
        }
        #[derive(Deserialize)]
        struct Server {
            server: String,
        }
        #[derive(Deserialize)]
        struct ReplyRef {
            session_id: String,
            #[serde(default)]
            turn: usize,
            reply_key: String,
        }
        #[derive(Deserialize)]
        struct SessionRef {
            session_id: String,
        }
        #[derive(Deserialize)]
        struct MessageRef {
            session_id: String,
            message: usize,
            text: String,
        }
        #[derive(Deserialize)]
        struct EditRef {
            message: usize,
            text: String,
            new_text: String,
        }
        #[derive(Deserialize)]
        struct NewBookmark {
            session_id: String,
            #[serde(default)]
            turn: usize,
            text: String,
            #[serde(default)]
            message: String,
        }
        #[derive(Deserialize)]
        struct ModelArg {
            model: String,
        }
        #[derive(Deserialize)]
        struct Mode {
            mode: String,
        }
        #[derive(Deserialize)]
        struct CheckModel {
            provider: String,
            model: String,
        }
        #[derive(Deserialize)]
        struct ProviderModels {
            provider: String,
            #[serde(default)]
            refresh: bool,
        }
        #[derive(Deserialize)]
        struct Answer {
            worker: u64,
            allow: bool,
            #[serde(default)]
            call_id: Option<String>,
            #[serde(default)]
            approval_id: Option<String>,
        }
        #[derive(Deserialize)]
        struct TermOpen {
            #[serde(default)]
            project: Option<String>,
            #[serde(default)]
            space: Option<String>,
            #[serde(default)]
            folder: Option<String>,
            #[serde(default = "cols80")]
            cols: u16,
            #[serde(default = "rows24")]
            rows: u16,
            #[serde(default)]
            scrollback: Option<u32>,
            #[serde(default)]
            charset: Option<String>,
        }
        fn cols80() -> u16 {
            80
        }
        fn rows24() -> u16 {
            24
        }
        #[derive(Deserialize)]
        struct TermId {
            id: u64,
        }
        #[derive(Deserialize)]
        struct TermWrite {
            id: u64,
            data: String,
            #[serde(default)]
            charset: Option<String>,
        }
        #[derive(Deserialize)]
        struct TermSize {
            id: u64,
            cols: u16,
            rows: u16,
        }
        if let Some(r) = self.workbench_on_host(cmd, &args) {
            return r;
        }
        if let Some(r) = self.fork_on_host(cmd, &args) {
            return r.and_then(|o| serde_json::to_value(o).map_err(err));
        }
        match cmd {
            "get_app_info" => out(self.app_info()?),
            // Settings > Web app: the browsers signed in to `leeway serve`, and signing one out (every one when no id
            // is given).
            "web_devices" => out(crate::web::devices::list(&leeway_core::config::home())),
            "web_sign_out" => {
                let id = args.get("id").and_then(Value::as_str);
                crate::web::devices::remove(&leeway_core::config::home(), id)?;
                out(Value::Null)
            }
            "save_settings" => {
                let a: Save = arg(&args)?;
                let info = self.save_settings(a.settings, a.keys)?;
                self.push_settings_everywhere();
                out(info)
            }
            // Voice mode in a bot's own chat (see [`voice`]): the speech-to-speech models there are, start a
            // conversation with bot `bot` (on its own voice model, else Settings > Voice's), stop it, how it goes, and stop the reply playing.
            "voice_status" => out(self.voice_status()),
            "voice_start" => {
                let bot = args.get("bot").and_then(Value::as_str).ok_or("voice_start needs a bot")?;
                out(self.voice_start(bot)?)
            }
            "voice_stop" => out(self.voice_stop()),
            "voice_poll" => out(self.voice_poll()),
            "voice_hush" => {
                self.voice_hush();
                out(Value::Null)
            }
            "use_key_store" => {
                #[derive(Deserialize)]
                struct Use {
                    mode: String,
                }
                let a: Use = arg(&args)?;
                let info = self.use_key_store(&a.mode)?;
                self.push_settings_everywhere();
                out(info)
            }
            "log_message" => {
                #[derive(Deserialize)]
                struct Log {
                    level: String,
                    message: String,
                    place: Option<String>,
                }
                let a: Log = arg(&args)?;
                self.log_from_ui(&a.level, &a.message, a.place.as_deref());
                out(())
            }
            "list_sessions" => out(self.query_sessions(arg(&args)?)),
            "new_session" => {
                let a: Dir = arg(&args)?;
                out(self.new_session(&a.workdir, a.project.as_deref(), a.space.as_deref())?)
            }
            "archive_session" => {
                let a: Archive = arg(&args)?;
                out(self.archive_session(&a.id, a.archived)?)
            }
            "rename_session" => {
                let a: Rename = arg(&args)?;
                out(self.rename_session(&a.id, &a.title)?)
            }
            "pin_session" => {
                let a: Pin = arg(&args)?;
                out(self.pin_session(&a.id, a.pinned)?)
            }
            "set_session_view" => {
                let a: View = arg(&args)?;
                out(self.set_session_view(&a.id, a.view.as_deref())?)
            }
            "delete_session" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    #[serde(default)]
                    remove_worktree: bool,
                }
                let a: A = arg(&args)?;
                out(self.delete_session_and(&a.id, a.remove_worktree)?)
            }
            "worktree_unsaved" => out(self.worktree_unsaved(&arg::<Id>(&args)?.id)?),
            "running_sessions" => out(self.running_sessions()),
            "mark_seen" => out(self.mark_seen(&arg::<Id>(&args)?.id)?),
            "session_threads" => out(self.session_threads(&arg::<Id>(&args)?.id)?),
            "read_session" => out(self.read_session(&arg::<Id>(&args)?.id)?),
            "set_session_model" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    model: String,
                }
                let a: A = arg(&args)?;
                out(self.set_session_model(&a.id, &a.model)?)
            }
            "set_session_permission" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    mode: String,
                }
                let a: A = arg(&args)?;
                out(self.set_session_permission(&a.id, &a.mode)?)
            }
            "edit_session_message" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    message: usize,
                    text: String,
                    new_text: String,
                }
                let a: A = arg(&args)?;
                out(self.edit_session_message(&a.id, a.message, &a.text, &a.new_text)?)
            }
            "send_to_session" => {
                #[derive(Deserialize)]
                struct ToSession {
                    id: String,
                    text: String,
                    #[serde(default)]
                    spoken: bool,
                }
                let a: ToSession = arg(&args)?;
                out(self.send_to_session(&a.id, &a.text, a.spoken)?)
            }
            "waiting_on_you" => out(self.waiting_on_you()?),
            "notifications" => out(self.notifications()?),
            "notifications_take" => out(self.notifications_take()?),
            // Work between bots on different computers, which the app carries (see crate::bot_post).
            "bot_mail_take" => out(leeway_core::bot_mail::take()),
            "bot_mail_take_requests" => out(leeway_core::bot_mail::take_requests().map_err(err)?),
            "bot_mail_peek_reports" => out(leeway_core::bot_mail::peek_reports().map_err(err)?),
            "bot_mail_ack_report" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                }
                let a: A = arg(&args)?;
                leeway_core::bot_mail::ack_report(&a.id).map_err(err)?;
                out(true)
            }
            "bot_mail_deliver_report" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    session: String,
                    delivery: leeway_core::thread::Delivery,
                }
                let a: A = arg(&args)?;
                out(crate::bot_messages::deliver_report_with_id(&*self.thread_host(), &a.session, &a.delivery, &a.id)?)
            }

            "bot_mail_request" => {
                #[derive(Deserialize)]
                struct A {
                    request: leeway_core::bot_mail::Request,
                    route: leeway_core::bot_mail::Route,
                }
                let a: A = arg(&args)?;
                out(crate::bot_messages::take_request(&self.registry, &*self.thread_host(), &a.request, a.route)?)
            }
            "bot_mail_deliver" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    delivery: leeway_core::thread::Delivery,
                }
                let a: A = arg(&args)?;
                out(crate::bot_messages::deliver_report(&*self.thread_host(), &a.session, &a.delivery)?)
            }
            "notifications_read" => {
                #[derive(Deserialize)]
                struct Ids {
                    #[serde(default)]
                    ids: Vec<String>,
                }
                out(self.notifications_read(&arg::<Ids>(&args)?.ids)?)
            }
            "notifications_due" => {
                #[derive(Deserialize)]
                struct Looking {
                    looking: Option<String>,
                }
                out(self.notifications_due(arg::<Looking>(&args)?.looking.as_deref())?)
            }
            "stop_session" => out(self.stop_session(&arg::<Id>(&args)?.id)?),
            "list_projects" => out(self.list_projects()?),
            "list_spaces" => out(self.list_spaces()?),
            "create_project" => out(self.create_project(arg(&args)?)?),
            "space_primary" => out(self.space_primary(&arg::<Id>(&args)?.id)?),
            "open_space_primary" => out(self.open_space_primary(&arg::<Id>(&args)?.id)?),
            "space_creation_resources" => {
                #[derive(Deserialize)]
                struct A {
                    workdir: Folder,
                }
                self.space_creation_resources(arg::<A>(&args)?.workdir)
            }
            "create_space_with_resources" => {
                #[derive(Deserialize)]
                struct A {
                    draft: leeway_core::space::Draft,
                    #[serde(default)]
                    plugins: Vec<String>,
                    #[serde(default)]
                    skills: Vec<leeway_core::skills::SpaceSkillRef>,
                }
                let a: A = arg(&args)?;
                out(self.create_space_with_resources(a.draft, a.plugins, a.skills)?)
            }
            "space_resource_inventory" => self.space_resource_inventory(&arg::<Id>(&args)?.id),
            "update_space_resources" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    skills: Vec<leeway_core::skills::SpaceSkillRef>,
                    plugins: Vec<String>,
                }
                let a: A = arg(&args)?;
                out(self.update_space_resources(&a.id, a.skills, a.plugins)?)
            }
            "space_at" => {
                #[derive(Deserialize)]
                struct A { workdir: Folder }
                self.space_at(arg::<A>(&args)?.workdir)
            }
            "update_space" => {
                #[derive(Deserialize)]
                struct A { id: String, edit: leeway_core::space::Edit }
                let a: A = arg(&args)?;
                out(self.update_space(&a.id,a.edit)?)
            }
            "remove_space" => out(self.remove_space(&arg::<Id>(&args)?.id)?),
            "archive_space_chats" => out(self.archive_space_chats(&arg::<Id>(&args)?.id)?),
            "space_network" => out(self.space_network(&arg::<Id>(&args)?.id)?),
            "project_at" => {
                #[derive(Deserialize)]
                struct A {
                    workdir: Folder,
                }
                out(self.project_at(arg::<A>(&args)?.workdir)?)
            }
            "update_project" => {
                let a: ProjectEdit = arg(&args)?;
                out(self.update_project(&a.id, a.edit)?)
            }
            "remove_project" => out(self.remove_project(&arg::<Id>(&args)?.id)?),
            "list_bots" => out(self.list_bots()?),
            // The models a new project or bot can be set to start on, as the project page offers them.
            "configured_models" => out(self.configured_models(&leeway_host::home_dir())),
            "get_bot" => out(self.get_bot(&arg::<Id>(&args)?.id)?),
            "create_bot" => out(self.create_bot(arg(&args)?)?),
            "update_bot" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    #[serde(flatten)]
                    edit: bot::BotEdit,
                }
                let a: A = arg(&args)?;
                out(self.update_bot(&a.id, a.edit)?)
            }
            "remove_bot" => out(self.remove_bot(&arg::<Id>(&args)?.id)?),
            "bot_chat" => out(self.bot_chat(&arg::<Id>(&args)?.id)?),
            "add_task" => {
                let a: AddTask = arg(&args)?;
                out(self.add_task(&a.chat, &a.text)?)
            }
            "complete_task" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    complete: bool,
                    #[serde(default)]
                    attempt_id: Option<String>,
                }
                let a: A = arg(&args)?;
                out(self.complete_task(&a.id, a.complete, a.attempt_id.as_deref())?)
            }
            "chat_suggestions" => out(self.chat_suggestions(&arg::<Chat>(&args)?.chat)?),
            "bot_dismiss" => {
                let a: BotDismiss = arg(&args)?;
                out(self.dismiss_suggestion(&a.id, &a.key)?)
            }
            "project_network" => out(self.project_network(&arg::<Id>(&args)?.id)?),
            "browse_folder" => {
                let a: Browse = arg(&args)?;
                self.browse_folder(a)
            }
            "archive_project_chats" => out(self.archive_project_chats(&arg::<Id>(&args)?.id)?),
            "archive_sessions" => {
                let a: Ids = arg(&args)?;
                out(self.archive_sessions(&a.ids, a.archived)?)
            }
            "delete_sessions" => out(self.delete_sessions(&arg::<Ids>(&args)?.ids)?),
            "list_sections" => out(self.list_sections()?),
            "create_section" => out(self.create_section(&arg::<SectionName>(&args)?.name)?),
            "rename_section" => {
                let a: SectionName = arg(&args)?;
                out(self.rename_section(&a.id, &a.name)?)
            }
            "move_section" => {
                let a: SectionMove = arg(&args)?;
                out(self.move_section(&a.id, a.to)?)
            }
            "remove_section" => out(self.remove_section(&arg::<Id>(&args)?.id)?),
            "resume_session" => out(self.resume_session(&arg::<Id>(&args)?.id)?),
            "send_message" => {
                let spoken = args.get("spoken").and_then(Value::as_bool).unwrap_or(false);
                out(self.send_message(&arg::<Text>(&args)?.text, spoken)?)
            }
            "undo" => out(self.undo()?),
            "edit_message" => {
                let a: EditRef = arg(&args)?;
                out(self.edit_message(a.message, &a.text, &a.new_text)?)
            }
            "set_model" => out(self.set_model(&arg::<ModelArg>(&args)?.model)?),
            "session_model_choices" => self.session_model_choices(),
            "provider_models" => {
                let a: ProviderModels = arg(&args)?;
                self.provider_models(&a.provider, a.refresh)
            }
            "save_provider" => {
                let info = self.save_provider(arg(&args)?)?;
                self.push_settings_everywhere();
                out(info)
            }
            "remove_provider" => {
                let info = self.remove_provider(&arg::<ProviderModels>(&args)?.provider)?;
                self.push_settings_everywhere();
                out(info)
            }
            "test_provider" => self.test_provider(arg(&args)?),
            "check_model" => {
                let a: CheckModel = arg(&args)?;
                self.check_model(&a.provider, &a.model)
            }
            "list_skills" => self.list_skills(),
            "slash_commands" => self.slash_commands(),
            "set_permission" => out(self.set_permission(&arg::<Mode>(&args)?.mode)?),
            "session_activity" => out(self.session_activity()?),
            "session_spend" => out(self.session_spend()?),
            "memory_file" => {
                #[derive(Deserialize)]
                struct A {
                    path: String,
                }
                out(self.memory_file(&arg::<A>(&args)?.path)?)
            }
            "save_activity_file" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(default)]
                    memory: Option<String>,
                    #[serde(default)]
                    path: Option<String>,
                    text: String,
                }
                let a: A = arg(&args)?;
                out(self.save_activity_file(a.memory.as_deref(), a.path.as_deref(), &a.text)?)
            }
            "list_workbenches" => out(self.list_workbenches()),
            "install_workbench" => {
                let a: InstallWorkbench = arg(&args)?;
                out(self.install_workbench(a.name.as_deref(), a.path.as_deref(), a.replace)?)
            }
            "uninstall_workbench" => out(self.uninstall_workbench(&arg::<Name>(&args)?.name)?),
            "session_workbenches" => out(self.session_workbench_list()?),
            "workbench_settings" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.workbench_settings(&a.action, a.args)
            }
            "space_mcp" => {
                #[derive(Deserialize)]
                struct A { action: String, #[serde(default)] args: Value }
                let a: A = arg(&args)?;
                self.space_mcp(&a.action,a.args)
            }
            "project_mcp" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                let project = a.args.get("project").and_then(Value::as_str).map(str::to_string);
                let changes = matches!(a.action.as_str(), "add" | "remove");
                let v = self.project_mcp(&a.action, a.args)?;
                // A project on an SSH host keeps its MCP servers in step there.
                if changes {
                    self.sync_hosts_in_background(project);
                }
                Ok(v)
            }
            "plugin_market" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                let project = a.args.get("project").and_then(Value::as_str).map(str::to_string);
                let changes = match a.action.as_str() {
                    "install" | "remove_from_project" => project.is_some(),
                    "uninstall" => true,
                    _ => false,
                };
                let v = self.plugin_market(&a.action, a.args)?;
                // A project on an SSH host keeps its plugins in step there.
                if changes {
                    self.sync_hosts_in_background(if a.action == "uninstall" { None } else { project });
                }
                Ok(v)
            }
            "hosts" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.hosts(&a.action, a.args)
            }
            "schedules" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.schedules(&a.action, a.args)
            }
            "review" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.review(&a.action, a.args)
            }
            "files" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.files(&a.action, a.args)
            }
            "library" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.library(&a.action, a.args)
            }
            "experiments" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.experiments(&a.action, a.args)
            }
            "paper" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.paper(&a.action, a.args)
            }
            "studio" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.studio(&a.action, a.args)
            }
            "security" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.security(&a.action, a.args)
            }
            "artifacts" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.artifacts(&a.action, a.args)
            }
            "space_page" => {
                #[derive(Deserialize)]
                struct A { action: String, #[serde(default)] args: Value }
                let a: A = arg(&args)?;
                self.space_page(&a.action,a.args)
            }
            "project_page" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.project_page(&a.action, a.args)
            }
            "workbench_panel" => {
                let a: PanelArgs = arg(&args)?;
                out(self.workbench_panel(&a.workbench, &a.panel)?)
            }
            "compact" => out(self.compact()?),
            "interrupt" => out(self.interrupt()?),
            "answer_approval" => {
                let a: Answer = arg(&args)?;
                out(self.answer_approval_request(a.worker, a.allow, a.call_id.as_deref(), a.approval_id.as_deref())?)
            }
            "hook_stats" => {
                let a: ReplyRef = arg(&args)?;
                out(self.hook_stats(&a.session_id, &a.reply_key)?)
            }
            "fork_session" => {
                let a: ReplyRef = arg(&args)?;
                out(self.fork_session(&a.session_id, a.turn, &a.reply_key)?)
            }
            "fork_copy" => out(self.fork_copy(&arg::<SessionRef>(&args)?.session_id)?),
            "fork_before_message" => {
                let a: MessageRef = arg(&args)?;
                out(self.fork_before_message(&a.session_id, a.message, &a.text)?)
            }
            "list_bookmarks" => out(self.list_bookmarks()?),
            "add_bookmark" => {
                let a: NewBookmark = arg(&args)?;
                out(self.add_bookmark(&a.session_id, a.turn, &a.text, &a.message)?)
            }
            "remove_bookmark" => out(self.remove_bookmark(&arg::<Id>(&args)?.id)?),
            "review_threads" => {
                let a: ReviewQuery = arg(&args)?;
                out(self.review_threads(a.workdir.as_deref(), a.diff.as_ref(), a.include_resolved)?)
            }
            "review_add" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(default)]
                    workdir: Option<String>,
                    anchor: Anchor,
                    body: String,
                }
                let a: A = arg(&args)?;
                out(self.review_add(a.workdir.as_deref(), a.anchor, &a.body)?)
            }
            "review_reply" => {
                let a: ReviewComment = arg(&args)?;
                out(self.review_reply(a.workdir.as_deref(), &a.thread, &a.body)?)
            }
            "review_edit" => {
                let a: ReviewComment = arg(&args)?;
                out(self.review_edit(a.workdir.as_deref(), &a.thread, a.comment.as_deref().unwrap_or(""), &a.body)?)
            }
            "review_delete" => {
                let a: ReviewComment = arg(&args)?;
                out(self.review_delete(a.workdir.as_deref(), &a.thread, a.comment.as_deref().unwrap_or(""))?)
            }
            "review_resolve" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(default)]
                    workdir: Option<String>,
                    thread: String,
                    resolved: bool,
                }
                let a: A = arg(&args)?;
                out(self.review_resolve(a.workdir.as_deref(), &a.thread, a.resolved)?)
            }
            "review_send" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(default)]
                    workdir: Option<String>,
                    #[serde(default)]
                    threads: Option<Vec<String>>,
                    #[serde(default)]
                    diff: Option<DiffRef>,
                }
                let a: A = arg(&args)?;
                out(self.review_send(a.workdir.as_deref(), a.threads.as_deref(), a.diff.as_ref())?)
            }
            "chatgpt_login" => out(self.chatgpt_login()?),
            "chatgpt_logout" => out(self.chatgpt_logout()?),
            "mcp_login" => out(self.mcp_login(&arg::<Server>(&args)?.server)?),
            "mcp_logout" => out(self.mcp_logout(&arg::<Server>(&args)?.server)?),
            "mcp_retry" => out(self.mcp_retry(&arg::<Server>(&args)?.server)?),
            "terminal_open" => {
                let a: TermOpen = arg(&args)?;
                out(self.terminal_open_for(
                    a.project.as_deref(),
                    a.space.as_deref(),
                    a.folder.as_deref(),
                    a.cols,
                    a.rows,
                    a.scrollback,
                    a.charset.as_deref(),
                )?)
            }
            "terminal_write" => {
                let a: TermWrite = arg(&args)?;
                out(self.terminal_write(a.id, &a.data, a.charset.as_deref())?)
            }
            "terminal_resize" => {
                let a: TermSize = arg(&args)?;
                out(self.terminal_resize(a.id, a.cols, a.rows)?)
            }
            "terminal_close" => out(self.terminal_close(arg::<TermId>(&args)?.id)?),
            "terminal_list" => out(self.terminal_list()?),
            "terminal_buffer" => out(self.terminal_buffer(arg::<TermId>(&args)?.id)?),
            _ => Err(format!("unknown command {cmd:?}")),
        }
    }
}
