//! Running the project's processes: confirm the command, start, stop, restart, free a
//! busy port, record the history and follow each process until it ends.

use super::*;

impl LocalCodePilot {
    pub(super) fn record_process_history(&mut self, id: &str) {
        let Some(process) = self
            .managed
            .processes
            .iter()
            .find(|process| process.id == id)
            .cloned()
        else {
            return;
        };
        let running = self.managed.running.get(id);
        let logs = running
            .map(|running| {
                let skip = running.logs.len().saturating_sub(200);
                running.logs.iter().skip(skip).cloned().collect()
            })
            .unwrap_or_else(|| {
                self.workspace_state
                    .service(id)
                    .map(|service| service.logs.clone())
                    .unwrap_or_default()
            });
        let existing = self.workspace_state.service(id).cloned();
        let port = self
            .managed
            .assigned_ports
            .get(id)
            .copied()
            .map(Port::value)
            .or_else(|| existing.as_ref().and_then(|service| service.port))
            .or_else(|| process.expected_port.map(Port::value));
        let url = running
            .and_then(|running| {
                port.and_then(|port| {
                    running
                        .urls
                        .iter()
                        .rev()
                        .find(|url| url.port().value() == port)
                })
                .or_else(|| running.urls.last())
            })
            .map(|url| url.address().to_owned())
            .or_else(|| existing.and_then(|service| service.url));
        let command = process.command_line();
        let status = process_state_key(process.state).to_owned();
        let project_path = process.project_path.clone();
        self.workspace_state.record_service(
            &project_path,
            config::ServiceHistory {
                id: process.id,
                name: process.name,
                command,
                status,
                port,
                url,
                updated_at: unix_timestamp(),
                logs,
            },
        );
        self.workspace_dirty = true;
    }

    pub(super) fn find_available_port_after(&self, preferred: Port) -> Option<Port> {
        (1..=20).find_map(|offset| {
            let value = preferred.value().checked_add(offset)?;
            let candidate = Port::new(value)?;
            self.managed
                .port_is_available(candidate)
                .then_some(candidate)
        })
    }

    /// The project commands among `ids` not yet confirmed with their current identity.
    /// Commands the person wrote are theirs and never ask.
    pub(super) fn unconfirmed_commands(
        &self,
        ids: &[String],
    ) -> Vec<command_trust::PendingCommand> {
        ids.iter()
            .filter_map(|id| {
                self.managed
                    .processes
                    .iter()
                    .find(|process| process.id == *id)
            })
            .filter(|process| !custom_commands::is_custom(process))
            .map(command_trust::pending_command)
            .filter(|command| {
                !self
                    .workspace_state
                    .confirmed_commands
                    .contains(&command.identity)
            })
            .collect()
    }

    /// Opens the confirmation for `commands`; true when the start has to wait for it.
    pub(super) fn ask_before_running(
        &mut self,
        project_path: &Path,
        commands: Vec<command_trust::PendingCommand>,
        then: command_trust::AfterConfirm,
    ) -> bool {
        if commands.is_empty() {
            return false;
        }
        let project_name = self
            .projects
            .iter()
            .find(|project| project.path == project_path)
            .map_or_else(
                || display_path(project_path),
                |project| project.name.clone(),
            );
        let confirmation = command_trust::CommandConfirmation {
            project_name,
            project_path: project_path.to_path_buf(),
            git_remote: command_trust::git_remote(project_path),
            commands,
            then,
            details_open: false,
            focused: false,
            origin: self.repaint.memory(|memory| memory.focused()),
        };
        command_trust::ask(&mut self.command_confirmations, confirmation);
        true
    }

    pub(super) fn show_command_confirmation(&mut self, root_ui: &mut egui::Ui) {
        let Some(mut confirmation) = self.command_confirmations.pop_front() else {
            return;
        };
        match command_trust::show(root_ui, &mut confirmation) {
            None => self.command_confirmations.push_front(confirmation),
            // Nothing runs and nothing is recorded.
            Some(command_trust::Decision::Cancel) => {}
            Some(command_trust::Decision::Confirm) => {
                for command in &confirmation.commands {
                    if !self
                        .workspace_state
                        .confirmed_commands
                        .contains(&command.identity)
                    {
                        self.workspace_state
                            .confirmed_commands
                            .push(command.identity.clone());
                    }
                }
                self.workspace_dirty = true;
                match confirmation.then {
                    command_trust::AfterConfirm::StartProject(path) => self.start_project(&path),
                    command_trust::AfterConfirm::StartProcess(id) => self.start_process(&id),
                }
            }
        }
    }

