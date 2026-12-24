//! "Ambientes de projetos" on Projetos (T069): the section, its cards, the window that
//! creates or edits an environment, "Detalhes" and the confirmation of "Parar". The order and
//! the rules of a start live in `project_groups`; here each project is started and stopped
//! through the same actions as its own card.

use super::project_groups::{self, Command, GroupRun, Observation, Observed, Signal, Step};
use super::project_ui::{HttpAvailability, PrimaryAction, ProjectState};
use super::*;
use crate::config::ProjectGroup;
use egui_phosphor::regular::{ARROW_RIGHT, CIRCLE, PLAY, PLUS, STOP, WARNING_CIRCLE};

/// The window that creates or edits an environment.
pub(super) struct GroupEditor {
    /// The name before editing; `None` creates a new environment.
    original: Option<String>,
    name: String,
    projects: Vec<PathBuf>,
    search: String,
    error: Option<&'static str>,
}

/// What the section's windows wait for.
#[derive(Default)]
pub(super) struct GroupWindows {
    pub editor: Option<GroupEditor>,
    pub details: Option<String>,
    pub stop: Option<String>,
    pub remove: Option<String>,
    /// Compose projects of a "Parar" still to stop, one at a time: the container
    /// confirmation shows one project at a time.
    pub stop_queue: VecDeque<PathBuf>,
    /// The editor and "Detalhes" were open last frame, and the control that opened each:
    /// the focus moves into a window when it opens and goes back when it closes (CA-9).
    editor_open: Option<Option<egui::Id>>,
    details_open: Option<Option<egui::Id>>,
}

/// The first frame a window is shown: remembers the control that had the focus. Returns
/// whether the window just opened.
fn window_opening(was_open: &mut Option<Option<egui::Id>>, ctx: &egui::Context) -> bool {
    if was_open.is_some() {
        return false;
    }
    *was_open = Some(ctx.memory(|memory| memory.focused()));
    true
}

/// The window closed: the focus goes back to the control that opened it.
fn window_closed(was_open: &mut Option<Option<egui::Id>>, ctx: &egui::Context, restore: bool) {
    if let Some(Some(origin)) = was_open.take()
        && restore
    {
        ctx.memory_mut(|memory| memory.request_focus(origin));
    }
}

fn observed(state: ProjectState) -> Observed {
    match state {
        ProjectState::Running => Observed::Running,
        ProjectState::Starting => Observed::Starting,
        ProjectState::Stopped => Observed::Stopped,
        ProjectState::Problem => Observed::Problem,
    }
}

fn state_label(state: Observed) -> (&'static str, Color32) {
    match state {
        Observed::Running => ("Rodando", theme::SUCCESS),
        Observed::Starting => ("Iniciando", theme::PRIMARY),
        Observed::Stopped => ("Parado", theme::MUTED),
        Observed::Problem => ("Com problema", theme::WARNING),
    }
}

/// "Detalhes": what this run saw for one project.
fn step_text(step: &Step) -> String {
    match step {
        Step::Waiting => "Na fila para iniciar.".to_owned(),
        Step::Starting { .. } => "Iniciando.".to_owned(),
        Step::Started(Signal::Responding) => "Iniciado: o site respondeu.".to_owned(),
        Step::Started(Signal::Port) => "Iniciado: a porta do projeto abriu.".to_owned(),
        Step::Started(Signal::ProcessOnly) => {
            "Processo em execução; prontidão do serviço não verificada.".to_owned()
        }
        Step::AlreadyRunning => {
            "Já estava rodando antes deste início. Parar o ambiente não vai pará-lo.".to_owned()
        }
        Step::Failed(reason) => format!("Não iniciou: {reason}"),
        Step::NotStarted => {
            "Não iniciado: o início foi cancelado ou o processo terminou sem erro.".to_owned()
        }
        Step::Skipped => "Não iniciado: um projeto anterior não iniciou.".to_owned(),
    }
}

