//! Preparing the project's environment: the installation plan and its confirmation, the
//! dependency installs and the Laravel migrations.

use super::*;

impl LocalCodePilot {
    pub(super) fn install_dependencies(&mut self, project_path: &Path, repaint: egui::Context) {
        self.request_environment_plan(project_path, repaint);
    }

    pub(super) fn request_environment_plan(&mut self, project_path: &Path, repaint: egui::Context) {
        if self
            .dependency_installs
            .get(project_path)
            .is_some_and(DependencyInstallSession::is_running)
        {
            self.dependency_terminal = Some(project_path.to_path_buf());
            return;
        }
        if self.environment_plan_request.is_some() {
            self.notify("Aguarde a preparação do plano atual");
            return;
        }
        if let Some((active_path, _)) = self
            .dependency_installs
            .iter()
            .find(|(_, session)| session.is_running())
        {
            let active_path = active_path.clone();
            self.dependency_terminal = Some(active_path);
            self.notify("Já existe uma preparação em andamento nesta máquina");
            return;
        }
        let Some(environment) = self.project_environments.get(project_path) else {
            self.notify("O diagnóstico desse projeto não está disponível");
            return;
        };
        if !environment.can_install_dependencies() && !environment.can_prepare_environment() {
            self.notify(
                environment
                    .problem_details()
                    .unwrap_or_else(|| "Não há etapas de preparação disponíveis".into()),
            );
            return;
        }
        let project_path = project_path.to_path_buf();
        let plan_project_path = project_path.clone();
        let environment = environment.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = resolve_environment_plan(&plan_project_path, &environment);
            let _ = sender.send(result);
            repaint.request_repaint();
        });
        self.environment_plan_request = Some((project_path, receiver));
        self.notify("Consultando versões e preparando o plano...");
    }

    pub(super) fn poll_environment_plan(&mut self) {
        let Some((_project_path, receiver)) = self.environment_plan_request.as_ref() else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("A preparação do plano foi interrompida".into()),
        };
        let project_path = self.environment_plan_request.take().map(|(path, _)| path);
        match result {
            Ok(plan) => self.environment_plan_confirmation = Some(plan),
            Err(error) => {
                if let Some(path) = project_path {
                    self.start_after_preparation.remove(&path);
                }
                self.notify(error)
            }
        }
    }

    pub(super) fn start_environment_plan(
        &mut self,
        plan: InstallationPlan,
        repaint: egui::Context,
    ) {
        let project_path = plan.project_path.clone();
        let verb = PlanVerb::of(&plan);
        let cancel = Arc::new(AtomicBool::new(false));
        let runner_cancel = cancel.clone();
        let runner_plan = plan.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = run_installation_plan(&runner_plan, &sender, &runner_cancel);
            let _ = sender.send(DependencyInstallEvent::Finished(result));
            repaint.request_repaint();
        });
        self.dependency_installs.insert(
            project_path.clone(),
            DependencyInstallSession {
                receiver: Some(receiver),
                logs: VecDeque::new(),
                status: DependencyInstallStatus::Running,
                plan,
                cancel,
            },
        );
        self.record_environment_preparation(&project_path, "em andamento");
        self.dependency_terminal = Some(project_path);
        self.notify(verb.started());
    }

    pub(super) fn poll_dependency_installs(&mut self, ctx: &egui::Context) {
        let mut completed = Vec::new();
        for (project_path, session) in &mut self.dependency_installs {
            if session.is_running() {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            let mut result = None;
            while let Some(receiver) = session.receiver.as_ref() {
                match receiver.try_recv() {
                    Ok(DependencyInstallEvent::Log(line)) => {
                        session.logs.push_back(line);
                        if session.logs.len() > 1_000 {
                            session.logs.pop_front();
                        }
                    }
                    Ok(DependencyInstallEvent::Finished(finished)) => {
                        result = Some(finished);
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        result = Some(Err("A instalação foi interrompida".into()));
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            if let Some(result) = result {
                session.receiver = None;
                session.status = match &result {
                    Ok(_) => DependencyInstallStatus::Succeeded,
                    Err(error) => {
                        let failure = format!("[erro] {error}");
                        if session.logs.back() != Some(&failure) {
                            session.logs.push_back(failure);
                        }
                        let logs = session.logs.iter().cloned().collect::<Vec<_>>().join("\n");
                        DependencyInstallStatus::Failed {
                            error: error.clone(),
                            suggestion: dependency_error_suggestion(&logs, error),
                        }
                    }
                };
                completed.push((
                    project_path.clone(),
                    result,
                    PlanVerb::of(&session.plan),
                    prepares_compiler(&session.plan),
                ));
            }
        }

        for (project_path, result, verb, compiler) in completed {
            // A failed or cancelled installation ends the start it was part of (T054, CA-5).
            let start_after = self.start_after_preparation.remove(&project_path);
            self.record_environment_preparation(
                &project_path,
                if result.is_ok() {
                    "concluído"
                } else {
                    "falhou"
                },
            );
            match result {
                Ok(outcome) => {
                    if let Some(path) = outcome.environment_path {
                        self.environment_path = Some(path);
                    }
                    if let Some(project) = self
                        .projects
                        .iter()
                        .find(|project| project.path == project_path)
                    {
                        let refreshed_processes =
                            project_processes(project, &self.workspace_state.custom_commands);
                        self.managed
                            .processes
                            .retain(|process| process.project_path != project_path);
                        self.managed.processes.extend(refreshed_processes);
                        let environment = inspect_project_environment(
                            project,
                            &self.managed.processes,
                            self.environment_path.as_deref(),
                        );
                        let ready = environment.is_ready();
                        self.project_environments
                            .insert(project_path.clone(), environment);
                        // Asked by "Iniciar": the start goes on, through its own confirmations
                        // of commands, database and migrations (T054, CA-3 and CA-4).
                        if start_after && ready {
                            self.dependency_terminal = None;
                            self.start_project(&project_path);
                        } else {
                            self.notify(verb.finished(ready));
                        }
                    }
                }
                Err(error) if error == PLAN_CANCELLED => {
                    self.dependency_terminal = Some(project_path);
                    self.notify(verb.cancelled_while_running());
                }
                Err(error) => {
                    self.dependency_terminal = Some(project_path);
                    if compiler {
                        self.notify(COMPILER_FAILED);
                    } else {
                        self.notify(verb.failed(&error));
                    }
                }
            }
        }
    }

    pub(super) fn record_environment_preparation(&mut self, project_path: &Path, status: &str) {
        let Some(session) = self.dependency_installs.get(project_path) else {
            return;
        };
        self.workspace_state
            .record_preparation(config::PreparationHistory {
                project_path: project_path.to_path_buf(),
                status: status.into(),
                updated_at: unix_timestamp(),
                steps: session
                    .plan
                    .steps
                    .iter()
                    .map(installation_step_command)
                    .collect(),
                logs: session.logs.iter().cloned().collect(),
            });
        self.workspace_dirty = true;
    }

    pub(super) fn prepare_laravel_migration(&mut self, project_path: &Path) {
        let project_name = self
            .projects
            .iter()
            .find(|project| project.path == project_path)
            .map(|project| project.name.clone())
            .unwrap_or_else(|| "Projeto Laravel".into());
        match create_laravel_migration(project_path, project_name) {
            Ok(migration) => self.laravel_migration = Some(migration),
            Err(error) => self.notify(error),
        }
    }

    pub(super) fn start_laravel_migration_preview(&mut self, repaint: egui::Context) {
        let Some(migration) = self.laravel_migration.as_mut() else {
            return;
        };
        let project_path = migration.project_path.clone();
        let target_constraint = migration.target_constraint.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = preview_laravel_migration(&project_path, &target_constraint, &sender);
            let _ = sender.send(LaravelMigrationEvent::PreviewFinished(result));
            repaint.request_repaint();
        });
        migration.phase = LaravelMigrationPhase::Previewing;
        migration.receiver = Some(receiver);
        migration.logs.clear();
        migration.preview = None;
        migration.error = None;
    }

    pub(super) fn apply_laravel_migration(&mut self, repaint: egui::Context) {
        let Some(migration) = self.laravel_migration.as_mut() else {
            return;
        };
        let Some(preview) = migration.preview.clone() else {
            migration.error = Some("A simulação precisa ser concluída antes da aplicação".into());
            migration.phase = LaravelMigrationPhase::Failed;
            return;
        };
        let project_path = migration.project_path.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = apply_laravel_migration_files(&project_path, &preview, &sender);
            let _ = sender.send(LaravelMigrationEvent::ApplyFinished(result));
            repaint.request_repaint();
        });
        migration.phase = LaravelMigrationPhase::Applying;
        migration.receiver = Some(receiver);
        migration.error = None;
    }

    pub(super) fn poll_laravel_migration(&mut self, ctx: &egui::Context) {
        let Some(migration) = self.laravel_migration.as_mut() else {
            return;
        };
        if matches!(
            migration.phase,
            LaravelMigrationPhase::Previewing | LaravelMigrationPhase::Applying
        ) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let mut finished = false;
        let mut applied_project = None;
        while let Some(receiver) = migration.receiver.as_ref() {
            match receiver.try_recv() {
                Ok(LaravelMigrationEvent::Log(line)) => {
                    migration.logs.push_back(line);
                    if migration.logs.len() > 1_000 {
                        migration.logs.pop_front();
                    }
                }
                Ok(LaravelMigrationEvent::PreviewFinished(result)) => {
                    finished = true;
                    match result {
                        Ok(preview) => {
                            migration.preview = Some(preview);
                            migration.phase = LaravelMigrationPhase::Ready;
                        }
                        Err(error) => {
                            migration.error = Some(error);
                            migration.phase = LaravelMigrationPhase::Failed;
                        }
                    }
                    break;
                }
                Ok(LaravelMigrationEvent::ApplyFinished(result)) => {
                    finished = true;
                    match result {
                        Ok(backup_path) => {
                            migration.backup_path = Some(backup_path);
                            migration.phase = LaravelMigrationPhase::Completed;
                            applied_project = Some(migration.project_path.clone());
                        }
                        Err(error) => {
                            migration.error = Some(error);
                            migration.phase = LaravelMigrationPhase::Failed;
                        }
                    }
                    break;
                }
                Err(TryRecvError::Disconnected) => {
                    migration.error = Some("A operação de migração foi interrompida".into());
                    migration.phase = LaravelMigrationPhase::Failed;
                    finished = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if finished {
            migration.receiver = None;
        }
        if let Some(project_path) = applied_project {
            self.dependency_installs.remove(&project_path);
            if let Some(project) = self
                .projects
                .iter()
                .find(|project| project.path == project_path)
            {
                self.project_environments.insert(
                    project_path,
                    inspect_project_environment(
                        project,
                        &self.managed.processes,
                        self.environment_path.as_deref(),
                    ),
                );
            }
            self.notify("Migração aplicada. Revise e teste o projeto.");
        }
    }

    pub(super) fn show_environment_plan_confirmation(&mut self, root_ui: &mut egui::Ui) {
        let Some(plan) = self.environment_plan_confirmation.clone() else {
            return;
        };
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        let window_height = (root_ui.max_rect().height() - 64.0).max(120.0);
        egui::Window::new(plan_window_title(&plan))
            .id(egui::Id::unique(("environment-plan", &plan.project_path)))
            .open(&mut open)
            .default_width(620.0)
            .default_height(window_height.min(640.0))
            .max_height(window_height)
            .resizable(true)
            .collapsible(false)
            .show(root_ui, |ui| {
                let details_height = (ui.available_height() - 48.0).max(32.0);
                egui::ScrollArea::vertical()
                    .id_salt(("environment-plan-details", &plan.project_path))
                    .max_height(details_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.label(RichText::new(&plan.title).strong().size(16.0));
                        if let Some(notice) = compiler_notice(&plan) {
                            ui.add(egui::Label::new(RichText::new(notice).strong()).wrap());
                        }
                        ui.label(
                            RichText::new(display_path(&plan.project_path))
                                .color(theme::MUTED)
                                .monospace()
                                .size(10.0),
                        );
                        // This window is the confirmation of these commands (LCP-SEC-001);
                        // it does not vouch for what the project's files do later.
                        ui.add(
                            egui::Label::new(
                                "Os arquivos do projeto podem mudar depois desta confirmação.",
                            )
                            .wrap(),
                        );
                        ui.add_space(10.0);
                        if !plan.requirements.is_empty() {
                            ui.label(RichText::new("Requisitos").strong().size(12.0));
                            for requirement in &plan.requirements {
                                let status = match &requirement.status {
                                    RequirementStatus::Available { version, .. } => {
                                        format!("instalado: {version}")
                                    }
                                    RequirementStatus::Missing => "não encontrado".into(),
                                    RequirementStatus::Incompatible {
                                        installed_version, ..
                                    } => format!("incompatível: {installed_version}"),
                                    RequirementStatus::Pending => "verificando".into(),
                                };
                                ui.label(format!(
                                    "{} {} · {status}",
                                    requirement.runtime, requirement.version.value
                                ));
                            }
                            ui.add_space(10.0);
                        }
                        for (index, step) in plan.steps.iter().enumerate() {
                            Frame::new()
                                .fill(theme::SURFACE)
                                .corner_radius(6)
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("{}. {}", index + 1, step.label))
                                            .strong(),
                                    );
                                    ui.label(RichText::new(&step.detail).color(theme::MUTED).size(10.0));
                                    if let Some(source) = &step.source {
                                        ui.label(
                                            RichText::new(format!("Origem: {source}"))
                                                .color(theme::MUTED)
                                                .size(9.0),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(installation_step_command(step))
                                            .color(Color32::from_rgb(150, 164, 185))
                                            .monospace()
                                            .size(9.0),
                                    );
                                });
                            ui.add_space(6.0);
                        }
                        if plan.requires_elevation() {
                            ui.label(
                                RichText::new(
                                    "O Windows solicitará autorização de administrador durante a instalação.",
                                )
                                .color(Color32::from_rgb(255, 205, 75))
                                .size(10.0),
                            );
                        }
                    });
                ui.separator();
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let cancel_button = ui.button("Cancelar");
                    // The keyboard focus moves into the window when it opens, on the safe
                    // choice, as in the command confirmation (T033.03, CA-9).
                    let focus_key = egui::Id::unique(("environment-plan-focus", &plan.project_path));
                    if !ui.data(|data| data.get_temp::<bool>(focus_key).unwrap_or(false)) {
                        cancel_button.request_focus();
                        ui.data_mut(|data| data.insert_temp(focus_key, true));
                    }
                    if cancel_button.clicked() {
                        cancel = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(plan_confirm_label(&plan))
                                .fill(theme::PRIMARY_FILL),
                        )
                        .clicked()
                    {
                        confirm = true;
                    }
                });
            });
        if confirm || cancel || !open || root_ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            root_ui.data_mut(|data| {
                data.remove::<bool>(egui::Id::unique((
                    "environment-plan-focus",
                    &plan.project_path,
                )));
            });
        }

        let escape = root_ui.input(|input| input.key_pressed(egui::Key::Escape));
        if confirm {
            self.environment_plan_confirmation = None;
            self.start_environment_plan(plan, root_ui.ctx().clone());
        } else if cancel || !open || escape {
            self.environment_plan_confirmation = None;
            // Nothing installs, nothing starts (T054, CA-2).
            self.start_after_preparation.remove(&plan.project_path);
            self.notify(PlanVerb::of(&plan).cancelled_before_running());
        }
    }

    pub(super) fn show_laravel_migration(&mut self, root_ui: &mut egui::Ui) {
        let Some(migration) = self.laravel_migration.as_ref() else {
            return;
        };
        let phase = migration.phase;
        let project_name = migration.project_name.clone();
        let current_constraint = migration.current_constraint.clone();
        let target_constraint = migration.target_constraint.clone();
        let php_version = migration.php_version.clone();
        let project_path = migration.project_path.clone();
        let logs = migration.logs.iter().cloned().collect::<Vec<_>>();
        let error = migration.error.clone();
        let backup_path = migration.backup_path.clone();
        let preview_was_ready = migration.preview.is_some();
        let mut open = true;
        let mut start_preview = false;
        let mut apply = false;
        let mut close = false;

        egui::Window::new("Migração segura do Laravel")
            .id(egui::Id::unique("laravel-migration"))
            .open(&mut open)
            .default_size([720.0, 520.0])
            .min_size([500.0, 360.0])
            .resizable(true)
            .collapsible(false)
            .show(root_ui, |ui| {
                ui.heading(&project_name);
                ui.label(
                    RichText::new(display_path(&project_path))
                        .color(theme::MUTED)
                        .monospace()
                        .size(10.0),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    runtime_badge(ui, &format!("PHP {php_version}"), runtime_color(RuntimeKind::Php));
                    runtime_badge(
                        ui,
                        &format!("Laravel {current_constraint} → {target_constraint}"),
                        technology_color(TechnologyKind::Laravel),
                    );
                });
                ui.add_space(10.0);

                match phase {
                    LaravelMigrationPhase::Confirm => {
                        ui.label("O primeiro passo executa somente uma simulação em uma pasta temporária.");
                        ui.label(
                            RichText::new(
                                "O projeto original, vendor e seus arquivos de código não serão alterados.",
                            )
                            .strong()
                            .color(theme::SUCCESS),
                        );
                        ui.add_space(8.0);
                        ui.label("A simulação irá:");
                        ui.label("• copiar composer.json e composer.lock, quando existir;");
                        ui.label(format!(
                            "• testar laravel/framework {target_constraint} sem instalar pacotes, plugins ou scripts;"
                        ));
                        ui.label("• impedir a aplicação se as dependências forem incompatíveis.");
                    }
                    LaravelMigrationPhase::Unavailable => {
                        ui.label(
                            RichText::new(format!(
                                "O PHP {php_version} instalado não permite testar {target_constraint}."
                            ))
                            .strong()
                            .color(Color32::from_rgb(255, 205, 75)),
                        );
                        ui.label(
                            "O projeto continuará na versão atual. Quando o suporte a Docker estiver disponível, a simulação poderá usar PHP 8.2 ou superior dentro do container sem exigir a atualização do PHP da máquina.",
                        );
                        ui.label(
                            "O container resolve a compatibilidade do runtime; a atualização do Laravel continuará opcional e sujeita à confirmação.",
                        );
                    }
                    LaravelMigrationPhase::Ready => {
                        ui.label(
                            RichText::new("A simulação foi concluída sem alterar o projeto.")
                                .strong()
                                .color(theme::SUCCESS),
                        );
                        ui.label(
                            "Aplicar substituirá composer.json e composer.lock e executará composer install. Um backup será criado antes da alteração.",
                        );
                    }
                    LaravelMigrationPhase::Completed => {
                        ui.label(
                            RichText::new("Migração das dependências concluída.")
                                .strong()
                                .color(theme::SUCCESS),
                        );
                        if let Some(backup_path) = &backup_path {
                            ui.label(format!("Backup: {}", backup_path.display()));
                        }
                        ui.label("Revise e teste a aplicação, pois versões principais podem exigir ajustes no código.");
                    }
                    LaravelMigrationPhase::Failed => {
                        ui.label(
                            RichText::new("A migração não pôde ser concluída.")
                                .strong()
                                .color(Color32::from_rgb(235, 87, 87)),
                        );
                        if let Some(error) = &error {
                            ui.label(error);
                        }
                        ui.label(if preview_was_ready {
                            "composer.json e composer.lock foram restaurados. Confira os logs antes de tentar novamente."
                        } else {
                            "A falha ocorreu na cópia isolada; o projeto original não foi alterado."
                        });
                    }
                    LaravelMigrationPhase::Previewing => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Testando a resolução das dependências em uma cópia isolada...");
                        });
                    }
                    LaravelMigrationPhase::Applying => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Aplicando os manifests e instalando as dependências...");
                        });
                    }
                }

                if !logs.is_empty() {
                    ui.add_space(10.0);
                    Frame::new()
                        .fill(Color32::from_rgb(7, 10, 15))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(39, 48, 64)))
                        .corner_radius(6)
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            egui::ScrollArea::both()
                                .max_height(240.0)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    for line in &logs {
                                        ui.label(
                                            RichText::new(line)
                                                .color(Color32::from_rgb(205, 214, 226))
                                                .monospace()
                                                .size(10.0),
                                        );
                                    }
                                });
                        });
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| match phase {
                    LaravelMigrationPhase::Confirm | LaravelMigrationPhase::Failed => {
                        if ui
                            .add(
                                egui::Button::new("Testar em cópia isolada")
                                    .fill(theme::PRIMARY_FILL),
                            )
                            .clicked()
                        {
                            start_preview = true;
                        }
                        if ui.button("Manter versão atual").clicked() {
                            close = true;
                        }
                    }
                    LaravelMigrationPhase::Ready => {
                        if ui
                            .add(
                                egui::Button::new("Confirmar e aplicar ao projeto")
                                    .fill(Color32::from_rgb(255, 205, 75).gamma_multiply(0.22)),
                            )
                            .clicked()
                        {
                            apply = true;
                        }
                        if ui.button("Cancelar").clicked() {
                            close = true;
                        }
                    }
                    LaravelMigrationPhase::Completed => {
                        if ui.button("Fechar").clicked() {
                            close = true;
                        }
                    }
                    LaravelMigrationPhase::Unavailable => {
                        if ui.button("Manter versão atual").clicked() {
                            close = true;
                        }
                    }
                    LaravelMigrationPhase::Previewing | LaravelMigrationPhase::Applying => {}
                });
            });

        if start_preview {
            self.start_laravel_migration_preview(root_ui.ctx().clone());
        }
        if apply {
            self.apply_laravel_migration(root_ui.ctx().clone());
        }
        if close || !open {
            self.laravel_migration = None;
        }
    }
}