    pub(super) fn start_process(&mut self, id: &str) {
        let Some(index) = self
            .managed
            .processes
            .iter()
            .position(|process| process.id == id)
        else {
            self.notify("O comando selecionado não está mais disponível");
            return;
        };
        if self.discovery.is_some() {
            self.notify("Aguarde a varredura terminar antes de iniciar um processo");
            return;
        }
        if self
            .managed
            .running
            .get(id)
            .is_some_and(|running| !running.finished)
        {
            self.notify(format!(
                "{} já está em execução",
                self.managed.processes[index].name
            ));
            return;
        }
        let project_path = self.managed.processes[index].project_path.clone();
        if self.blocked_by_cancelled_preparation(&project_path) {
            return;
        }
        let pending = self.unconfirmed_commands(&[id.to_owned()]);
        if self.ask_before_running(
            &project_path,
            pending,
            command_trust::AfterConfirm::StartProcess(id.to_owned()),
        ) {
            return;
        }
        let process = self.managed.processes[index].clone();
        if !process.working_directory.is_dir() {
            self.managed.processes[index].state = ProcessState::Failed;
            self.managed.processes[index].process_id = None;
            self.managed.processes[index].exit_code = None;
            self.managed.failures.insert(
                id.to_owned(),
                ProcessFailure::FolderMissing(process.working_directory.clone()),
            );
            self.notify(format!(
                "Não foi possível iniciar {}: a pasta '{}' não existe mais",
                process.name,
                display_path(&process.working_directory)
            ));
            return;
        }
        if !process.prepare.is_empty() && !self.managed.built.remove(id) {
            self.managed.build_logs.remove(id);
            let repaint = self.repaint.clone();
            self.start_build(index, &repaint);
            return;
        }
        if find_executable(&process.program, self.environment_path.as_deref()).is_none() {
            self.managed.processes[index].state = ProcessState::Failed;
            self.managed.processes[index].process_id = None;
            self.managed.processes[index].exit_code = None;
            self.managed.failures.insert(
                id.to_owned(),
                ProcessFailure::ProgramMissing(process.program.clone()),
            );
            self.notify(format!(
                "Não foi possível iniciar {}: o programa '{}' não foi encontrado no PATH",
                process.name, process.program
            ));
            return;
        }
        let mut assigned_port = None;
        let mut alternative_port = None;
        if let Some(port) = process.expected_port {
            if self.managed.port_is_available(port) {
                assigned_port = Some(port);
                self.managed.port_conflicts.remove(id);
            } else if process.port_override.is_some()
                && let Some(available_port) = self.find_available_port_after(port)
            {
                assigned_port = Some(available_port);
                alternative_port = Some(available_port);
                self.managed.port_conflicts.remove(id);
            } else {
                let owner = match inspect_tcp_port(port) {
                    PortAvailability::Occupied { owner } => owner,
                    PortAvailability::Available => None,
                };
                self.managed.failures.insert(
                    id.to_owned(),
                    ProcessFailure::PortTaken {
                        port,
                        owner: owner.clone(),
                    },
                );
                let conflict = PortConflict { port, owner };
                self.managed.processes[index].state = ProcessState::Failed;
                self.managed.processes[index].process_id = None;
                self.managed.processes[index].exit_code = None;
                let holder = self
                    .managed
                    .confirmed_port_holder(conflict.owner.as_ref(), &process.project_path)
                    .map(|holder| holder.project_name.clone());
                self.notify(port_conflict_message(
                    &process.name,
                    &conflict,
                    holder.as_deref(),
                ));
                self.managed.port_conflicts.insert(id.to_owned(), conflict);
                self.record_process_history(id);
                return;
            }
        }
        self.managed.processes[index].state = ProcessState::Starting;
        self.managed.processes[index].exit_code = None;
        self.managed.failures.remove(id);
        if let Some(port) = assigned_port {
            self.managed.assigned_ports.insert(id.to_owned(), port);
        }
        let mut command =
            process_command_on_port(&process, alternative_port, self.environment_path.as_deref());
        command
            .current_dir(plain_path(&process.working_directory))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        match command.spawn() {
            Ok(mut child) => {
                self.managed.port_conflicts.remove(id);
                let process_id = child.id();
                let (sender, output) = mpsc::channel();
                if let Some(stdout) = child.stdout.take() {
                    spawn_output_reader_waking(stdout, sender.clone(), self.repaint.clone());
                }
                if let Some(stderr) = child.stderr.take() {
                    spawn_output_reader_waking(stderr, sender, self.repaint.clone());
                }
                let mut logs = VecDeque::new();
                if let (Some(preferred), Some(selected)) = (process.expected_port, alternative_port)
                {
                    logs.push_back(format!(
                        "[LocalCodePilot] Porta {} ocupada. O serviço será iniciado na porta {}.",
                        preferred.value(),
                        selected.value()
                    ));
                }
                if let Some(problem) =
                    localcodepilot_platform::toolchains::setup_problem(&process.program)
                {
                    logs.push_back(format!("[LocalCodePilot] {problem}"));
                }
                let now = Instant::now();
                self.managed.running.insert(
                    id.to_owned(),
                    RunningProcess {
                        child,
                        output,
                        logs,
                        urls: Vec::new(),
                        finished: false,
                        started_at: now,
                        last_output_at: now,
                        compiles: compiles_before_running(&process.program, &process.args),
                        last_health_check: now,
                        port_unavailable_since: None,
                        verified_listener: None,
                        foreign_listener: None,
                        port_confirmed: false,
                        http_health: None,
                        http_health_receiver: None,
                        last_http_health_check: None,
                        listener_probe: None,
                        last_listener_probe: None,
                        port_check: None,
                    },
                );
                self.managed.processes[index].state = if assigned_port.is_some() {
                    ProcessState::Starting
                } else {
                    ProcessState::Running
                };
                self.managed.processes[index].process_id = Some(process_id);
                self.managed.processes[index].exit_code = None;
                if let (Some(preferred), Some(selected)) = (process.expected_port, alternative_port)
                {
                    self.notify(format!(
                        "{} iniciando na porta {} porque a porta {} está ocupada",
                        process.name,
                        selected.value(),
                        preferred.value()
                    ));
                } else if let Some(port) = assigned_port {
                    self.notify(format!(
                        "{} iniciando na porta {} (PID {process_id})",
                        process.name,
                        port.value()
                    ));
                } else {
                    self.notify(format!("{} iniciado (PID {process_id})", process.name));
                }
                self.record_process_history(id);
                self.record_usage(telemetry_ui::started(true));
            }
            Err(error) => {
                self.record_usage(telemetry_ui::started(false));
                self.managed.assigned_ports.remove(id);
                self.managed.processes[index].state = ProcessState::Failed;
                self.managed.processes[index].process_id = None;
                self.managed.processes[index].exit_code = None;
                let error = spawn_error(&error, &process.working_directory);
                self.managed
                    .failures
                    .insert(id.to_owned(), ProcessFailure::SpawnFailed(error.clone()));
                self.notify(format!(
                    "Não foi possível iniciar {}: {error}",
                    process.name
                ));
                self.record_process_history(id);
            }
        }
    }