/// The actions of an environment's card, in reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CardButton {
    Progress,
    Start,
    Logs,
    Stop,
    Details,
}

/// The state and the reason of an environment's card. The state is a polite live region that
/// says the whole line ("Ambiente loja: Iniciando. Iniciando api (2 de 3)."), so a screen
/// reader announces each step, a failure and the end of a start (CA-9).
fn group_state_line(ui: &mut egui::Ui, name: &str, state: Observed, reason: Option<&str>) {
    let (label, color) = state_label(state);
    ui.horizontal(|ui| {
        let icon = if state == Observed::Problem {
            WARNING_CIRCLE
        } else {
            CIRCLE
        };
        ui.label(RichText::new(icon).color(color).size(theme::TEXT_DETAIL));
        let spoken = match reason {
            Some(reason) => format!("Ambiente {name}: {label}. {reason}"),
            None => format!("Ambiente {name}: {label}."),
        };
        let response = announced(
            ui.label(RichText::new(label).color(color).strong()),
            egui::Role::Label,
            &spoken,
        );
        notice::mark_live(ui, response.id);
    });
    if let Some(reason) = reason {
        ui.add(egui::Label::new(RichText::new(reason).size(theme::TEXT_DETAIL)).wrap());
    }
}

impl LocalCodePilot {
    fn project_named(&self, path: &Path) -> Option<&Project> {
        self.projects.iter().find(|project| project.path == path)
    }

    fn group_project_name(&self, path: &Path) -> String {
        self.project_named(path).map_or_else(
            || {
                path.file_name()
                    .map_or_else(|| display_path(path), |name| name.to_string_lossy().into())
            },
            |project| project.name.clone(),
        )
    }

    /// A confirmation, preparation or installation for `path` is open or running, or the
    /// app shows a window that may belong to its start.
    fn project_start_busy(&self, path: &Path) -> bool {
        self.command_confirmations
            .iter()
            .any(|confirmation| confirmation.project_path == path)
            || self.migrations.awaiting(path)
            || self.migrations.running(path)
            || self.environment_plan_request.is_some()
            || self.environment_plan_confirmation.is_some()
            || self.database.confirmation.is_some()
            || self.database.sql_confirmation.is_some()
            || self.database.fix_confirmation.is_some()
            || self.database.jobs.contains_key(path)
            || self
                .dependency_installs
                .get(path)
                .is_some_and(|session| session.receiver.is_some())
            || self.container_state.busy()
    }

    fn group_observation(&self, path: &Path) -> Observation {
        let Some(project) = self.project_named(path).cloned() else {
            return Observation {
                found: false,
                state: Observed::Stopped,
                responding: false,
                has_address: false,
                busy: false,
                startable: false,
                containers: false,
                reason: None,
            };
        };
        let summary = self.project_summary(&project);
        Observation {
            found: true,
            state: observed(summary.state),
            responding: matches!(summary.http, Some(HttpAvailability::Responding(_))),
            has_address: summary.url.is_some(),
            busy: self.project_start_busy(path),
            startable: !matches!(
                summary.primary,
                PrimaryAction::DefineCommand | PrimaryAction::Details
            ),
            containers: summary.uses_containers,
            reason: summary.reason.clone(),
        }
    }

