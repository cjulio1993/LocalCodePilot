//! "O que roda": the processes of the open project, their terminal and the confirmations
//! of its actions (free the port, clear the history), plus the dependency terminal.

use super::*;

impl LocalCodePilot {
    pub(super) fn show_port_termination_confirmation(&mut self, root_ui: &mut egui::Ui) {
        let Some(request) = self.managed.port_termination.clone() else {
            return;
        };
        let Some(owner) = request.conflict.owner.as_ref() else {
            self.managed.port_termination = None;
            return;
        };
        let process_name = owner
            .process_name
            .as_deref()
            .unwrap_or("processo desconhecido");
        let mut open = true;
        let mut cancel = false;
        let mut confirm = false;

        components::centered_dialog(egui::Window::new("Liberar porta ocupada"))
            .id(egui::Id::unique("port-termination-confirmation"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .show(root_ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "A porta {} está sendo usada por {process_name} (PID {}).",
                        request.conflict.port.value(),
                        owner.process_id
                    ))
                    .strong(),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Encerrar esse processo pode interromper outro projeto ou aplicativo. Depois disso, o LocalCodePilot tentará iniciar o serviço novamente.",
                    )
                    .color(theme::MUTED),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancelar").clicked() {
                        cancel = true;
                    }
                    let can_terminate = owner.process_id > 4
                        && owner.process_id != std::process::id();
                    if ui
                        .add_enabled(
                            can_terminate,
                            egui::Button::new("Encerrar e tentar novamente")
                                .fill(Color32::from_rgb(235, 87, 87).gamma_multiply(0.22)),
                        )
                        .clicked()
                    {
                        confirm = true;
                    }
                });
            });

        if confirm {
            self.managed.port_termination = None;
            self.terminate_port_owner_and_retry(&request);
        } else if cancel || !open {
            self.managed.port_termination = None;
        }
    }

    pub(super) fn show_clear_history_confirmation(&mut self, root_ui: &mut egui::Ui) {
        if !self.confirm_clear_history {
            return;
        }
        let choice = components::Confirmation {
            id: "clear-history",
            title: "Limpar histórico de logs?",
            consequence: "Os logs salvos de serviços e de preparação serão removidos deste computador. Esta ação não pode ser desfeita.",
            confirm: "Limpar histórico",
            destructive: true,
        }
        .show(root_ui.ctx(), |_| {});
        match choice {
            Some(components::Choice::Confirm) => {
                self.confirm_clear_history = false;
                self.workspace_state.clear_saved_logs();
                self.workspace_dirty = true;
                self.persist_workspace_state(true);
                self.notify("Histórico de logs removido.");
            }
            Some(components::Choice::Cancel) => self.confirm_clear_history = false,
            None => {}
        }
    }

    pub(super) fn clear_process_logs(&mut self, id: &str) {
        if let Some(running) = self.managed.running.get_mut(id) {
            running.logs.clear();
            self.record_process_history(id);
            self.notify("Saída do processo limpa");
        } else if let Some(history) = self.workspace_state.service_mut(id) {
            history.logs.clear();
            self.workspace_dirty = true;
            self.notify("Histórico de logs removido");
        } else {
            self.notify("Esse processo ainda não possui saída para limpar");
        }
    }

    pub(super) fn show_terminal(&mut self, root_ui: &mut egui::Ui) {
        let Some(process_id) = self.managed.terminal.clone() else {
            return;
        };
        let Some(process) = self
            .managed
            .processes
            .iter()
            .find(|process| process.id == process_id)
            .cloned()
        else {
            self.managed.terminal = None;
            return;
        };
        let process_history = self.workspace_state.service(&process_id).cloned();
        let (logs, finished) = self
            .managed
            .running
            .get(&process_id)
            .map(|running| {
                (
                    running.logs.iter().cloned().collect::<Vec<_>>(),
                    running.finished,
                )
            })
            .or_else(|| {
                process_history
                    .as_ref()
                    .map(|history| (history.logs.clone(), true))
            })
            .unwrap_or_default();
        let assigned_port = self
            .managed
            .assigned_ports
            .get(&process_id)
            .copied()
            .or_else(|| {
                process_history
                    .as_ref()
                    .and_then(|history| history.port)
                    .and_then(Port::new)
            });
        let failure_suggestion = (process.state == ProcessState::Failed
            || process_history
                .as_ref()
                .is_some_and(|history| history.status == "failed"))
        .then(|| process_error_suggestion(&logs, process.port_override.is_some()))
        .flatten();
        let mut open = true;
        let mut clear_logs = false;
        let mut stop_process = false;
        let mut restart_process = false;

        let window = egui::Window::new(format!("{TERMINAL}  Terminal · {}", process.name));
        components::opens_centered(window, root_ui.ctx(), egui::vec2(820.0, 520.0))
            .id(egui::Id::unique("process-terminal"))
            .open(&mut open)
            .min_size([480.0, 300.0])
            .resizable(true)
            .collapsible(false)
            .show(root_ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let (status, color) = process_state_display(process.state);
                    runtime_badge(ui, status, color);
                    if process.state == ProcessState::Stopped
                        && let Some(history) = &process_history
                    {
                        ui.label(
                            RichText::new(format!(
                                "Última execução: {} · {}",
                                relative_time(history.updated_at),
                                service_history_status(&history.status)
                            ))
                            .color(theme::MUTED),
                        );
                    }
                    if let Some(pid) = process.process_id {
                        ui.label(RichText::new(format!("PID {pid}")).color(theme::MUTED));
                    }
                    if let Some(port) = assigned_port.or(process.expected_port) {
                        let adjusted = process
                            .expected_port
                            .is_some_and(|expected| expected != port);
                        ui.label(
                            RichText::new(if adjusted {
                                format!("Porta {} · ajustada automaticamente", port.value())
                            } else {
                                format!("Porta {}", port.value())
                            })
                            .color(if adjusted {
                                theme::SUCCESS
                            } else {
                                theme::MUTED
                            }),
                        );
                    }
                    ui.label(
                        RichText::new(process.command_line())
                            .color(theme::MUTED)
                            .monospace(),
                    );
                });
                ui.label(
                    RichText::new(display_path(&process.working_directory))
                        .color(Color32::from_rgb(112, 124, 145))
                        .monospace()
                        .size(10.0),
                );
                if let Some(suggestion) = &failure_suggestion {
                    ui.add_space(8.0);
                    Frame::new()
                        .fill(Color32::from_rgb(255, 205, 75).gamma_multiply(0.08))
                        .stroke(Stroke::new(
                            1.0,
                            Color32::from_rgb(255, 205, 75).gamma_multiply(0.35),
                        ))
                        .corner_radius(6)
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("Sugestão de correção: {suggestion}"))
                                    .color(Color32::from_rgb(255, 215, 112)),
                            );
                        });
                }
                ui.add_space(8.0);
                // The log leaves room for the buttons below it, even in a small window (#234).
                let log_height = (ui.available_height() - 72.0).max(120.0);
                Frame::new()
                    .fill(Color32::from_rgb(7, 10, 15))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(39, 48, 64)))
                    .corner_radius(6)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_min_height(log_height.min(350.0));
                        egui::ScrollArea::both()
                            .auto_shrink([false, false])
                            .max_height(log_height)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                if logs.is_empty() {
                                    ui.label(
                                        RichText::new(if finished {
                                            "O processo terminou sem gerar saída."
                                        } else {
                                            "Aguardando saída do processo..."
                                        })
                                        .color(Color32::from_rgb(126, 138, 157))
                                        .monospace(),
                                    );
                                } else {
                                    for line in &logs {
                                        ui.label(
                                            RichText::new(line)
                                                .color(Color32::from_rgb(205, 214, 226))
                                                .monospace()
                                                .size(11.0),
                                        );
                                    }
                                }
                            });
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Limpar").clicked() {
                        clear_logs = true;
                    }
                    if process.state == ProcessState::Running {
                        if ui.button("Reiniciar").clicked() {
                            restart_process = true;
                        }
                        if ui
                            .add(
                                egui::Button::new("Parar")
                                    .fill(Color32::from_rgb(235, 87, 87).gamma_multiply(0.18)),
                            )
                            .clicked()
                        {
                            stop_process = true;
                        }
                    }
                });
            });

        if clear_logs {
            self.clear_process_logs(&process_id);
        }
        if restart_process {
            self.restart_process(&process_id);
        } else if stop_process {
            self.stop_process(&process_id);
        }
        if !open {
            self.managed.terminal = None;
        }
    }

    pub(super) fn show_dependency_terminal(&mut self, root_ui: &mut egui::Ui) {
        let Some(project_path) = self.dependency_terminal.clone() else {
            return;
        };
        let Some(session) = self.dependency_installs.get(&project_path) else {
            self.dependency_terminal = None;
            return;
        };
        let project_name = self
            .projects
            .iter()
            .find(|project| project.path == project_path)
            .map(|project| project.name.clone())
            .unwrap_or_else(|| "Projeto".into());
        let logs = session.logs.iter().cloned().collect::<Vec<_>>();
        let status = session.status.clone();
        let retry_plan = session.plan.clone();
        let verb = PlanVerb::of(&session.plan);
        let offers_laravel_migration = matches!(&status, DependencyInstallStatus::Failed { .. })
            && composer_security_advisory(&logs.join("\n"))
            && project_path.join("composer.json").is_file();
        let mut open = true;
        let mut clear_logs = false;
        let mut retry = false;
        let mut cancel_installation = false;
        let mut prepare_migration = false;

        let window = egui::Window::new(format!("{TERMINAL}  {} · {project_name}", verb.action()));
        components::opens_centered(window, root_ui.ctx(), egui::vec2(860.0, 560.0))
            .id(egui::Id::unique(("dependency-terminal", &project_path)))
            .open(&mut open)
            .min_size([500.0, 340.0])
            .resizable(true)
            .collapsible(false)
            .show(root_ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let (label, color) = match &status {
                        DependencyInstallStatus::Running => ("Instalando", theme::PRIMARY),
                        DependencyInstallStatus::Cancelling => {
                            ("Cancelando", Color32::from_rgb(255, 205, 75))
                        }
                        DependencyInstallStatus::Succeeded => ("Concluído", theme::SUCCESS),
                        // Cancelled by the person: not a failure to solve (T054, CA-5).
                        DependencyInstallStatus::Failed { error, .. }
                            if error == super::preparation_support::PLAN_CANCELLED =>
                        {
                            ("Cancelada", theme::MUTED)
                        }
                        DependencyInstallStatus::Failed { .. } => {
                            ("Falhou", Color32::from_rgb(235, 87, 87))
                        }
                    };
                    runtime_badge(ui, label, color);
                    if matches!(
                        &status,
                        DependencyInstallStatus::Running | DependencyInstallStatus::Cancelling
                    ) {
                        ui.spinner();
                    }
                });
                ui.label(
                    RichText::new(display_path(&project_path))
                        .color(Color32::from_rgb(112, 124, 145))
                        .monospace()
                        .size(10.0),
                );
                ui.add_space(8.0);
                // The log leaves room for the suggestions and the buttons below it, so a
                // failure never pushes them out of the window (#234).
                let below = if matches!(&status, DependencyInstallStatus::Failed { .. }) {
                    190.0
                } else {
                    72.0
                };
                let log_height = (ui.available_height() - below).max(160.0);
                Frame::new()
                    .fill(Color32::from_rgb(7, 10, 15))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(39, 48, 64)))
                    .corner_radius(6)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_min_height(log_height.min(330.0));
                        egui::ScrollArea::both()
                            .auto_shrink([false, false])
                            .max_height(log_height)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                if logs.is_empty() {
                                    ui.label(
                                        RichText::new("Preparando a instalação...")
                                            .color(Color32::from_rgb(126, 138, 157))
                                            .monospace(),
                                    );
                                } else {
                                    for line in &logs {
                                        ui.label(
                                            RichText::new(line)
                                                .color(Color32::from_rgb(205, 214, 226))
                                                .monospace()
                                                .size(11.0),
                                        );
                                    }
                                }
                            });
                    });

                if let DependencyInstallStatus::Failed { error, suggestion } = &status
                    && error != super::preparation_support::PLAN_CANCELLED
                {
                    ui.add_space(10.0);
                    Frame::new()
                        .fill(Color32::from_rgb(255, 205, 75).gamma_multiply(0.08))
                        .stroke(Stroke::new(
                            1.0,
                            Color32::from_rgb(255, 205, 75).gamma_multiply(0.55),
                        ))
                        .corner_radius(7)
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("Possíveis soluções")
                                    .strong()
                                    .color(Color32::from_rgb(255, 205, 75)),
                            );
                            ui.label(suggestion);
                            ui.label(
                                RichText::new(error)
                                    .color(theme::MUTED)
                                    .monospace()
                                    .size(9.0),
                            );
                        });
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Limpar logs").clicked() {
                        clear_logs = true;
                    }
                    if matches!(&status, DependencyInstallStatus::Running)
                        && ui.button(verb.cancel_button()).clicked()
                    {
                        cancel_installation = true;
                    }
                    if matches!(&status, DependencyInstallStatus::Failed { .. })
                        && ui
                            .add(egui::Button::new("Tentar de novo").fill(theme::PRIMARY_FILL))
                            .clicked()
                    {
                        retry = true;
                    }
                    if offers_laravel_migration
                        && ui
                            .add(
                                egui::Button::new("Preparar migração segura")
                                    .fill(Color32::from_rgb(255, 205, 75).gamma_multiply(0.22)),
                            )
                            .clicked()
                    {
                        prepare_migration = true;
                    }
                });
            });

        if clear_logs && let Some(session) = self.dependency_installs.get_mut(&project_path) {
            session.logs.clear();
        }
        if cancel_installation
            && let Some(session) = self.dependency_installs.get_mut(&project_path)
        {
            session.cancel.store(true, Ordering::Relaxed);
            session.status = DependencyInstallStatus::Cancelling;
        }
        if retry {
            self.start_environment_plan(retry_plan, root_ui.ctx().clone());
        }
        if prepare_migration {
            self.prepare_laravel_migration(&project_path);
        }
        if !open {
            self.dependency_terminal = None;
        }
    }

    /// The processes of the project whose page is open (T038.01, T038.04): one row per
    /// service with its state, port and actions. The page shows the project's header.
    pub(super) fn processes_page(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        let query = String::new();
        if !self.managed.processes.iter().any(|process| {
            self.focused_project
                .as_ref()
                .is_some_and(|path| process.project_path == *path)
        }) {
            return;
        }

        let mut projects = self.projects.clone();
        projects.sort_by_key(|project| {
            if self.focused_project.as_ref() == Some(&project.path) {
                0
            } else if !project_process_ids(&self.managed.processes, &project.path, true).is_empty()
            {
                1
            } else {
                2
            }
        });

        for project in &projects {
            if self
                .focused_project
                .as_ref()
                .is_some_and(|path| project.path != *path)
            {
                continue;
            }
            let project_matches = project.name.to_lowercase().contains(&query)
                || project
                    .path
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
                || project.display_stack().to_lowercase().contains(&query);
            let mut commands: Vec<_> = self
                .managed
                .processes
                .iter()
                .filter(|process| process.project_path == project.path)
                .filter(|process| {
                    project_matches || process_matches_search(process, Some(project), &query)
                })
                .cloned()
                .collect();
            commands.sort_by_key(|command| {
                if matches!(
                    command.state,
                    ProcessState::Running | ProcessState::Starting
                ) {
                    0
                } else {
                    1
                }
            });
            if commands.is_empty() {
                continue;
            }
            let environment = self
                .project_environments
                .get(&project.path)
                .cloned()
                .unwrap_or_default();
            let (fill, stroke, margin) = (Color32::TRANSPARENT, Stroke::NONE, 0);
            Frame::new()
                .fill(fill)
                .stroke(stroke)
                .corner_radius(12)
                .inner_margin(Margin::same(margin))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for command in commands {
                        let port_conflict = self.managed.port_conflicts.get(&command.id).cloned();
                        let assigned_port = self.managed.assigned_ports.get(&command.id).copied();
                        let process_history = self.workspace_state.service(&command.id).cloned();
                        let failure_suggestion = (command.state == ProcessState::Failed
                            && port_conflict.is_none())
                        .then(|| {
                            self.managed.running
                                .get(&command.id)
                                .map(|running| running.logs.iter().cloned().collect::<Vec<_>>())
                                .or_else(|| {
                                    process_history
                                        .as_ref()
                                        .map(|history| history.logs.clone())
                                })
                                .and_then(|logs| {
                                    process_error_suggestion(&logs, command.port_override.is_some())
                                })
                        })
                        .flatten();
                        // The project the app started that holds the port, as on the card (T092).
                        let port_holder = self
                            .managed
                            .port_holder(&command.id)
                            .map(|holder| holder.project_name.clone());
                        let failure_suggestion = match (&port_holder, failure_suggestion) {
                            (Some(holder), Some(_)) if command.port_override.is_none() => {
                                Some(port_held_suggestion(holder))
                            }
                            (_, suggestion) => suggestion,
                        };
                        // Only once the port is confirmed as the project's (see the card).
                        let port_confirmed = self
                            .managed
                            .running
                            .get(&command.id)
                            .is_some_and(|running| running.port_confirmed);
                        let server_url = if command.state == ProcessState::Running
                            && port_confirmed
                            && process_exposes_application_url(project, &command)
                        {
                            self.managed.running
                                .get(&command.id)
                                .and_then(|running| {
                                    assigned_port
                                        .and_then(|port| {
                                            running
                                                .urls
                                                .iter()
                                                .rev()
                                                .find(|url| url.port() == port)
                                        })
                                        .or_else(|| running.urls.last())
                                })
                                .cloned()
                                .or_else(|| {
                                    assigned_port.and_then(|port| {
                                        extract_local_urls(&format!(
                                            "http://localhost:{}",
                                            port.value()
                                        ))
                                        .pop()
                                    })
                                })
                        } else {
                            None
                        };
                        let (http_health, http_health_checking) = self
                            .managed
                            .running
                            .get(&command.id)
                            .map(|running| {
                                let health = server_url.as_ref().and_then(|server_url| {
                                    running
                                        .http_health
                                        .as_ref()
                                        .filter(|health| health.url == server_url.address())
                                        .cloned()
                                });
                                (health, running.http_health_receiver.is_some())
                            })
                            .unwrap_or((None, false));
                        // The badge shows one of the four states (T041, D-01); a port conflict is
                        // a problem whose reason is written under the row. The site, when it was
                        // checked, is a separate line with the same words as the project list.
                        let (state_label, state_color) = if port_conflict.is_some() {
                            ("Com problema", theme::WARNING)
                        } else {
                            process_state_display(command.state)
                        };
                        let site = http_health
                            .as_ref()
                            .filter(|_| command.state == ProcessState::Running)
                            .map(|health| project_ui::HttpAvailability::from_health(&health.status));
                        // One row per service (T037.02): Serviço · Estado · Porta, then the
                        // actions, always in the same place. A failure says why and what to do
                        // under the row; the rest is one click away in Detalhes.
                        let details_open = self.expanded_processes.contains(&command.id);
                        let failure_reason = (command.state == ProcessState::Failed)
                            .then(|| {
                                self.managed
                                    .failures
                                    .get(&command.id)
                                    .map(|failure| failure_sentence(failure, port_holder.as_deref()))
                            })
                            .flatten();
                        let build_logs = if self.managed.running.contains_key(&command.id) {
                            None
                        } else {
                            self.managed
                                .build_logs
                                .get(&command.id)
                                .or_else(|| {
                                    self.managed.builds.get(&command.id).map(|job| &job.logs)
                                })
                                .filter(|logs| !logs.is_empty())
                        };
                        let has_logs = self.managed.running.contains_key(&command.id)
                            || process_history
                                .as_ref()
                                .is_some_and(|history| !history.logs.is_empty());
                        let port_text = assigned_port
                            .or(command.expected_port)
                            // In words: a bare dash or number read as a loose mark (T052).
                            .map_or_else(
                                || "Sem porta".to_owned(),
                                |port| format!("Porta {}", port.value()),
                            );
                        Frame::new()
                            .fill(theme::BACKGROUND)
                            .stroke(Stroke::new(1.0, theme::BORDER.gamma_multiply(0.6)))
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                // The actions stay on the row when they fit; in a narrow window
                                // they go to a second line, right-aligned, and the row keeps
                                // Serviço, Estado and Porta readable.
                                let narrow = ui.available_width() < 760.0;
                                let mut actions = |ui: &mut egui::Ui| {
                                        let details = if details_open {
                                            "Ocultar detalhes"
                                        } else {
                                            "Detalhes"
                                        };
                                        if ui.button(details).clicked() {
                                            action = Some(ProcessAction::ToggleDetails(
                                                command.id.clone(),
                                            ));
                                        }
                                        if has_logs
                                            && ui
                                                .button(RichText::new(format!(
                                                    "{TERMINAL}  Ver logs"
                                                )))
                                                .clicked()
                                        {
                                            action =
                                                Some(ProcessAction::ViewLogs(command.id.clone()));
                                        }
                                        match command.state {
                                            ProcessState::Running => {
                                                if ui.button("Reiniciar").clicked() {
                                                    action = Some(ProcessAction::Restart(
                                                        command.id.clone(),
                                                    ));
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new("Parar")
                                                            .fill(theme::DANGER.gamma_multiply(0.18))
                                                            .stroke(Stroke::new(
                                                                1.0,
                                                                theme::DANGER.gamma_multiply(0.65),
                                                            )),
                                                    )
                                                    .clicked()
                                                {
                                                    action = Some(ProcessAction::Stop(
                                                        command.id.clone(),
                                                    ));
                                                }
                                            }
                                            ProcessState::Starting => {
                                                // The compilation can be interrupted (T028.02).
                                                if self.managed.builds.contains_key(&command.id)
                                                    && ui.button("Parar").clicked()
                                                {
                                                    action = Some(ProcessAction::Stop(
                                                        command.id.clone(),
                                                    ));
                                                }
                                                ui.add_enabled(
                                                    false,
                                                    egui::Button::new("Iniciando..."),
                                                );
                                            }
                                            ProcessState::Stopped
                                            | ProcessState::Completed
                                            | ProcessState::Failed => {
                                                let start = ui.add_enabled(
                                                    environment.is_ready(),
                                                    egui::Button::new(RichText::new(format!(
                                                        "{PLAY}  {}",
                                                        if port_conflict.is_some()
                                                            || command.state == ProcessState::Failed
                                                        {
                                                            "Tentar de novo"
                                                        } else {
                                                            "Iniciar"
                                                        }
                                                    )))
                                                    .fill(theme::PRIMARY_FILL),
                                                );
                                                if start.clicked() {
                                                    action = Some(ProcessAction::Start(
                                                        command.id.clone(),
                                                    ));
                                                }
                                            }
                                        }
                                        if let Some(server_url) = &server_url
                                            && ui
                                                .button(RichText::new(format!(
                                                    "{ARROW_SQUARE_OUT}  Abrir site"
                                                )))
                                                .on_hover_text(server_url.address())
                                                .clicked()
                                        {
                                            action = Some(ProcessAction::OpenUrl(
                                                server_url.address().to_owned(),
                                            ));
                                        }
                                };
                                ui.horizontal(|ui| {
                                    let column = |width: f32| {
                                        (egui::vec2(width, 24.0), Layout::left_to_right(Align::Center))
                                    };
                                    let (size, layout) = column(160.0);
                                    ui.allocate_ui_with_layout(size, layout, |ui| {
                                        ui.set_min_width(size.x);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&command.name)
                                                    .strong()
                                                    .size(theme::TEXT_BODY),
                                            )
                                            .truncate(),
                                        );
                                    });
                                    let (size, layout) = column(130.0);
                                    ui.allocate_ui_with_layout(size, layout, |ui| {
                                        ui.set_min_width(size.x);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            runtime_badge(ui, state_label, state_color);
                                            if let Some(site) = site {
                                                ui.label(
                                                    RichText::new(site.label())
                                                        .color(site.color())
                                                        .size(theme::TEXT_DETAIL),
                                                )
                                                .on_hover_text(site.detail());
                                            }
                                        });
                                    });
                                    let (size, layout) = column(84.0);
                                    ui.allocate_ui_with_layout(size, layout, |ui| {
                                        ui.set_min_width(size.x);
                                        ui.label(
                                            RichText::new(&port_text)
                                                .color(theme::MUTED)
                                                .size(theme::TEXT_DETAIL),
                                        );
                                    });
                                    if !narrow {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            actions(ui);
                                        });
                                    }
                                });
                                if narrow {
                                    // A line one button tall: the layout would take all the height left.
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(ui.available_width(), 32.0),
                                        Layout::right_to_left(Align::Center),
                                        |ui| actions(ui),
                                    );
                                }
                                if let Some(conflict) = &port_conflict {
                                    ui.add_space(4.0);
                                    Frame::new()
                                        .fill(theme::DANGER.gamma_multiply(0.08))
                                        .stroke(Stroke::new(1.0, theme::DANGER.gamma_multiply(0.4)))
                                        .corner_radius(6)
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new(port_conflict_details(conflict))
                                                        .color(Color32::from_rgb(245, 144, 144))
                                                        .size(theme::TEXT_DETAIL),
                                                );
                                                if conflict.owner.is_some()
                                                    && ui
                                                        .add(
                                                            egui::Button::new("Encerrar processo")
                                                                .small(),
                                                        )
                                                        .clicked()
                                                {
                                                    action =
                                                        Some(ProcessAction::ResolvePortConflict(
                                                            command.id.clone(),
                                                        ));
                                                }
                                            });
                                        });
                                } else if failure_reason.is_some() || failure_suggestion.is_some()
                                {
                                    ui.add_space(4.0);
                                    Frame::new()
                                        .fill(theme::WARNING.gamma_multiply(0.07))
                                        .stroke(Stroke::new(1.0, theme::WARNING.gamma_multiply(0.3)))
                                        .corner_radius(6)
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            if let Some(reason) = &failure_reason {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(reason)
                                                            .color(Color32::from_rgb(255, 215, 112))
                                                            .size(theme::TEXT_DETAIL),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                            if let Some(suggestion) = &failure_suggestion {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(format!(
                                                            "Sugestão: {suggestion}"
                                                        ))
                                                        .color(Color32::from_rgb(255, 215, 112))
                                                        .size(theme::TEXT_DETAIL),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                        });
                                }
                                // A failed compilation shows its output without a click: it is
                                // the reason the program did not start.
                                let show_build = build_logs.is_some()
                                    && (details_open || command.state == ProcessState::Failed);
                                if !details_open && !show_build {
                                    return;
                                }
                                ui.add_space(4.0);
                                if details_open {
                                    if let Some(server_url) = &server_url {
                                        let (message, color) = match &http_health {
                                            Some(health) => http_health_display(&health.status),
                                            None if http_health_checking => (
                                                "Verificando resposta HTTP...".to_owned(),
                                                theme::MUTED,
                                            ),
                                            None => (
                                                "Aguardando verificação HTTP...".to_owned(),
                                                theme::MUTED,
                                            ),
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "{} · {message}",
                                                server_url.address()
                                            ))
                                            .color(color)
                                            .size(theme::TEXT_DETAIL),
                                        );
                                    }
                                    if let (Some(preferred), Some(selected)) =
                                        (command.expected_port, assigned_port)
                                        && preferred != selected
                                    {
                                        ui.label(
                                            RichText::new(format!(
                                                "Porta {} · ajustada automaticamente (preferida: {})",
                                                selected.value(),
                                                preferred.value()
                                            ))
                                            .color(theme::SUCCESS)
                                            .size(theme::TEXT_DETAIL),
                                        );
                                    } else if server_url.is_none()
                                        && port_conflict.is_none()
                                        && let Some(port) = command.expected_port
                                    {
                                        ui.label(
                                            RichText::new(format!(
                                                "Porta prevista: {} · verificada antes de iniciar",
                                                port.value()
                                            ))
                                            .color(theme::MUTED)
                                            .size(theme::TEXT_DETAIL),
                                        );
                                    }
                                    if !matches!(
                                        command.state,
                                        ProcessState::Running | ProcessState::Starting
                                    ) && let Some(history) = &process_history
                                        && history.updated_at > 0
                                    {
                                        ui.label(
                                            RichText::new(format!(
                                                "Última execução: {} · {}{}",
                                                relative_time(history.updated_at),
                                                service_history_status(&history.status),
                                                history
                                                    .port
                                                    .map(|port| format!(" · porta {port}"))
                                                    .unwrap_or_default()
                                            ))
                                            .color(theme::MUTED)
                                            .size(theme::TEXT_DETAIL),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(command.command_line())
                                            .color(theme::MUTED)
                                            .monospace()
                                            .size(theme::TEXT_DETAIL),
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        if command.working_directory != command.project_path
                                            && let Ok(relative) = command
                                                .working_directory
                                                .strip_prefix(&command.project_path)
                                        {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Pasta: {}",
                                                    relative.display()
                                                ))
                                                .color(theme::MUTED)
                                                .size(theme::TEXT_DETAIL),
                                            );
                                        }
                                        if let Some(process_id) = command.process_id {
                                            ui.label(
                                                RichText::new(format!("PID {process_id}"))
                                                    .color(theme::MUTED)
                                                    .monospace()
                                                    .size(theme::TEXT_DETAIL),
                                            );
                                        }
                                        if let Some(exit_code) = command.exit_code {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Código de saída: {exit_code}"
                                                ))
                                                .color(theme::MUTED)
                                                .monospace()
                                                .size(theme::TEXT_DETAIL),
                                            );
                                        }
                                    });
                                }
                                if show_build && let Some(logs) = build_logs {
                                    egui::CollapsingHeader::new(format!("Saída ({})", logs.len()))
                                        .id_salt(format!("build-logs-{}", command.id))
                                        .default_open(true)
                                        .show(ui, |ui| {
                                            egui::ScrollArea::vertical()
                                                .max_height(160.0)
                                                .stick_to_bottom(true)
                                                .show(ui, |ui| {
                                                    for line in logs {
                                                        ui.label(
                                                            RichText::new(line)
                                                                .monospace()
                                                                .size(theme::TEXT_DETAIL),
                                                        );
                                                    }
                                                });
                                        });
                                }
                                if details_open
                                    && let Some(running) = self.managed.running.get(&command.id)
                                    && !running.logs.is_empty()
                                {
                                    egui::CollapsingHeader::new(format!(
                                        "Saída ({})",
                                        running.logs.len()
                                    ))
                                    .id_salt(format!("logs-{}", command.id))
                                    .show(ui, |ui| {
                                        if ui
                                            .add(egui::Button::new("Limpar saída").small())
                                            .clicked()
                                        {
                                            action =
                                                Some(ProcessAction::ClearLogs(command.id.clone()));
                                        }
                                        egui::ScrollArea::vertical()
                                            .max_height(160.0)
                                            .stick_to_bottom(true)
                                            .show(ui, |ui| {
                                                for line in &running.logs {
                                                    ui.label(
                                                        RichText::new(line)
                                                            .color(theme::MUTED)
                                                            .monospace()
                                                            .size(theme::TEXT_DETAIL),
                                                    );
                                                }
                                            });
                                    });
                                }
                            });
                    }
                });
            // No trailing space: the next section of the page adds its own (T052).
        }
        match action {
            Some(ProcessAction::Start(id)) => self.start_one_process(&id),
            Some(ProcessAction::Stop(id)) => self.stop_process(&id),
            Some(ProcessAction::Restart(id)) => self.restart_process(&id),
            Some(ProcessAction::ClearLogs(id)) => self.clear_process_logs(&id),
            Some(ProcessAction::ToggleDetails(id)) => {
                if !self.expanded_processes.remove(&id) {
                    self.expanded_processes.insert(id);
                }
            }
            Some(ProcessAction::ViewLogs(id)) => self.managed.terminal = Some(id),
            Some(ProcessAction::OpenUrl(url)) => {
                ui.ctx().open_url(egui::OpenUrl::new_tab(&url));
                self.notify(format!("Abrindo {url}"));
            }
            Some(ProcessAction::ResolvePortConflict(id)) => {
                self.request_port_owner_termination(&id);
            }
            None => {}
        }
    }
}