    pub(super) fn stop_process(&mut self, id: &str) {
        if self.stop_build(id) {
            self.notify("Compilação interrompida");
            return;
        }
        let Some(running) = self.managed.running.get_mut(id) else {
            return;
        };
        if running.finished {
            return;
        }
        terminate_process(&mut running.child);
        running.finished = true;
        self.managed.assigned_ports.remove(id);
        self.managed.failures.remove(id);
        if let Some(process) = self
            .managed
            .processes
            .iter_mut()
            .find(|process| process.id == id)
        {
            process.state = ProcessState::Stopped;
            process.process_id = None;
            process.exit_code = None;
            let process_name = process.name.clone();
            self.notify(format!("{process_name} interrompido"));
        }
        self.record_process_history(id);
        self.record_usage(crate::telemetry::Event::ProjectStopped);
    }

    /// A cancelled preparation that left something of its own running: nothing of the project
    /// starts on top of it, neither the project nor one of its processes (T056, CA-6).
    fn blocked_by_cancelled_preparation(&mut self, project_path: &Path) -> bool {
        let Some(failure) = self
            .database
            .failures
            .get(project_path)
            .filter(|failure| failure.blocks_start)
        else {
            return false;
        };
        let reason = failure.reason.clone();
        self.notify(reason);
        true
    }