    /// Each frame: the current step of every run, and the next Compose project of a
    /// "Parar" once the containers are free.
    pub(super) fn advance_group_runs(&mut self, ctx: &egui::Context) {
        let names = self.group_runs.keys().cloned().collect::<Vec<_>>();
        let now = Instant::now();
        for name in names {
            let Some(path) = self
                .group_runs
                .get(&name)
                .and_then(|run| run.current().map(|index| run.steps[index].0.clone()))
            else {
                continue;
            };
            let seen = self.group_observation(&path);
            let Some(run) = self.group_runs.get_mut(&name) else {
                continue;
            };
            match run.advance(now, &seen) {
                Some(Command::Start(path)) => {
                    self.apply_project_action(ctx, ProjectCardAction::Start(path));
                }
                Some(Command::StartContainers(path)) => {
                    self.apply_project_action(ctx, ProjectCardAction::StartContainers(path));
                }
                None => {}
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if !self.container_state.busy()
            && let Some(path) = self.group_windows.stop_queue.pop_front()
        {
            self.apply_project_action(ctx, ProjectCardAction::StopContainers(path));
        }
        if !self.group_windows.stop_queue.is_empty() {
            // Nothing else may repaint once the run is gone: keep checking for free containers.
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn start_group(&mut self, name: &str) {
        let Some(group) = self
            .workspace_state
            .project_groups
            .iter()
            .find(|group| group.name == name)
        else {
            return;
        };
        let run = GroupRun::new(&group.projects);
        self.group_runs.insert(group.name.clone(), run);
    }

    /// Stops what this environment's run started, nothing else (CA-7).
    fn stop_group(&mut self, ctx: &egui::Context, name: &str) {
        let Some(run) = self.group_runs.get(name) else {
            return;
        };
        let started = run
            .steps
            .iter()
            .rev()
            .filter(|(path, _)| run.started.contains(path))
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        for path in started {
            let containers = self
                .project_named(&path)
                .cloned()
                .is_some_and(|project| self.project_summary(&project).uses_containers);
            if containers {
                self.group_windows.stop_queue.push_back(path);
            } else {
                self.apply_project_action(ctx, ProjectCardAction::Stop(path));
            }
        }
        self.group_runs.remove(name);
    }

    /// The section at the top of Projetos: "Ambientes de projetos", "Criar ambiente" and a
    /// card per environment. With a search, only environments whose name matches (CA-2).
    pub(super) fn project_groups_section(&mut self, ui: &mut egui::Ui) {
        if self.projects.len() < 2 {
            return;
        }
        let query = self.search.trim().to_lowercase();
        let groups = self
            .workspace_state
            .project_groups
            .iter()
            .filter(|group| query.is_empty() || group.name.to_lowercase().contains(&query))
            .cloned()
            .collect::<Vec<_>>();
        if !query.is_empty() && groups.is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Ambientes de projetos")
                    .strong()
                    .size(theme::TEXT_HEADING),
            );
            ui.add_space(8.0);
            let create = format!("{PLUS}  Criar ambiente");
            if announced(ui.button(&create), egui::Role::Button, "Criar ambiente").clicked() {
                self.group_windows.editor = Some(GroupEditor {
                    original: None,
                    name: String::new(),
                    projects: Vec::new(),
                    search: String::new(),
                    error: None,
                });
            }
        });
        if groups.is_empty() {
            ui.label(
                RichText::new(
                    "Junte projetos que funcionam juntos, como frontend, API e banco, para iniciar todos na ordem que você escolher.",
                )
                .color(theme::MUTED)
                .size(theme::TEXT_DETAIL),
            );
        }
        for group in &groups {
            self.group_card(ui, group);
        }
        ui.add_space(12.0);
    }

    fn group_card(&mut self, ui: &mut egui::Ui, group: &ProjectGroup) {
        let ctx = ui.ctx().clone();
        let run = self.group_runs.get(&group.name).cloned();
        let states = group
            .projects
            .iter()
            .map(|path| self.group_observation(path).state)
            .collect::<Vec<_>>();
        let running = states
            .iter()
            .filter(|state| **state == Observed::Running)
            .count();
        let (state, reason) = match &run {
            Some(run) if !run.finished() => (
                Observed::Starting,
                run.progress(|path| self.group_project_name(path)),
            ),
            Some(run) if run.failed().is_some() => {
                let (path, _) = run.failed().expect("checked");
                (
                    Observed::Problem,
                    Some(format!(
                        "Não foi possível iniciar {}. Os próximos projetos não foram iniciados.",
                        self.group_project_name(path)
                    )),
                )
            }
            Some(run) if run.not_started().is_some() => {
                let path = run.not_started().expect("checked");
                (
                    project_groups::overall(&states),
                    Some(format!(
                        "{} não foi iniciado. Os próximos projetos também não.",
                        self.group_project_name(path)
                    )),
                )
            }
            _ => {
                let state = project_groups::overall(&states);
                let reason = match state {
                    Observed::Problem => group
                        .projects
                        .iter()
                        .zip(&states)
                        .find(|(_, state)| **state == Observed::Problem)
                        .map(|(path, _)| {
                            format!("{} está com problema.", self.group_project_name(path))
                        }),
                    Observed::Running if running < group.projects.len() => Some(format!(
                        "{running} de {} projetos rodando.",
                        group.projects.len()
                    )),
                    _ => None,
                };
                (state, reason)
            }
        };
        let can_stop = run.as_ref().is_some_and(|run| !run.started.is_empty());
        let starting = run.as_ref().is_some_and(|run| !run.finished());
        let not_started = run.as_ref().is_some_and(|run| run.not_started().is_some());
        let failed = run
            .as_ref()
            .and_then(|run| run.failed().map(|(path, _)| path.to_path_buf()));
        Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&group.name).strong().size(theme::TEXT_TITLE));
                        let names = group
                            .projects
                            .iter()
                            .map(|path| self.group_project_name(path))
                            .collect::<Vec<_>>();
                        // The arrow is an icon a screen reader does not read: say the order.
                        announced(
                            ui.label(
                                RichText::new(names.join(&format!(" {ARROW_RIGHT} ")))
                                    .color(theme::MUTED)
                                    .size(theme::TEXT_DETAIL),
                            ),
                            egui::Role::Label,
                            &format!("Ordem de início: {}", names.join(", ")),
                        );
                    });
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        group_state_line(ui, &group.name, state, reason.as_deref());
                    });
                    // Reading order (and Tab order): the main action, Parar, then Detalhes, laid
                    // out against the right edge.
                    let mut buttons = Vec::new();
                    if starting {
                        buttons.push(CardButton::Progress);
                    } else if failed.is_some() {
                        buttons.push(CardButton::Logs);
                        if can_stop {
                            buttons.push(CardButton::Stop);
                        }
                    } else if not_started {
                        buttons.push(CardButton::Start);
                        if can_stop {
                            buttons.push(CardButton::Stop);
                        }
                    } else if can_stop && state == Observed::Running {
                        buttons.push(CardButton::Stop);
                    } else {
                        buttons.push(CardButton::Start);
                    }
                    buttons.push(CardButton::Details);
                    let start_label = format!("{PLAY}  Iniciar");
                    let stop_label = format!("{STOP}  Parar");
                    let width = |ui: &egui::Ui, button: CardButton| match button {
                        CardButton::Progress => 16.0,
                        CardButton::Start => button_width(ui, &start_label).max(96.0),
                        CardButton::Logs => button_width(ui, "Ver logs").max(96.0),
                        CardButton::Stop => button_width(ui, &stop_label),
                        CardButton::Details => button_width(ui, "Detalhes"),
                    };
                    let total = buttons.iter().map(|button| width(ui, *button)).sum::<f32>()
                        + ui.spacing().item_spacing.x * (buttons.len() - 1) as f32;
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add_space((ui.available_width() - total).max(0.0));
                        let primary = |ui: &mut egui::Ui, label: &str, spoken: &str| {
                            announced(
                                ui.add(
                                    egui::Button::new(
                                        RichText::new(label).color(Color32::WHITE).strong(),
                                    )
                                    .fill(theme::PRIMARY_FILL)
                                    .min_size(egui::vec2(96.0, 32.0)),
                                ),
                                egui::Role::Button,
                                spoken,
                            )
                            .clicked()
                        };
                        for button in buttons {
                            match button {
                                CardButton::Progress => {
                                    let response = ui.add(egui::Spinner::new().size(16.0));
                                    let text = reason.clone().unwrap_or_else(|| "Iniciando".into());
                                    response.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::ProgressIndicator,
                                            true,
                                            &text,
                                        )
                                    });
                                }
                                CardButton::Logs => {
                                    let Some(path) = &failed else { continue };
                                    if primary(
                                        ui,
                                        "Ver logs",
                                        &format!("Ver logs de {}", self.group_project_name(path)),
                                    ) {
                                        self.apply_project_action(
                                            &ctx,
                                            ProjectCardAction::OpenProject(path.clone()),
                                        );
                                    }
                                }
                                CardButton::Start => {
                                    if primary(
                                        ui,
                                        &start_label,
                                        &format!("Iniciar ambiente {}", group.name),
                                    ) {
                                        self.start_group(&group.name);
                                    }
                                }
                                CardButton::Stop => {
                                    // The same look as a project's "Parar".
                                    if announced(
                                        ui.button(RichText::new(&stop_label).color(theme::DANGER)),
                                        egui::Role::Button,
                                        &format!("Parar ambiente {}", group.name),
                                    )
                                    .clicked()
                                    {
                                        self.group_windows.stop = Some(group.name.clone());
                                    }
                                }
                                CardButton::Details => {
                                    if announced(
                                        ui.button("Detalhes"),
                                        egui::Role::Button,
                                        &format!("Detalhes do ambiente {}", group.name),
                                    )
                                    .clicked()
                                    {
                                        self.group_windows.details = Some(group.name.clone());
                                    }
                                }
                            }
                        }
                    });
                });
            });
        ui.add_space(6.0);
    }

    /// The windows of the section, drawn over any page.
    pub(super) fn show_group_windows(&mut self, root_ui: &mut egui::Ui) {
        let ctx = root_ui.ctx().clone();
        self.show_group_editor(&ctx);
        self.show_group_details(&ctx);
        if let Some(name) = self.group_windows.stop.clone() {
            self.show_group_stop(&ctx, &name);
        }
        if let Some(name) = self.group_windows.remove.clone() {
            let choice = components::Confirmation {
                id: "remove-project-group",
                title: &format!("Remover o ambiente {name}?"),
                consequence: "Os projetos continuam na lista e nada é parado.",
                confirm: "Remover ambiente",
                destructive: false,
            }
            .show(&ctx, |_| {});
            match choice {
                Some(components::Choice::Confirm) => {
                    self.workspace_state
                        .project_groups
                        .retain(|group| group.name != name);
                    self.group_runs.remove(&name);
                    self.workspace_dirty = true;
                    self.group_windows.remove = None;
                    self.group_windows.details = None;
                }
                Some(components::Choice::Cancel) => self.group_windows.remove = None,
                None => {}
            }
        }
    }

    fn show_group_stop(&mut self, ctx: &egui::Context, name: &str) {
        let Some(run) = self.group_runs.get(name).cloned() else {
            self.group_windows.stop = None;
            return;
        };
        // In the order they stop: the reverse of the start order.
        let stops = run
            .steps
            .iter()
            .rev()
            .filter(|(path, _)| run.started.contains(path))
            .map(|(path, _)| self.group_project_name(path))
            .collect::<Vec<_>>();
        let keeps = run
            .steps
            .iter()
            .filter(|(path, _)| !run.started.contains(path))
            .filter(|(path, _)| self.group_observation(path).state == Observed::Running)
            .map(|(path, _)| self.group_project_name(path))
            .collect::<Vec<_>>();
        let choice = components::Confirmation {
            id: "stop-project-group",
            title: &format!("Parar o ambiente {name}?"),
            consequence: "Só param os projetos que este ambiente iniciou. Os bancos de dados preparados pelo app continuam rodando.",
            confirm: "Parar ambiente",
            destructive: false,
        }
        .show(ctx, |ui| {
            ui.label(format!("Vão parar, nesta ordem: {}.", stops.join(", ")));
            if !keeps.is_empty() {
                ui.label(format!(
                    "Continuam rodando, porque já estavam rodando antes: {}.",
                    keeps.join(", ")
                ));
            }
            ui.add_space(6.0);
        });
        match choice {
            Some(components::Choice::Confirm) => {
                self.group_windows.stop = None;
                self.stop_group(ctx, name);
            }
            Some(components::Choice::Cancel) => self.group_windows.stop = None,
            None => {}
        }
    }

    fn show_group_details(&mut self, ctx: &egui::Context) {
        let Some(name) = self.group_windows.details.clone() else {
            return;
        };
        let Some(group) = self
            .workspace_state
            .project_groups
            .iter()
            .find(|group| group.name == name)
            .cloned()
        else {
            self.group_windows.details = None;
            return;
        };
        let run = self.group_runs.get(&name).cloned();
        let mut open = true;
        let mut action = None;
        let mut edit = false;
        let mut remove = false;
        let opening = window_opening(&mut self.group_windows.details_open, ctx);
        let focus_first = |response: &egui::Response| {
            if opening && !response.ctx.memory(|memory| memory.has_focus(response.id)) {
                response.request_focus();
            }
        };
        let mut focused_one = false;
        let shown = components::centered_dialog(egui::Window::new(format!("Ambiente {name}")))
            .id(egui::Id::unique("project-group-details"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Ordem de início")
                        .strong()
                        .size(theme::TEXT_HEADING),
                );
                for (index, path) in group.projects.iter().enumerate() {
                    let seen = self.group_observation(path);
                    let project = self.group_project_name(path);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{}. {project}", index + 1)).strong());
                        let (label, color) = if seen.found {
                            state_label(seen.state)
                        } else {
                            ("Fora das pastas de busca", theme::WARNING)
                        };
                        ui.label(RichText::new(label).color(color));
                        if seen.found {
                            let response = announced(
                                ui.button("Abrir projeto"),
                                egui::Role::Button,
                                &format!("Abrir projeto {project}"),
                            );
                            if !focused_one {
                                focus_first(&response);
                                focused_one = true;
                            }
                            if response.clicked() {
                                action = Some(ProjectCardAction::OpenProject(path.clone()));
                            }
                        }
                    });
                    if let Some(step) = run
                        .as_ref()
                        .and_then(|run| run.steps.iter().find(|(step, _)| step == path))
                        .map(|(_, step)| step)
                    {
                        ui.add(
                            egui::Label::new(
                                RichText::new(step_text(step))
                                    .color(theme::MUTED)
                                    .size(theme::TEXT_DETAIL),
                            )
                            .wrap(),
                        );
                    }
                    ui.label(
                        RichText::new(display_path(path))
                            .monospace()
                            .color(theme::MUTED)
                            .size(theme::TEXT_DETAIL),
                    );
                }
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Iniciar segue esta ordem e espera cada projeto ficar Rodando. Parar só para o que o ambiente iniciou nesta sessão do app.",
                        )
                        .size(theme::TEXT_DETAIL),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                let running = run.as_ref().is_some_and(|run| !run.finished());
                ui.horizontal(|ui| {
                    let response = ui.add_enabled(!running, egui::Button::new("Editar ambiente"));
                    if !focused_one {
                        focus_first(&response);
                    }
                    if response.clicked() {
                        edit = true;
                    }
                    if ui
                        .add_enabled(!running, egui::Button::new("Remover ambiente"))
                        .clicked()
                    {
                        remove = true;
                    }
                });
            });
        if let Some(action) = action {
            self.group_windows.details = None;
            window_closed(&mut self.group_windows.details_open, ctx, false);
            self.apply_project_action(ctx, action);
            return;
        }
        if edit {
            self.group_windows.details = None;
            window_closed(&mut self.group_windows.details_open, ctx, false);
            self.group_windows.editor = Some(GroupEditor {
                original: Some(group.name.clone()),
                name: group.name.clone(),
                projects: group.projects.clone(),
                search: String::new(),
                error: None,
            });
        } else if remove {
            self.group_windows.remove = Some(group.name.clone());
        } else if !open || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.group_windows.details = None;
            window_closed(&mut self.group_windows.details_open, ctx, true);
        } else if self.group_windows.remove.is_none() {
            // Tab and Shift+Tab stay inside while it is open (the removal asks over it).
            notice::keep_focus_inside(ctx, shown.as_ref().map(|shown| &shown.response));
        }
    }

    fn show_group_editor(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.group_windows.editor.take() else {
            return;
        };
        let title = if editor.original.is_some() {
            "Editar ambiente"
        } else {
            "Criar ambiente"
        };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        let opening = window_opening(&mut self.group_windows.editor_open, ctx);
        let projects = self
            .projects
            .iter()
            .map(|project| (project.path.clone(), project.name.clone()))
            .collect::<Vec<_>>();
        let shown = components::centered_dialog(egui::Window::new(title))
            .id(egui::Id::unique("project-group-editor"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.label("Nome do ambiente");
                let name = ui.add(
                    egui::TextEdit::singleline(&mut editor.name)
                        .hint_text("Por exemplo: Loja")
                        .desired_width(f32::INFINITY),
                );
                if opening {
                    // Opened from the keyboard, the focus would stay behind the window.
                    name.request_focus();
                }
                announced(name, egui::Role::TextInput, "Nome do ambiente");
                ui.add_space(8.0);
                ui.label(RichText::new("Projetos").strong());
                let search = ui.add(
                    egui::TextEdit::singleline(&mut editor.search)
                        .hint_text("Buscar projeto")
                        .desired_width(f32::INFINITY),
                );
                announced(
                    search,
                    egui::Role::TextInput,
                    "Buscar projeto para o ambiente",
                );
                let query = editor.search.trim().to_lowercase();
                egui::ScrollArea::vertical()
                    .id_salt("project-group-candidates")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for (path, project) in &projects {
                            if !query.is_empty()
                                && !project.to_lowercase().contains(&query)
                                && !display_path(path).to_lowercase().contains(&query)
                            {
                                continue;
                            }
                            let mut chosen = editor.projects.contains(path);
                            let response = ui
                                .checkbox(&mut chosen, project)
                                .on_hover_text(display_path(path));
                            if response.changed() {
                                if chosen {
                                    editor.projects.push(path.clone());
                                } else {
                                    editor.projects.retain(|item| item != path);
                                }
                            }
                        }
                    });
                ui.add_space(8.0);
                ui.label(RichText::new("Ordem de início").strong());
                if editor.projects.is_empty() {
                    ui.label(
                        RichText::new("Marque os projetos acima. Eles iniciam nesta ordem.")
                            .color(theme::MUTED)
                            .size(theme::TEXT_DETAIL),
                    );
                }
                let mut swap = None;
                let count = editor.projects.len();
                let label_width = editor
                    .projects
                    .iter()
                    .map(|path| {
                        let text = format!("99. {}", self.group_project_name(path));
                        ui.fonts_mut(|fonts| {
                            fonts
                                .layout_no_wrap(
                                    text,
                                    egui::TextStyle::Body.resolve(ui.style()),
                                    theme::TEXT,
                                )
                                .size()
                                .x
                        })
                    })
                    .fold(0.0, f32::max)
                    .min(ui.available_width() * 0.6);
                for (index, path) in editor.projects.iter().enumerate() {
                    let project = self.group_project_name(path);
                    ui.horizontal(|ui| {
                        // A column of the same width keeps "Subir" and "Descer" aligned.
                        ui.allocate_ui_with_layout(
                            egui::vec2(label_width, 24.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(label_width);
                                ui.add(
                                    egui::Label::new(format!("{}. {project}", index + 1))
                                        .truncate(),
                                );
                            },
                        );
                        if announced(
                            ui.add_enabled(index > 0, egui::Button::new("Subir")),
                            egui::Role::Button,
                            &format!("Subir {project}"),
                        )
                        .clicked()
                        {
                            swap = Some((index, index - 1));
                        }
                        if announced(
                            ui.add_enabled(index + 1 < count, egui::Button::new("Descer")),
                            egui::Role::Button,
                            &format!("Descer {project}"),
                        )
                        .clicked()
                        {
                            swap = Some((index, index + 1));
                        }
                    });
                }
                if let Some((a, b)) = swap {
                    editor.projects.swap(a, b);
                }
                if let Some(error) = editor.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(error).color(theme::WARNING));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancelar").clicked() {
                        cancel = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Salvar").color(Color32::WHITE).strong(),
                            )
                            .fill(theme::PRIMARY_FILL),
                        )
                        .clicked()
                    {
                        save = true;
                    }
                });
            });
        if save {
            let others = self
                .workspace_state
                .project_groups
                .iter()
                .filter(|group| Some(&group.name) != editor.original.as_ref())
                .map(|group| group.name.as_str());
            match project_groups::valid_name(&editor.name, others) {
                Err(error) => editor.error = Some(error),
                Ok(_) if editor.projects.is_empty() => {
                    editor.error = Some("Escolha pelo menos um projeto.");
                }
                Ok(name) => {
                    let group = ProjectGroup {
                        name: name.clone(),
                        projects: editor.projects.clone(),
                    };
                    match editor.original.as_ref().and_then(|original| {
                        self.workspace_state
                            .project_groups
                            .iter_mut()
                            .find(|group| &group.name == original)
                    }) {
                        Some(existing) => *existing = group,
                        None => self.workspace_state.project_groups.push(group),
                    }
                    if let Some(original) = &editor.original {
                        self.group_runs.remove(original);
                    }
                    self.workspace_dirty = true;
                    self.notify(format!("Ambiente {name} salvo."));
                    window_closed(&mut self.group_windows.editor_open, ctx, true);
                    return;
                }
            }
        }
        if cancel || !open || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            window_closed(&mut self.group_windows.editor_open, ctx, true);
            return;
        }
        // Tab and Shift+Tab stay inside the editor while it is open.
        notice::keep_focus_inside(ctx, shown.as_ref().map(|shown| &shown.response));
        self.group_windows.editor = Some(editor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_of_an_environment_is_announced_when_it_changes() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut live = vec![];
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                group_state_line(
                    ui,
                    "loja",
                    Observed::Starting,
                    Some("Iniciando api (2 de 3)."),
                );
            });
            output.textures_delta.clear();
            if let Some(update) = output.platform_output.accesskit_update {
                let nodes = update
                    .nodes
                    .iter()
                    .cloned()
                    .collect::<std::collections::HashMap<_, _>>();
                // egui keeps the text of a label in its text runs.
                let text = |node: &egui::accesskit::Node| {
                    node.label()
                        .or(node.value())
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            node.children()
                                .iter()
                                .filter_map(|child| nodes.get(child))
                                .filter_map(|child| child.value().or(child.label()))
                                .collect::<String>()
                        })
                };
                live = update
                    .nodes
                    .iter()
                    .filter(|(_, node)| node.live() == Some(egui::accesskit::Live::Polite))
                    .map(|(_, node)| text(node))
                    .collect();
            }
        }
        assert!(
            live.iter()
                .any(|label| label == "Ambiente loja: Iniciando. Iniciando api (2 de 3)."),
            "{live:?}"
        );
    }
}