    /// "Iniciar" of one process (O que roda, Terminal). In a project that uses a database,
    /// the process goes through the same checks as the project's "Iniciar": the database
    /// accepts the login and pending migrations are confirmed before it starts (P-3). Only
    /// this process starts.
    pub(super) fn start_one_process(&mut self, id: &str) {
        let Some(project_path) = self
            .managed
            .processes
            .iter()
            .find(|process| process.id == id)
            .map(|process| process.project_path.clone())
        else {
            self.start_process(id);
            return;
        };
        if !one_process_needs_project_checks(&project_path) {
            self.start_process(id);
            return;
        }
        self.start_only.insert(project_path.clone(), id.to_owned());
        self.start_project(&project_path);
    }

    /// The processes a start of the project covers: all of them, or the one process of a
    /// pending "Iniciar" in O que roda.
    fn processes_to_start(&self, project_path: &Path) -> Vec<String> {
        processes_to_start(
            &self.managed.processes,
            project_path,
            self.start_only.get(project_path),
        )
    }

    pub(super) fn start_project(&mut self, project_path: &Path) {
        if self.blocked_by_cancelled_preparation(project_path) {
            self.start_only.remove(project_path);
            return;
        }
        self.database.cancelled.remove(project_path);
        if self.projects.iter().any(|project| {
            project.path == project_path
                && project.technologies.contains(&TechnologyKind::WordPress)
                && localcodepilot_runtime::containers::wordpress_uses_compose(
                    project_path,
                    project_path,
                )
        }) {
            self.show_project_page(project_path.to_path_buf());
            self.notify(
                "Este projeto usa o banco definido no Compose. Inicie os serviços em O que roda, na página do projeto.",
            );
            return;
        }
        let environment = self
            .project_environments
            .get(project_path)
            .cloned()
            .or_else(|| {
                self.projects
                    .iter()
                    .find(|project| project.path == project_path)
                    .map(|project| {
                        inspect_project_environment(
                            project,
                            &self.managed.processes,
                            self.environment_path.as_deref(),
                        )
                    })
            })
            .unwrap_or_default();
        // A fresh clone: "Iniciar" first shows the plan for the dependencies; the start goes on
        // after they install (T054, CA-2 and CA-3).
        if !environment.is_ready() && project_ui::starts_by_installing_dependencies(&environment) {
            self.request_environment_plan(project_path, self.repaint.clone());
            if self
                .environment_plan_request
                .as_ref()
                .is_some_and(|(path, _)| path == project_path)
            {
                self.start_after_preparation
                    .insert(project_path.to_path_buf());
            }
            return;
        }
        if !environment.is_ready() {
            self.notify(
                environment
                    .problem_details()
                    .unwrap_or_else(|| "Nenhum serviço executável foi detectado".into()),
            );
            return;
        }
        // Every new command of the project in one confirmation, before anything happens
        // (not even the SQLite file is created).
        let pending = self.unconfirmed_commands(&self.processes_to_start(project_path));
        if self.ask_before_running(
            project_path,
            pending,
            command_trust::AfterConfirm::StartProject(project_path.to_path_buf()),
        ) {
            return;
        }
        // A local database the project needs must accept the project's login before any of
        // its processes start (CA-5); on Windows the app prepares or starts its own server.
        if self.database.jobs.contains_key(project_path) {
            return;
        }
        match self.project_database_gate(project_path, &environment) {
            database_ui::DatabaseGate::Ready => {
                self.database.failures.remove(project_path);
                // A port change confirmed by the login: it stays, and Detalhes says so.
                if let Some(change) = self.database.port_changes.remove(project_path) {
                    self.database
                        .actions
                        .entry(project_path.to_path_buf())
                        .or_default()
                        .push(format!(
                            "porta alterada de {} para {} em {}; cópia em {}",
                            change.from,
                            change.to,
                            display_path(&change.env),
                            display_path(&change.backup)
                        ));
                }
            }
            database_ui::DatabaseGate::Waiting => return,
            database_ui::DatabaseGate::Blocked(failure) => {
                self.record_database_failure(project_path, failure);
                return;
            }
        }
        for database in detect_database_requirements(project_path) {
            if database.engine == DatabaseEngine::Sqlite {
                if let Err(error) = prepare_sqlite_database(&database, project_path) {
                    self.notify(format!("Não foi possível preparar SQLite: {error}"));
                    return;
                }
                if let Some(environment) = self.project_environments.get_mut(project_path) {
                    for existing in &mut environment.databases {
                        if existing.requirement.source == database.source {
                            existing.available = Some(true);
                        }
                    }
                }
            }
        }
        // Pending migrations of a Laravel project run, after a confirmation, before its
        // processes start (T027).
        if let migration_ui::MigrationGate::Waiting = self.migration_gate(project_path) {
            return;
        }
        let process_ids = self.processes_to_start(project_path);
        self.start_only.remove(project_path);
        let pending_processes: Vec<_> = process_ids
            .iter()
            .filter_map(|id| {
                self.managed
                    .processes
                    .iter()
                    .find(|process| process.id == *id)
            })
            .cloned()
            .collect();
        let mut first_conflict = None;
        for process in &pending_processes {
            let Some(port) = process.expected_port else {
                continue;
            };
            if !self.managed.port_is_available(port) && process.port_override.is_none() {
                let owner = match inspect_tcp_port(port) {
                    PortAvailability::Occupied { owner } => owner,
                    PortAvailability::Available => None,
                };
                self.managed.failures.insert(
                    process.id.clone(),
                    ProcessFailure::PortTaken {
                        port,
                        owner: owner.clone(),
                    },
                );
                let conflict = PortConflict { port, owner };
                if let Some(process) = self
                    .managed
                    .processes
                    .iter_mut()
                    .find(|candidate| candidate.id == process.id)
                {
                    process.state = ProcessState::Failed;
                    process.process_id = None;
                    process.exit_code = None;
                }
                self.managed
                    .port_conflicts
                    .insert(process.id.clone(), conflict.clone());
                first_conflict.get_or_insert_with(|| (process.name.clone(), conflict));
            } else {
                self.managed.port_conflicts.remove(&process.id);
            }
        }
        if let Some((process_name, conflict)) = first_conflict {
            self.show_project_page(project_path.to_path_buf());
            let holder = self
                .managed
                .confirmed_port_holder(conflict.owner.as_ref(), project_path)
                .map(|holder| holder.project_name.clone());
            self.notify(format!(
                "O ambiente não foi iniciado. {}",
                port_conflict_message(&process_name, &conflict, holder.as_deref())
            ));
            return;
        }

        self.focused_project = Some(project_path.to_path_buf());
        for process_id in process_ids {
            self.start_process(&process_id);
        }
    }

    pub(super) fn stop_project(&mut self, project_path: &Path) {
        let process_ids = project_process_ids(&self.managed.processes, project_path, true);
        for process_id in process_ids {
            self.stop_process(&process_id);
        }
    }

    /// The database may have stopped while the process ran: the start after the stop goes
    /// through the same checks as Iniciar (P-3).
    pub(super) fn restart_process(&mut self, id: &str) {
        self.stop_process(id);
        self.start_one_process(id);
    }

    pub(super) fn request_port_owner_termination(&mut self, id: &str) {
        let Some(conflict) = self.managed.port_conflicts.get(id).cloned() else {
            self.notify("A porta já está livre. Tente iniciar o serviço novamente.");
            return;
        };
        if conflict.owner.is_none() {
            self.notify(
                "A porta está ocupada, mas o Windows não informou qual processo a utiliza.",
            );
            return;
        }
        self.managed.port_termination = Some(PortTerminationRequest {
            process_id: id.to_owned(),
            conflict,
        });
    }

    pub(super) fn terminate_port_owner_and_retry(&mut self, request: &PortTerminationRequest) {
        let Some(owner) = &request.conflict.owner else {
            return;
        };
        match inspect_tcp_port(request.conflict.port) {
            PortAvailability::Available => {
                self.managed.port_conflicts.remove(&request.process_id);
                self.notify("A porta já foi liberada. Tentando iniciar o serviço...");
                self.start_process(&request.process_id);
            }
            PortAvailability::Occupied {
                owner: Some(current_owner),
            } if current_owner.process_id != owner.process_id => {
                self.managed.failures.insert(
                    request.process_id.clone(),
                    ProcessFailure::PortTaken {
                        port: request.conflict.port,
                        owner: Some(current_owner.clone()),
                    },
                );
                let conflict = PortConflict {
                    port: request.conflict.port,
                    owner: Some(current_owner),
                };
                self.managed
                    .port_conflicts
                    .insert(request.process_id.clone(), conflict.clone());
                self.notify(port_conflict_message("O serviço", &conflict, None));
            }
            PortAvailability::Occupied { .. } => match terminate_process_tree(owner.process_id) {
                Ok(()) => {
                    self.managed.port_conflicts.remove(&request.process_id);
                    self.notify(format!(
                        "PID {} encerrado. Tentando iniciar o serviço...",
                        owner.process_id
                    ));
                    self.start_process(&request.process_id);
                }
                Err(error) => self.notify(error),
            },
        }
    }

    pub(super) fn poll_processes(&mut self, ctx: &egui::Context) {
        self.managed.confirm_port_holders();
        let process_states: HashMap<_, _> = self
            .managed
            .processes
            .iter()
            .map(|process| (process.id.clone(), process.state))
            .collect();
        let http_process_ids: HashSet<_> = self
            .managed
            .processes
            .iter()
            // Only a running process is checked; looking up every process's project in every
            // frame was slow with thousands of projects (T066).
            .filter(|process| self.managed.running.contains_key(&process.id))
            .filter(|process| {
                self.projects
                    .iter()
                    .find(|project| project.path == process.project_path)
                    .is_some_and(|project| process_exposes_application_url(project, process))
            })
            .map(|process| process.id.clone())
            .collect();
        let assigned_ports = self.managed.assigned_ports.clone();
        let mut state_updates = Vec::new();
        let mut ready_updates = Vec::new();
        let mut history_updates = Vec::new();
        let mut discovered_ports = Vec::new();
        let mut has_running_process = false;
        let now = Instant::now();
        for (id, running) in &mut self.managed.running {
            if let Some(receiver) = &running.http_health_receiver {
                match receiver.try_recv() {
                    Ok(result) => {
                        running.http_health = Some(result);
                        running.http_health_receiver = None;
                    }
                    Err(TryRecvError::Disconnected) => {
                        running.http_health_receiver = None;
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }
            while let Ok(line) = running.output.try_recv() {
                running.last_output_at = Instant::now();
                if !history_updates.contains(id) {
                    history_updates.push(id.clone());
                }
                // DevTools (Flutter, Dart, Node inspectors) is a debugger, never the site.
                for url in extract_local_urls(&line)
                    .into_iter()
                    .filter(|url| !url.address().contains("/devtools"))
                {
                    if !running.urls.contains(&url) {
                        running.urls.push(url);
                    }
                }
                running.logs.push_back(line);
                if running.logs.len() > 500 {
                    running.logs.pop_front();
                }
            }
            if running.finished {
                continue;
            }
            let state = process_states
                .get(id)
                .copied()
                .unwrap_or(ProcessState::Stopped);
            match running.child.try_wait() {
                Ok(Some(status)) => {
                    running.finished = true;
                    let exit_state =
                        ProcessState::after_exit(status.code(), assigned_ports.contains_key(id));
                    if exit_state == ProcessState::Completed {
                        running.logs.push_back(
                            "[LocalCodePilot] Aplicação concluída com sucesso (código 0).".into(),
                        );
                        state_updates.push((id.clone(), exit_state, status.code(), None));
                        continue;
                    }
                    // A server that closed because its port was taken says so, with the
                    // program holding the port, instead of "closed unexpectedly".
                    let recent = running
                        .logs
                        .iter()
                        .rev()
                        .take(40)
                        .map(String::as_str)
                        .collect::<Vec<_>>();
                    let taken = port_in_use(&recent).and_then(|named| {
                        named
                            .and_then(Port::new)
                            .or_else(|| assigned_ports.get(id).copied())
                    });
                    if let Some(port) = taken {
                        let owner = match inspect_tcp_port(port) {
                            PortAvailability::Occupied { owner } => owner,
                            PortAvailability::Available => None,
                        };
                        if let Some(owner) = &owner {
                            running.logs.push_back(format!(
                                "[LocalCodePilot] {}",
                                port_owner_detail(port, owner)
                            ));
                        }
                        running.logs.push_back(format!(
                            "[LocalCodePilot] Falha: outro programa está usando a porta {}.",
                            port.value()
                        ));
                        state_updates.push((
                            id.clone(),
                            ProcessState::Failed,
                            status.code(),
                            Some(ProcessFailure::PortTaken { port, owner }),
                        ));
                        continue;
                    }
                    let stopped_during_startup = state == ProcessState::Starting;
                    let failure = if stopped_during_startup {
                        ProcessFailure::ClosedBeforeReady
                    } else {
                        ProcessFailure::Exited
                    };
                    let reason = if stopped_during_startup {
                        "o processo encerrou antes de disponibilizar o serviço".to_owned()
                    } else if let Some(code) = status.code() {
                        format!("o processo encerrou inesperadamente com código {code}")
                    } else {
                        "o processo encerrou inesperadamente".to_owned()
                    };
                    running
                        .logs
                        .push_back(format!("[LocalCodePilot] Falha: {reason}."));
                    state_updates.push((
                        id.clone(),
                        ProcessState::Failed,
                        status.code(),
                        Some(failure),
                    ));
                    continue;
                }
                Ok(None) => has_running_process = true,
                Err(error) => {
                    running.finished = true;
                    state_updates.push((
                        id.clone(),
                        ProcessState::Failed,
                        None,
                        Some(ProcessFailure::WaitFailed(error.to_string())),
                    ));
                    continue;
                }
            }

            let Some(port) = assigned_ports.get(id).copied() else {
                // No known port: once the server listens, its port becomes the one the app
                // checks, opens and watches, as if it had been declared.
                if state == ProcessState::Running
                    && http_process_ids.contains(id)
                    && let Some(port) = probe_listening_port(running, now, ctx)
                {
                    discovered_ports.push((id.clone(), port));
                }
                continue;
            };
            // The system is read on a background thread (T047): the interface only applies the
            // answer, here, with the same rules as before.
            let answer = match &running.port_check {
                Some(receiver) => match receiver.try_recv() {
                    Ok(check) => {
                        running.port_check = None;
                        Some(check)
                    }
                    Err(TryRecvError::Empty) => continue,
                    Err(TryRecvError::Disconnected) => {
                        running.port_check = None;
                        None
                    }
                },
                None => None,
            };
            // An answer about another port (the reserved one changed meanwhile) is not used.
            let Some(check) = answer.filter(|check| check.port == port) else {
                if port_check_due(
                    running.port_check.is_some(),
                    state == ProcessState::Starting,
                    now.duration_since(running.last_health_check),
                ) {
                    schedule_port_check(running, port, now, state == ProcessState::Starting, ctx);
                }
                continue;
            };
            let shared_port = check.shared && matches!(check.listener, PortListener::Foreign(_));
            let port_is_listening = match check.listener {
                PortListener::Project(_) => {
                    running.verified_listener = check.verified;
                    running.foreign_listener = None;
                    running.port_confirmed = true;
                    true
                }
                PortListener::Foreign(owner) => {
                    running.foreign_listener = Some(owner);
                    running.port_confirmed = false;
                    false
                }
                PortListener::None => {
                    running.port_confirmed = false;
                    false
                }
            };
            if state == ProcessState::Starting {
                if port_is_listening {
                    running.port_unavailable_since = None;
                    running.logs.push_back(format!(
                        "[LocalCodePilot] Serviço disponível na porta {}.",
                        port.value()
                    ));
                    ready_updates.push((id.clone(), port));
                } else if start_wait_is_over(
                    now.duration_since(running.started_at),
                    now.duration_since(running.last_output_at),
                    running.compiles,
                    running.foreign_listener.is_some(),
                    shared_port,
                ) {
                    let failure = match &running.foreign_listener {
                        Some(owner) => ProcessFailure::PortTaken {
                            port,
                            owner: Some(owner.clone()),
                        },
                        None => ProcessFailure::NoResponse {
                            port,
                            waited: now.duration_since(running.started_at),
                        },
                    };
                    let reason = match &running.foreign_listener {
                        Some(owner) => {
                            // Technical details go to the log; the reason stays plain.
                            running.logs.push_back(format!(
                                "[LocalCodePilot] {}",
                                port_owner_detail(port, owner)
                            ));
                            format!(
                                "outro programa está usando a porta {}; este projeto não iniciou nessa porta",
                                port.value()
                            )
                        }
                        None => format!(
                            "a porta {} não respondeu dentro do tempo esperado",
                            port.value()
                        ),
                    };
                    running
                        .logs
                        .push_back(format!("[LocalCodePilot] Falha: {reason}."));
                    terminate_process(&mut running.child);
                    running.finished = true;
                    state_updates.push((id.clone(), ProcessState::Failed, None, Some(failure)));
                }
                continue;
            }

            if state == ProcessState::Running {
                if port_is_listening {
                    running.port_unavailable_since = None;
                    if http_process_ids.contains(id) {
                        let target = running
                            .urls
                            .iter()
                            .rev()
                            .find(|url| url.port() == port)
                            .or_else(|| running.urls.last())
                            .map(|url| url.address().to_owned())
                            .unwrap_or_else(|| format!("http://localhost:{}", port.value()));
                        schedule_http_health_check(running, target, now, ctx);
                    }
                } else {
                    let unavailable_since = running.port_unavailable_since.get_or_insert(now);
                    // Shared with another program: the browser reaches that program now, so no
                    // grace (the project's port was found in its log, after it started).
                    if shared_port
                        || now.duration_since(*unavailable_since) >= PROCESS_PORT_LOSS_GRACE
                    {
                        // Another program holding the port is a different problem from a server
                        // that stopped answering, and the card says which one it was.
                        let failure = match &running.foreign_listener {
                            Some(owner) => {
                                running.logs.push_back(format!(
                                    "[LocalCodePilot] {}",
                                    port_owner_detail(port, owner)
                                ));
                                ProcessFailure::PortTaken {
                                    port,
                                    owner: Some(owner.clone()),
                                }
                            }
                            None => {
                                running.logs.push_back(format!(
                                    "[LocalCodePilot] Falha: a porta {} deixou de responder por {} segundos.",
                                    port.value(),
                                    PROCESS_PORT_LOSS_GRACE.as_secs()
                                ));
                                ProcessFailure::PortLost(port)
                            }
                        };
                        terminate_process(&mut running.child);
                        running.finished = true;
                        state_updates.push((id.clone(), ProcessState::Failed, None, Some(failure)));
                    }
                }
            }
        }
        for (id, port) in discovered_ports {
            if let Some(running) = self.managed.running.get_mut(&id) {
                running.logs.push_back(format!(
                    "[LocalCodePilot] O processo está ouvindo na porta {}.",
                    port.value()
                ));
                if !running.urls.iter().any(|url| url.port() == port) {
                    running.urls.extend(extract_local_urls(&format!(
                        "http://localhost:{}",
                        port.value()
                    )));
                }
            }
            self.managed.assigned_ports.insert(id.clone(), port);
            history_updates.push(id);
        }
        for (id, port) in ready_updates {
            let notification = self
                .managed
                .processes
                .iter_mut()
                .find(|process| process.id == id)
                .filter(|process| process.state == ProcessState::Starting)
                .map(|process| {
                    process.state = ProcessState::Running;
                    format!("{} disponível na porta {}", process.name, port.value())
                });
            if let Some(message) = notification {
                self.notify(message);
            }
            self.record_process_history(&id);
        }
        for (id, state, exit_code, failure) in state_updates {
            self.managed.assigned_ports.remove(&id);
            match &failure {
                Some(failure) => {
                    self.managed.failures.insert(id.clone(), failure.clone());
                }
                None => {
                    self.managed.failures.remove(&id);
                }
            }
            if let Some(process) = self
                .managed
                .processes
                .iter_mut()
                .find(|process| process.id == id)
            {
                process.state = state;
                process.process_id = None;
                process.exit_code = exit_code;
                let message = match (failure, exit_code) {
                    (Some(failure), _) => {
                        format!("{}: {}", process.project_name, failure.sentence())
                    }
                    (None, Some(code)) => {
                        format!("{} finalizado com código {code}", process.name)
                    }
                    (None, None) => format!("{} foi finalizado", process.name),
                };
                self.notify(message);
            }
            self.record_process_history(&id);
        }
        for id in history_updates {
            self.record_process_history(&id);
        }
        if has_running_process {
            ctx.request_repaint_after(self.process_poll_delay());
        }
    }

    /// When the running processes need the next look. Output, exits and the answers of
    /// background checks wake the interface by themselves; this covers the scheduled checks.
    fn process_poll_delay(&self) -> Duration {
        let starting = self.managed.processes.iter().any(|process| {
            process.state == ProcessState::Starting
                && self
                    .managed
                    .running
                    .get(&process.id)
                    .is_some_and(|running| !running.finished)
        });
        process_poll_delay(starting)
    }
}

/// A process started alone goes through the project's checks when the project uses a
/// database (its login and, in Laravel, the migrations): without them, a worker or server
/// would reach Rodando with the database stopped (P-3).
pub(super) fn one_process_needs_project_checks(project_path: &Path) -> bool {
    !detect_database_requirements(project_path).is_empty()
}

/// The processes a start of the project covers: the one process of a pending "Iniciar" in
/// O que roda, or all of them.
pub(super) fn processes_to_start(
    processes: &[ProjectProcess],
    project_path: &Path,
    only: Option<&String>,
) -> Vec<String> {
    match only {
        Some(id) => vec![id.clone()],
        None => project_process_ids(processes, project_path, false),
    }
}
