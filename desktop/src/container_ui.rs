use super::*;
#[path = "engine_start_ui.rs"]
mod engine_start_ui;
use engine_start_ui::{
    EngineStartState, progress_line, progress_sentence, start_choices, stopped_sentence,
    technical_lines,
};
use localcodepilot_core::compose_safety::{
    BlockedAction, ComposeEnvironment, ComposeName, ComposeSafety, ComposeVolume,
    classify_environment, explain, guard_container_action, guard_environment_action,
    other_project_stop, recheck_other_project_stop,
};
use localcodepilot_core::container_groups::{
    ContainerOverview, EnvironmentGroup, EnvironmentState, ProjectGroup, ServiceRow, ServiceState,
    StopScope, group_containers,
};
use localcodepilot_core::container_setup::{ContainerHostFacts, EngineGuidance, engine_guidance};
use localcodepilot_core::containers::{
    ContainerAction, ContainerCommand, ContainerEngine, ContainerProject, EngineDiagnosis,
    EngineState, RuntimeContainer, path_is_within, same_folder,
};
use localcodepilot_platform::containers::{
    ContainerExecution, ContainerExecutionEvent, ContainerExecutionOutcome, Precheck, compose_name,
    list_compose_volumes, query_engine_containers, verify_compose_action,
};
use std::hash::{DefaultHasher, Hash, Hasher};

struct ContainerSession {
    command: ContainerCommand,
    execution: Option<ContainerExecution>,
    logs: std::collections::VecDeque<String>,
    outcome: Option<ContainerExecutionOutcome>,
    /// Whether the result panel already scrolled into view.
    shown: bool,
    /// Told when the command succeeds, such as what a stop left running.
    done_message: Option<String>,
    /// A failed start is tried once more on its own, as restarting in Docker Desktop did
    /// for the founder (T067).
    retried: bool,
}

/// `projects` and `engines` are `None` after a runtime-only refresh, which keeps the
/// previous Compose scan and engine diagnosis.
struct ContainerSnapshot {
    projects: Option<Vec<ContainerProject>>,
    engines: Option<(Vec<EngineDiagnosis>, ContainerHostFacts)>,
    runtime: Vec<EngineRuntime>,
    /// Volumes are only listed on full refreshes; otherwise the previous lists are kept.
    volumes_refreshed: bool,
    compose_names: Option<ComposeNames>,
    /// Registry PATH re-read while an engine was missing.
    refreshed_path: Option<OsString>,
}

/// Containers and Compose volumes of one engine; `None` when the query failed, so the
/// Compose protection can fail closed.
#[derive(Debug, Clone)]
struct EngineRuntime {
    engine: ContainerEngine,
    containers: Option<Vec<RuntimeContainer>>,
    volumes: Option<Vec<ComposeVolume>>,
}

/// Compose project name per environment folder, with the fingerprint of the inputs that
/// decide it (manifests, `.env`, `COMPOSE_PROJECT_NAME`).
type ComposeNames = HashMap<PathBuf, (u64, ComposeName)>;

struct VolumeConfirmation {
    engine: ContainerEngine,
    directory: PathBuf,
    volumes: Vec<ComposeVolume>,
}

/// The containers to show after a read. An engine that answered gives its list; one that is
/// up but whose read failed keeps its last confirmed containers, so a card never turns
/// "Parado" without the engine saying so (T055, CA-6). An engine that is not up has none.
/// Also returns the engines whose read failed.
fn confirmed_containers(
    previous: &[RuntimeContainer],
    runtime: &[EngineRuntime],
    engines_up: &[ContainerEngine],
) -> (Vec<RuntimeContainer>, Vec<ContainerEngine>) {
    let mut containers = Vec::new();
    let mut unread = Vec::new();
    for current in runtime {
        match &current.containers {
            Some(list) => containers.extend(list.iter().cloned()),
            None if engines_up.contains(&current.engine) => {
                unread.push(current.engine);
                containers.extend(
                    previous
                        .iter()
                        .filter(|container| container.engine == current.engine)
                        .cloned(),
                );
            }
            None => {}
        }
    }
    (containers, unread)
}

fn unread_containers_message(engines: &[ContainerEngine]) -> String {
    let names = engines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" e do ");
    format!(
        "Não foi possível ler os containers do {names}. O estado mostrado é o da última leitura."
    )
}

/// Queries both engines in parallel. Engines whose CLI is missing are skipped and reported
/// as failed queries, which keeps the Compose protection closed for them. Volumes are only
/// listed when `with_volumes` is set.
fn query_engine_runtime(
    path: Option<&OsStr>,
    missing: &[ContainerEngine],
    with_volumes: bool,
) -> Vec<EngineRuntime> {
    std::thread::scope(|scope| {
        [ContainerEngine::Docker, ContainerEngine::Podman]
            .map(|engine| {
                let query = scope.spawn(move || {
                    if missing.contains(&engine) {
                        return (None, None);
                    }
                    (
                        query_engine_containers(engine, path).ok(),
                        with_volumes
                            .then(|| list_compose_volumes(engine, path).ok())
                            .flatten(),
                    )
                });
                (engine, query)
            })
            .into_iter()
            .map(|(engine, query)| {
                let (containers, volumes) = query.join().unwrap_or((None, None));
                EngineRuntime {
                    engine,
                    containers,
                    volumes,
                }
            })
            .collect()
    })
}

/// Identities of the volumes the user confirmed for this engine and Compose folder.
fn confirmed_identities(
    confirmations: &[config::ComposeDataConfirmation],
    engine: ContainerEngine,
    directory: &Path,
) -> Vec<String> {
    confirmations
        .iter()
        .filter(|confirmation| {
            confirmation.engine == engine.program()
                && same_folder(&confirmation.directory, directory)
        })
        .flat_map(|confirmation| confirmation.volumes.iter().cloned())
        .collect()
}

fn compose_name_fingerprint(project: &ContainerProject) -> u64 {
    let mut hasher = DefaultHasher::new();
    for file in project
        .compose_file
        .iter()
        .chain(&project.compose_overrides)
        .cloned()
        .chain(std::iter::once(project.directory.join(".env")))
    {
        file.hash(&mut hasher);
        fs::metadata(&file)
            .and_then(|metadata| metadata.modified())
            .ok()
            .hash(&mut hasher);
    }
    std::env::var_os("COMPOSE_PROJECT_NAME").hash(&mut hasher);
    hasher.finish()
}

/// Asks the Compose provider for each environment's project name, reusing names whose
/// inputs did not change. Falls back to an estimate that only serves to find conflicts.
fn resolve_compose_names(
    projects: &[ContainerProject],
    cache: &ComposeNames,
    engines: &[EngineDiagnosis],
    path: Option<&OsStr>,
) -> ComposeNames {
    projects
        .iter()
        .filter(|project| project.compose_file.is_some())
        .map(|project| {
            let fingerprint = compose_name_fingerprint(project);
            let cached = cache
                .get(&project.directory)
                .filter(|(cached, name)| {
                    *cached == fingerprint && matches!(name, ComposeName::Resolved(_))
                })
                .map(|(_, name)| name.clone());
            let name = cached.unwrap_or_else(|| compose_name(engines, project, path));
            (project.directory.clone(), (fingerprint, name))
        })
        .collect()
}

/// The engine chosen in "Iniciar com" survives the periodic refresh while it stays usable;
/// otherwise the first usable engine takes its place.
fn keep_selected_engine(selected: ContainerEngine, engines: &[EngineDiagnosis]) -> ContainerEngine {
    let usable = |diagnosis: &&EngineDiagnosis| {
        diagnosis.state == EngineState::Ready && diagnosis.compose_available
    };
    if engines
        .iter()
        .filter(usable)
        .any(|diagnosis| diagnosis.engine == selected)
    {
        return selected;
    }
    engines
        .iter()
        .find(usable)
        .map_or(selected, |diagnosis| diagnosis.engine)
}

fn engine_of(command: &ContainerCommand) -> ContainerEngine {
    match command.program {
        "podman" => ContainerEngine::Podman,
        _ => ContainerEngine::Docker,
    }
}

/// "Pasta: <full path>" and "Motor: Docker|Podman" of a confirmation, read from the command
/// that will run, never from the screen around it.
fn confirmation_location(command: &ContainerCommand) -> Vec<String> {
    let mut lines = Vec::new();
    if !command.working_directory.as_os_str().is_empty() {
        lines.push(format!(
            "Pasta: {}",
            display_path(&command.working_directory)
        ));
    }
    lines.push(format!("Motor: {}", engine_of(command)));
    lines
}

enum BlockedPanelAction {
    Copy(String),
    ConfirmVolumes,
    CheckAgain,
    StopOther,
}

/// Identifies the Compose notice of an environment, so other screens can open it.
fn compose_notice_id(directory: &Path) -> egui::Id {
    egui::Id::unique(("compose-notice", directory))
}

/// Why Compose actions are blocked: one sentence first, the steps under "Como resolver" and
/// names, folders and volumes under "Detalhes técnicos".
fn blocked_panel(
    ui: &mut egui::Ui,
    directory: &Path,
    blocked: &BlockedAction,
    can_check: bool,
    can_stop_other: bool,
) -> Option<BlockedPanelAction> {
    let mut action = None;
    let sentence = format!("{} Iniciar e parar estão bloqueados.", blocked.summary);
    // Nothing to change in the file when the environment could not be verified: check again.
    let unverifiable = blocked.snippet.is_none() && !blocked.can_confirm_volumes;
    let mut notice = notice::Notice::new(compose_notice_id(directory), &sentence);
    if unverifiable {
        notice = notice.action("Verificar de novo", can_check);
    }
    let mut resolve = |ui: &mut egui::Ui| {
        for (index, step) in blocked.steps.iter().enumerate() {
            ui.label(RichText::new(format!("{}. {step}", index + 1)).size(12.0));
        }
        if let Some(snippet) = &blocked.snippet {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(snippet).monospace());
                if ui.small_button("Copiar configuração sugerida").clicked() {
                    ui.ctx().copy_text(snippet.clone());
                    action = Some(BlockedPanelAction::Copy(snippet.clone()));
                }
            });
        }
        if blocked.can_confirm_volumes && ui.button("Estes dados são deste projeto").clicked() {
            action = Some(BlockedPanelAction::ConfirmVolumes);
        }
        if can_stop_other {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Os containers do outro projeto estão rodando. Você pode pará-los daqui, sem remover volumes.")
                    .size(12.0),
            );
            if ui.button("Parar containers do outro projeto").clicked() {
                action = Some(BlockedPanelAction::StopOther);
            }
        }
    };
    let mut details = |ui: &mut egui::Ui| {
        ui.label(RichText::new(&blocked.title).strong().size(12.0));
        notice::detail_line(ui, &blocked.explanation);
    };
    let check = notice.show(
        ui,
        notice::NoticeParts {
            resolve: Some(&mut resolve),
            details: Some(&mut details),
        },
    );
    if check {
        Some(BlockedPanelAction::CheckAgain)
    } else {
        action
    }
}

/// Identifies a project group in Containers, so links can open it.
fn container_group_id(root: &Path) -> egui::Id {
    egui::Id::unique(("container-group", root))
}

/// Identifies the "Outras ações" part of an environment, so the card can open it.
fn environment_more_id(directory: &Path) -> egui::Id {
    egui::Id::unique(("environment-more", directory))
}

/// "web", "web e db", "web, db e cache".
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [name] => name.clone(),
        [rest @ .., last] => format!("{} e {last}", rest.join(", ")),
    }
}

/// What the confirmation of a stop says will happen, and what to tell afterwards.
fn stop_summary(scope: &StopScope) -> String {
    let mut text = match scope.will_stop.as_slice() {
        [] => String::new(),
        [name] => format!("{name} foi parado."),
        names => format!("{} foram parados.", join_names(names)),
    };
    let keeps = scope
        .keeps_running
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    match keeps.as_slice() {
        [] => {}
        [name] => text.push_str(&format!(" {name} continua rodando.")),
        names => text.push_str(&format!(" {} continuam rodando.", join_names(names))),
    }
    text
}

/// What the Containers page asks for after drawing a frame.
/// Engines to offer, the project and its start command per engine.
type EngineStartAsk = (
    Vec<ContainerEngine>,
    String,
    Vec<(ContainerEngine, ContainerCommand)>,
    egui::Id,
);

#[derive(Default)]
struct PageRequests {
    command: Option<ContainerCommand>,
    /// "Iniciar" of an environment whose engine is stopped: the engines to offer, the
    /// project and its start command per engine (T026).
    engine_start: Option<EngineStartAsk>,
    snippet: Option<String>,
    volumes: Option<VolumeConfirmation>,
    check_again: bool,
}

/// An engine in the vocabulary of the projects (T038.03): Rodando, Parado (installed and
/// can be turned on), Não encontrado, or Com problema, with the sentence that explains it.
pub(super) fn engine_summary(
    diagnosis: &EngineDiagnosis,
) -> (&'static str, Color32, Option<String>) {
    let reason = engine_message(diagnosis).map(|message| message.sentence);
    match diagnosis.state {
        EngineState::Ready if diagnosis.compose_available => ("Rodando", theme::SUCCESS, None),
        EngineState::Missing => ("Não encontrado", theme::MUTED, reason),
        // Ambiente is about the computer, not a project: the short sentence of the spec.
        _ if diagnosis.start.is_some() => (
            "Parado",
            theme::MUTED,
            Some(format!("O {} está parado.", diagnosis.engine)),
        ),
        _ => ("Com problema", theme::WARNING, reason),
    }
}

fn environment_state_text(state: EnvironmentState, paused: usize) -> (String, Color32) {
    let (mut text, color) = match state {
        EnvironmentState::Problem => ("Com problema".to_owned(), theme::DANGER),
        EnvironmentState::Running { active, total } => {
            (format!("{active} de {total} rodando"), theme::SUCCESS)
        }
        EnvironmentState::Stopped => ("Parado".to_owned(), theme::MUTED),
        EnvironmentState::ImageOnly => ("Imagem para construir".to_owned(), theme::MUTED),
    };
    match paused {
        0 => {}
        1 => text.push_str(" · 1 pausado"),
        paused => text.push_str(&format!(" · {paused} pausados")),
    }
    (text, color)
}

fn service_state_color(state: ServiceState) -> Color32 {
    match state {
        ServiceState::Running => theme::SUCCESS,
        ServiceState::Restarting | ServiceState::Paused => theme::WARNING,
        ServiceState::Problem => theme::DANGER,
        ServiceState::Stopped | ServiceState::NotCreated => theme::MUTED,
    }
}

fn paused_note(ui: &mut egui::Ui) {
    ui.label(
        RichText::new("Pausado: este container está temporariamente suspenso.")
            .color(theme::MUTED)
            .size(12.0),
    );
}

/// Published ports only suggest an address; nothing here checks that a site answers.
fn container_addresses(ui: &mut egui::Ui, container: &RuntimeContainer) {
    let urls = container.browser_urls();
    let ports = container.other_local_ports();
    for url in &urls {
        if ui.button("Abrir site").clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        ui.label(
            RichText::new(format!(
                "Endereço provável: {}",
                url.trim_start_matches("http://")
                    .trim_start_matches("https://")
            ))
            .color(theme::MUTED)
            .size(12.0),
        );
    }
    for port in &ports {
        ui.label(
            RichText::new(format!("Porta {port} disponível neste computador"))
                .color(theme::MUTED)
                .size(12.0),
        );
    }
    if urls.is_empty() && ports.is_empty() {
        ui.label(
            RichText::new("Sem endereço para abrir")
                .color(theme::MUTED)
                .size(12.0),
        );
    }
}

/// The port shown in a service row: the one of its address, or else the first one open on
/// this computer.
fn service_port(container: &RuntimeContainer) -> Option<u16> {
    container
        .browser_urls()
        .iter()
        .find_map(|url| url.rsplit(':').next()?.trim_end_matches('/').parse().ok())
        .or_else(|| container.other_local_ports().first().copied())
}

/// One row per service, as the processes of the project page (T037.03): Serviço · Estado · Porta in
/// fixed columns, and "Abrir site" on the right when there is an address. Actions on single
/// containers stay in "Outras ações", behind the Compose checks.
fn service_row(ui: &mut egui::Ui, row: &ServiceRow) {
    let state = row.state();
    let active_container = row.container.filter(|_| state.is_active());
    let address = active_container.and_then(|container| container.browser_urls().first().cloned());
    let port = active_container.and_then(service_port);
    Frame::new()
        .fill(theme::BACKGROUND)
        .stroke(Stroke::new(1.0, theme::BORDER.gamma_multiply(0.6)))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let column = |width: f32| {
                    (
                        egui::vec2(width, 24.0),
                        Layout::left_to_right(Align::Center),
                    )
                };
                let (size, layout) = column(160.0);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_min_width(size.x);
                    ui.add(
                        egui::Label::new(RichText::new(&row.name).strong().size(theme::TEXT_BODY))
                            .truncate(),
                    );
                });
                let (size, layout) = column(130.0);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_min_width(size.x);
                    super::runtime_badge(ui, state.label(), service_state_color(state));
                });
                let (size, layout) = column(56.0);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_min_width(size.x);
                    ui.label(
                        RichText::new(port.map_or_else(|| "—".to_owned(), |port| port.to_string()))
                            .monospace()
                            .color(theme::MUTED)
                            .size(theme::TEXT_DETAIL),
                    )
                    .on_hover_text("Porta");
                });
                if row.declared.is_none() {
                    ui.label(
                        RichText::new("não está no arquivo")
                            .color(theme::MUTED)
                            .size(theme::TEXT_DETAIL),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(url) = &address
                        && ui
                            .button(format!("{ARROW_SQUARE_OUT}  Abrir site"))
                            .on_hover_text(format!(
                                "Endereço provável: {}",
                                url.trim_start_matches("http://")
                                    .trim_start_matches("https://")
                            ))
                            .clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                });
            });
            if state == ServiceState::Paused {
                paused_note(ui);
            }
        });
    ui.add_space(4.0);
}

/// `within_environment` leaves out the service, Compose name and folder, which the
/// environment details already show.
fn container_detail_lines(
    ui: &mut egui::Ui,
    container: &RuntimeContainer,
    within_environment: bool,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let id = container.id.get(..12).unwrap_or(&container.id);
    notice::detail_line(
        ui,
        &format!(
            "Container: {} · ID {id} · {}",
            container.name, container.engine
        ),
    );
    notice::detail_line(
        ui,
        &format!("Estado no motor: {}", container_summary(container)),
    );
    if !container.image.is_empty() {
        notice::detail_line(ui, &format!("Imagem: {}", container.image));
    }
    if !within_environment {
        if let Some(service) = &container.service {
            notice::detail_line(ui, &format!("Serviço: {service}"));
        }
        if let Some(project) = &container.compose_project {
            notice::detail_line(ui, &format!("Ambiente Compose: \"{project}\""));
        }
        if let Some(directory) = &container.project_directory {
            notice::detail_line(ui, &format!("Pasta: {}", display_path(directory)));
        }
    }
    if !container.ports.is_empty() {
        notice::detail_line(ui, &format!("Portas publicadas: {}", container.ports));
    }
    if let Some(running_for) = &container.running_for {
        notice::detail_line(ui, &format!("Tempo de execução: {running_for}"));
    }
}

fn environment_details(
    ui: &mut egui::Ui,
    group: &ProjectGroup,
    environment: &EnvironmentGroup,
    engine: ContainerEngine,
) {
    let project = environment.project;
    let folder = group.relative_folder(environment);
    ui.spacing_mut().item_spacing.y = 2.0;
    notice::detail_line(ui, &format!("Pasta: {}", display_path(&project.directory)));
    if !folder.is_empty() {
        notice::detail_line(ui, &format!("Subpasta do projeto: {folder}/"));
    }
    for file in project.dockerfile.iter().chain(project.compose_file.iter()) {
        notice::detail_line(
            ui,
            &format!(
                "Arquivo: {}",
                file.file_name().unwrap_or_default().to_string_lossy()
            ),
        );
    }
    for file in &project.compose_overrides {
        notice::detail_line(
            ui,
            &format!(
                "Override: {}",
                file.file_name().unwrap_or_default().to_string_lossy()
            ),
        );
    }
    match environment.name {
        Some(ComposeName::Resolved(name)) => {
            notice::detail_line(ui, &format!("Ambiente Compose: \"{name}\""));
        }
        Some(ComposeName::Estimated(name)) => notice::detail_line(
            ui,
            &format!("Ambiente Compose: \"{name}\" (estimado; o provedor Compose não respondeu)"),
        ),
        None => {}
    }
    for warning in &project.warnings {
        notice::detail_line(ui, warning);
    }
    for row in &environment.services {
        ui.add_space(6.0);
        ui.label(RichText::new(&row.name).strong().size(12.0));
        match row.declared {
            Some(service) => {
                if let Some(image) = &service.image {
                    notice::detail_line(ui, &format!("Imagem declarada: {image}"));
                }
                if service.builds_image {
                    notice::detail_line(ui, "Imagem construída a partir do projeto");
                }
                if !service.ports.is_empty() {
                    notice::detail_line(
                        ui,
                        &format!("Portas declaradas: {}", service.ports.join(", ")),
                    );
                }
                if !service.profiles.is_empty() {
                    notice::detail_line(
                        ui,
                        &format!("Perfil opcional: {}", service.profiles.join(", ")),
                    );
                }
            }
            None => notice::detail_line(
                ui,
                "Não está no arquivo atual; pode ter sobrado de uma versão anterior do ambiente.",
            ),
        }
        match row.container {
            Some(container) => container_detail_lines(ui, container, true),
            None => notice::detail_line(
                ui,
                "Ainda não criado: o motor não tem um container para este serviço. Ele é criado quando o ambiente é iniciado.",
            ),
        }
    }
    let commands = project.proposed_commands(engine);
    if !commands.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new("Comandos").strong().size(12.0));
        for command in commands {
            notice::detail_line(ui, command.label);
            ui.label(RichText::new(command.display()).monospace().size(11.0));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContainerRefresh {
    /// Compose scan of every catalogued project, engine diagnosis and container list.
    Full,
    /// Only `ps`, cheap enough to keep project cards current.
    RuntimeOnly,
}

impl ContainerState {
    /// A confirmation, a command or a queued command of containers is open or running
    /// (T069: an environment waits before its next Compose project).
    pub(super) fn busy(&self) -> bool {
        self.confirmation.is_some()
            || self.volume_confirmation.is_some()
            // The session outlives its command (logs and result stay): only a running one.
            || self
                .execution
                .as_ref()
                .is_some_and(|session| session.execution.is_some())
            || !self.queue.is_empty()
            || self.stop_all.is_some()
            || self.start_check.is_some()
    }

    /// A check of the engines and files is running (Ambiente shows it, T037.05).
    pub(super) fn checking(&self) -> bool {
        self.pending.is_some()
    }
}

/// What "Iniciar" of a project's row can do for its containers (T038.02).
pub(super) enum CardStart {
    /// Start the environments, one after the other: a monorepo can keep its frontend in a
    /// Compose file of its own (T067).
    Run(Vec<ContainerCommand>),
    /// Turn the engine on first, then start (T026).
    StartEngine {
        choices: Vec<ContainerEngine>,
        context: String,
        resume: Vec<(ContainerEngine, ContainerCommand)>,
    },
    /// A Compose protection blocks the start: the sentence says why.
    Blocked(&'static str),
    /// Not one clear environment: the project's page shows each one with its own Iniciar.
    Elsewhere,
}

/// `up --detach` returns as soon as the containers are started, so a service that falls
/// seconds later (its database was still starting) is only seen by reading them again. One
/// more `up` starts just the fallen ones: the running ones are left as they are (T067).
struct StartCheck {
    commands: Vec<ContainerCommand>,
    due: std::time::Instant,
    reading: bool,
    retried: bool,
}

/// How long after a start the containers are read again.
const START_CHECK_DELAY: Duration = Duration::from_secs(12);

/// The exit code in a status such as "Exited (1) 6 seconds ago".
fn exit_code(status: &str) -> Option<i64> {
    let rest = status.trim().strip_prefix("Exited (")?;
    rest.split(')').next()?.trim().parse().ok()
}

/// One environment of a project's "Parar": how O que roda names it, its stop and what the
/// stop reaches (T068).
#[derive(Debug, Clone)]
pub(super) struct CardStop {
    pub label: String,
    pub command: ContainerCommand,
    pub scope: StopScope,
}

/// "Parar" of a project with more than one environment up, waiting for confirmation.
pub(super) struct StopAll {
    project: String,
    stops: Vec<CardStop>,
}

/// A container command waiting for the one running (T067, T068).
#[derive(Debug, Clone, PartialEq)]
struct Queued {
    command: ContainerCommand,
    /// A start tried again is not tried a third time.
    retried: bool,
    /// What to tell when it finishes, like the summary of a stop.
    done_message: Option<String>,
}

impl Queued {
    fn new(command: ContainerCommand) -> Self {
        Self {
            command,
            retried: false,
            done_message: None,
        }
    }
}

/// Puts commands in line behind the running one, once each: a second click on the same
/// Iniciar does not run it twice. Tells whether anything was added.
fn queue_commands(
    queue: &mut std::collections::VecDeque<Queued>,
    current: Option<&ContainerCommand>,
    items: impl IntoIterator<Item = Queued>,
) -> bool {
    let mut added = false;
    for item in items {
        let known = current == Some(&item.command)
            || queue.iter().any(|queued| queued.command == item.command);
        if !known {
            queue.push_back(item);
            added = true;
        }
    }
    added
}

/// A Docker error that trying again does not fix, in plain words (T067).
fn failure_hint<'a>(mut lines: impl Iterator<Item = &'a str>) -> Option<&'static str> {
    lines.find_map(|line| {
        let line = line.to_ascii_lowercase();
        if line.contains("all predefined address pools have been fully subnetted") {
            Some(
                "O Docker ficou sem endereços para criar a rede deste ambiente: há redes demais de outros projetos. Veja os logs em O que roda para entender a falha.",
            )
        } else if line.contains("port is already allocated")
            || line.contains("only one usage of each socket address")
            || (line.contains("bind") && line.contains("address already in use"))
        {
            Some("Uma porta deste ambiente já está em uso por outro programa ou container.")
        } else {
            None
        }
    })
}

/// The technical next step of a hint, shown only in the logs: removing networks is the
/// person's decision, never run by the app.
fn failure_technical(hint: &str) -> Option<&'static str> {
    hint.starts_with("O Docker ficou sem endereços").then_some(
        "As redes que nenhum container usa podem ser removidas com `docker network prune`. Confira antes com `docker network ls`.",
    )
}

/// What is told when services fall again after the second start (T067).
fn fallen_sentence(fallen: &[String]) -> String {
    let verb = if fallen.len() > 1 { "pararam" } else { "parou" };
    format!(
        "{} {verb} com erro depois de iniciar. Veja os logs em O que roda.",
        join_names(fallen)
    )
}

/// Whether an action asks before it runs: a start does not (T067).
fn needs_confirmation(action: ContainerAction) -> bool {
    action.changes_environment() && action != ContainerAction::Start
}

/// Pages that show container state and how often they refresh it.
fn container_refresh_schedule(page: Page) -> Option<(Duration, ContainerRefresh)> {
    match page {
        // The project page opens with a full check (T038.01); then a light one.
        Page::Projects | Page::Project => {
            Some((Duration::from_secs(30), ContainerRefresh::RuntimeOnly))
        }
        // Ambiente shows whether each engine is available (T037.05).
        Page::Environment => Some((Duration::from_secs(30), ContainerRefresh::Full)),
        Page::Help | Page::Settings => None,
    }
}

/// An engine installed from a terminal after launch is only on the registry PATH, so a full
/// check re-reads it while an engine is missing. Re-reading spawns PowerShell, so it is
/// skipped otherwise.
fn rereads_registry_path(scope: ContainerRefresh, engines: &[EngineDiagnosis]) -> bool {
    scope == ContainerRefresh::Full
        && engines
            .iter()
            .any(|engine| engine.state == EngineState::Missing)
}

/// Podman leaves `Status` empty, so it is only shown when the engine provides it.
fn container_summary(container: &RuntimeContainer) -> String {
    let mut summary = format!("{} · {}", container.engine, container.state);
    if !container.status.is_empty() {
        summary.push_str(" · ");
        summary.push_str(&container.status);
    }
    summary
}

/// First layer of an engine that is not ready to use.
#[derive(Debug, PartialEq, Eq)]
struct EngineMessage {
    sentence: String,
    action: Option<&'static str>,
    resolve: &'static str,
    /// Shown above the preparation steps.
    hint: Option<&'static str>,
}

/// `None` when the engine and Compose are ready. The diagnosis only knows whether the CLI ran
/// and whether `info` answered, so a failed `info` is not called "stopped": a missing
/// permission or a wrong connection fail the same way.
fn engine_message(diagnosis: &EngineDiagnosis) -> Option<EngineMessage> {
    let engine = diagnosis.engine;
    let check = Some("Verificar de novo");
    let (sentence, action, resolve, hint) = match diagnosis.state {
        EngineState::Ready if diagnosis.compose_available => return None,
        EngineState::Ready => (
            format!("O {engine} está pronto, mas o Compose não foi confirmado."),
            check,
            "Como resolver",
            None,
        ),
        EngineState::Missing => (
            format!("Não foi possível encontrar o {engine} neste computador."),
            None,
            "Como instalar",
            None,
        ),
        EngineState::Unavailable if diagnosis.start.is_some() => (
            stopped_sentence(engine),
            Some("Iniciar"),
            "Como resolver",
            None,
        ),
        EngineState::Unavailable => (
            format!("O {engine} foi encontrado, mas não foi possível acessá-lo."),
            check,
            "Como resolver",
            Some("Ele pode estar parado. Siga os passos e clique em Verificar de novo."),
        ),
        EngineState::TimedOut => (
            format!("O {engine} demorou para responder."),
            check,
            "Como resolver",
            None,
        ),
        EngineState::QueryFailed => (
            format!("O {engine} respondeu com erro."),
            check,
            "Como resolver",
            None,
        ),
    };
    Some(EngineMessage {
        sentence,
        action,
        resolve,
        hint,
    })
}

/// What the diagnosis found, for "Detalhes técnicos".
fn engine_status(state: EngineState) -> &'static str {
    match state {
        EngineState::Ready => "Motor disponível",
        EngineState::Missing => "CLI não encontrada no PATH",
        EngineState::Unavailable => "CLI encontrada; a consulta de informações do motor falhou",
        EngineState::TimedOut => "Consulta excedeu o tempo limite",
        EngineState::QueryFailed => "A CLI não respondeu corretamente",
    }
}

fn compose_status(diagnosis: &EngineDiagnosis) -> &'static str {
    if diagnosis.compose_available {
        "Compose disponível"
    } else if diagnosis.state == EngineState::Ready {
        "Compose não confirmado; verifique o plugin ou provedor"
    } else {
        "Compose será verificado quando o motor estiver ativo"
    }
}

/// Numbered preparation steps for an engine. Commands are only copied for the user to run.
/// Returns the command copied in this frame.
fn engine_guidance_panel(ui: &mut egui::Ui, guidance: &EngineGuidance) -> Option<&'static str> {
    let mut copied = None;
    for (index, step) in guidance.steps.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("{}.", index + 1))
                    .color(theme::MUTED)
                    .size(11.0),
            );
            match step.link {
                Some(link) => {
                    ui.hyperlink_to(RichText::new(step.text).size(11.0), link);
                }
                None => {
                    ui.label(RichText::new(step.text).size(11.0));
                }
            }
        });
        if let Some(command) = step.command {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(18.0);
                ui.label(RichText::new(command).monospace().size(11.0));
                if ui.small_button("Copiar").clicked() {
                    ui.ctx().copy_text(command.to_owned());
                    copied = Some(command);
                }
            });
        }
    }
    ui.add_space(4.0);
    for note in &guidance.notes {
        ui.label(RichText::new(*note).color(theme::MUTED).size(10.5));
    }
    copied
}

pub(super) struct ContainerState {
    projects: Vec<ContainerProject>,
    runtime_containers: Vec<RuntimeContainer>,
    last_refresh: Option<std::time::Instant>,
    pub(super) engines: Vec<EngineDiagnosis>,
    host: Option<ContainerHostFacts>,
    engine_runtime: Vec<EngineRuntime>,
    compose_names: ComposeNames,
    /// Built from `compose_names` and the engine state whenever either changes, so screens
    /// read classifications instead of recomputing them on every frame.
    compose_catalog: Vec<ComposeEnvironment>,
    compose_safety: HashMap<(ContainerEngine, PathBuf), ComposeSafety>,
    volume_confirmation: Option<VolumeConfirmation>,
    pending: Option<Receiver<ContainerSnapshot>>,
    selected_engine: ContainerEngine,
    confirmation: Option<ContainerCommand>,
    execution: Option<ContainerSession>,
    /// The other environments of a project that one Iniciar starts, run one after the
    /// other, and the starts asked while a command was running (T067). A start tried
    /// again is marked, so it is not tried a third time.
    queue: std::collections::VecDeque<Queued>,
    /// "Parar" of every environment of a project, waiting for confirmation (T068).
    stop_all: Option<StopAll>,
    /// After a start, the containers are read again a few seconds later (T067).
    start_check: Option<StartCheck>,
    /// Folders of the environments whose Iniciar failed even after trying again; cleared
    /// when a command in that folder succeeds (T067).
    failed_starts: Vec<PathBuf>,
    error: Option<String>,
    /// Text of "Buscar projeto ou serviço" in Containers.
    filter: String,
    /// Turning on a stopped engine after the person confirms (T026).
    engine_start: EngineStartState,
    /// After a container action, the quick read of the containers comes first and the full
    /// one (projects, engines, Compose names) right after it (O-3, T055).
    full_after_runtime: bool,
    /// Engines whose last read failed while they were up; told once when it starts (T055).
    unread_engines: Vec<ContainerEngine>,
}

impl Default for ContainerState {
    fn default() -> Self {
        Self {
            projects: vec![],
            runtime_containers: vec![],
            last_refresh: None,
            engines: vec![],
            host: None,
            engine_runtime: vec![],
            compose_names: HashMap::new(),
            compose_catalog: vec![],
            compose_safety: HashMap::new(),
            volume_confirmation: None,
            pending: None,
            selected_engine: ContainerEngine::Docker,
            confirmation: None,
            execution: None,
            queue: std::collections::VecDeque::new(),
            stop_all: None,
            failed_starts: Vec::new(),
            start_check: None,
            error: None,
            filter: String::new(),
            engine_start: EngineStartState::default(),
            full_after_runtime: false,
            unread_engines: vec![],
        }
    }
}

impl LocalCodePilot {
    fn confirmed_volumes(&self, engine: ContainerEngine, directory: &Path) -> Vec<String> {
        confirmed_identities(
            &self.workspace_state.compose_data_confirmations,
            engine,
            directory,
        )
    }

    /// Classifies every catalogued environment on both engines. Runs when a snapshot arrives
    /// or a confirmation changes, not on every frame.
    fn recompute_compose_safety(&mut self) {
        let catalog = self
            .container_state
            .compose_names
            .iter()
            .map(|(directory, (_, name))| ComposeEnvironment {
                directory: directory.clone(),
                name: name.clone(),
            })
            .collect::<Vec<_>>();
        let mut safety = HashMap::new();
        for runtime in &self.container_state.engine_runtime {
            for environment in &catalog {
                let classified = classify_environment(
                    environment,
                    &catalog,
                    runtime.engine,
                    runtime.containers.as_deref(),
                    runtime.volumes.as_deref(),
                    &self.confirmed_volumes(runtime.engine, &environment.directory),
                );
                safety.insert((runtime.engine, environment.directory.clone()), classified);
            }
        }
        self.container_state.compose_catalog = catalog;
        self.container_state.compose_safety = safety;
    }

    fn compose_environment_safety(
        &self,
        directory: &Path,
        engine: ContainerEngine,
    ) -> ComposeSafety {
        self.container_state
            .compose_safety
            .get(&(engine, directory.to_path_buf()))
            .or_else(|| {
                self.container_state
                    .compose_safety
                    .iter()
                    .find(|((cached, folder), _)| {
                        *cached == engine && same_folder(folder, directory)
                    })
                    .map(|(_, safety)| safety)
            })
            .cloned()
            .unwrap_or_else(|| ComposeSafety::Unverifiable {
                reason: "A verificação deste ambiente ainda não terminou.".into(),
            })
    }

    fn container_action_guard(
        &self,
        action: ContainerAction,
        container: &RuntimeContainer,
    ) -> Result<(), BlockedAction> {
        if !matches!(
            action,
            ContainerAction::StartExisting
                | ContainerAction::StopExisting
                | ContainerAction::RestartExisting
        ) {
            return Ok(());
        }
        let environment_safety = container
            .project_directory
            .as_deref()
            .filter(|folder| {
                self.container_state
                    .compose_catalog
                    .iter()
                    .any(|environment| same_folder(&environment.directory, folder))
            })
            .map(|folder| self.compose_environment_safety(folder, container.engine));
        guard_container_action(
            action,
            container,
            &self.container_state.runtime_containers,
            &self.container_state.compose_catalog,
            environment_safety.as_ref(),
        )
    }

    /// Fresh verification run on the worker thread right before a command that changes a
    /// Compose environment or one of its containers. `None` for read-only commands.
    fn container_precheck(&self, command: &ContainerCommand) -> Option<Precheck> {
        let engine = engine_of(command);
        let path = self.environment_path.clone();
        let catalog = self.container_state.compose_catalog.clone();
        match command.action {
            ContainerAction::Start | ContainerAction::Stop | ContainerAction::Rebuild => {
                let action = command.action;
                let Some(project) = self
                    .container_state
                    .projects
                    .iter()
                    .find(|project| same_folder(&project.directory, &command.working_directory))
                    .cloned()
                else {
                    return Some(Box::new(|| {
                        Err("O ambiente Compose não foi encontrado; verifique novamente.".into())
                    }));
                };
                let confirmed = self.confirmed_volumes(engine, &project.directory);
                Some(Box::new(move || {
                    verify_compose_action(
                        action,
                        engine,
                        &project,
                        &catalog,
                        &confirmed,
                        path.as_deref(),
                    )
                    .map_err(|blocked| format!("{}. {}", blocked.title, blocked.explanation))
                }))
            }
            ContainerAction::StopOtherProject => {
                let command = command.clone();
                let previous = self.container_state.runtime_containers.clone();
                Some(Box::new(move || {
                    let current =
                        query_engine_containers(engine, path.as_deref()).map_err(|error| {
                            format!("Não foi possível consultar os containers: {error}")
                        })?;
                    recheck_other_project_stop(&command, &previous, &current)
                }))
            }
            ContainerAction::StartExisting
            | ContainerAction::StopExisting
            | ContainerAction::RestartExisting => {
                let action = command.action;
                let id = command.args.last()?.clone();
                let confirmations = self.workspace_state.compose_data_confirmations.clone();
                Some(Box::new(move || {
                    let containers =
                        query_engine_containers(engine, path.as_deref()).map_err(|error| {
                            format!("Não foi possível consultar os containers: {error}")
                        })?;
                    let container = containers
                        .iter()
                        .find(|container| container.id == id)
                        .ok_or("O container não existe mais.")?;
                    let environment = container.project_directory.as_deref().and_then(|folder| {
                        catalog
                            .iter()
                            .find(|environment| same_folder(&environment.directory, folder))
                    });
                    let safety = environment.map(|environment| {
                        let volumes = list_compose_volumes(engine, path.as_deref()).ok();
                        let confirmed =
                            confirmed_identities(&confirmations, engine, &environment.directory);
                        classify_environment(
                            environment,
                            &catalog,
                            engine,
                            Some(&containers),
                            volumes.as_deref(),
                            &confirmed,
                        )
                    });
                    guard_container_action(
                        action,
                        container,
                        &containers,
                        &catalog,
                        safety.as_ref(),
                    )
                    .map_err(|blocked| format!("{}. {}", blocked.title, blocked.explanation))
                }))
            }
            _ => None,
        }
    }

    pub(super) fn volume_confirmation_dialog(&mut self, ctx: &egui::Context) {
        let Some(request) = &self.container_state.volume_confirmation else {
            return;
        };
        // The same confirmation as before, now with the shared component: focus on
        // "Cancelar", Tab kept inside, Esc cancels (T036). Nothing is recorded before
        // "Confirmar que são deste projeto".
        let choice = components::Confirmation {
            id: "compose-volume",
            title: "Confirmar dados do ambiente",
            consequence: "Ao iniciar, o ambiente vai usar esses dados. Confirme só se eles foram criados por este projeto.",
            confirm: "Confirmar que são deste projeto",
            destructive: false,
        }
        .show(ctx, |ui| {
            ui.label(format!(
                "Confirme que estes volumes do {} pertencem ao ambiente em {}:",
                request.engine,
                display_path(&request.directory)
            ));
            for volume in &request.volumes {
                ui.label(RichText::new(&volume.name).monospace());
            }
        });
        let confirm = choice == Some(components::Choice::Confirm);
        if choice == Some(components::Choice::Cancel) {
            self.container_state.volume_confirmation = None;
        }
        if confirm && let Some(request) = self.container_state.volume_confirmation.take() {
            let engine = request.engine.program().to_owned();
            // Name and creation time: a volume recreated later under the same name is new data.
            let identities = request
                .volumes
                .iter()
                .filter_map(ComposeVolume::identity)
                .collect::<Vec<_>>();
            let confirmations = &mut self.workspace_state.compose_data_confirmations;
            match confirmations.iter_mut().find(|confirmation| {
                confirmation.engine == engine
                    && same_folder(&confirmation.directory, &request.directory)
            }) {
                Some(existing) => {
                    for identity in identities {
                        if !existing.volumes.contains(&identity) {
                            existing.volumes.push(identity);
                        }
                    }
                }
                None => confirmations.push(config::ComposeDataConfirmation {
                    engine,
                    directory: request.directory,
                    volumes: identities,
                }),
            }
            self.workspace_dirty = true;
            self.recompute_compose_safety();
            self.notify("Dados confirmados para este ambiente");
            self.refresh_containers(ctx.clone());
        }
    }

    /// Folders of the environments whose last Iniciar failed (T067).
    pub(super) fn failed_container_starts(&self) -> &[PathBuf] {
        &self.container_state.failed_starts
    }

    fn mark_start_failed(&mut self, folder: &Path) {
        if !self
            .container_state
            .failed_starts
            .iter()
            .any(|known| same_folder(known, folder))
        {
            self.container_state
                .failed_starts
                .push(folder.to_path_buf());
        }
    }

    /// The containers the last check saw.
    pub(super) fn runtime_containers(&self) -> &[RuntimeContainer] {
        &self.container_state.runtime_containers
    }

    pub(super) fn project_container_status(&self, project: &Path) -> (bool, Option<String>) {
        let running = self
            .container_state
            .runtime_containers
            .iter()
            .filter(|container| {
                container.state.eq_ignore_ascii_case("running") && container.belongs_to(project)
            });
        let mut found = false;
        let mut url = None;
        for container in running {
            found = true;
            if url.is_none() {
                url = container.browser_urls().into_iter().next();
            }
        }
        (found, url)
    }

    /// Whether a Compose service of a listed project ran at the last container check. Closing
    /// the app leaves those running.
    pub(super) fn compose_containers_running(&self) -> bool {
        self.container_state
            .runtime_containers
            .iter()
            .any(|container| {
                container.compose_project.is_some()
                    && container.state.eq_ignore_ascii_case("running")
                    && self
                        .projects
                        .iter()
                        .any(|project| container.belongs_to(&project.path))
            })
    }

    pub(super) fn database_container_running(&self, project: &Path, host: &str) -> Option<bool> {
        self.container_state
            .runtime_containers
            .iter()
            .find(|container| container.belongs_to(project) && container.answers_to_host(host))
            .map(|container| container.state.eq_ignore_ascii_case("running"))
    }
    /// Whether a check runs and whether a container command runs.
    pub(super) fn container_activity(&self) -> (bool, bool) {
        (
            self.container_state.pending.is_some(),
            self.container_state
                .execution
                .as_ref()
                .is_some_and(|session| session.execution.is_some()),
        )
    }

    pub(super) fn clear_container_filter(&mut self) {
        self.container_state.filter.clear();
    }

    /// The engine's state words, with "Iniciando" while it is turned on and confirmed (O-8).
    pub(super) fn engine_status(
        &self,
        diagnosis: &EngineDiagnosis,
    ) -> (&'static str, Color32, Option<String>) {
        if self.engine_starting(diagnosis.engine) {
            (
                "Iniciando",
                theme::MUTED,
                Some(progress_sentence(diagnosis.engine)),
            )
        } else {
            engine_summary(diagnosis)
        }
    }

    /// Whether an engine is being turned on, and whether any start is under way.
    pub(super) fn engine_starting(&self, engine: ContainerEngine) -> bool {
        self.container_state.engine_start.starting(engine)
    }

    pub(super) fn engine_start_busy(&self) -> bool {
        self.container_state.engine_start.busy()
    }

    /// Containers no project of the list owns, or whose origin was not confirmed (T038.03).
    pub(super) fn loose_containers(&self) -> Vec<RuntimeContainer> {
        let catalog = self
            .projects
            .iter()
            .map(|project| (project.name.as_str(), project.path.as_path()))
            .collect::<Vec<_>>();
        let names = self.compose_name_map();
        group_containers(
            &catalog,
            &self.container_state.projects,
            &names,
            &self.container_state.runtime_containers,
        )
        .others
        .into_iter()
        .cloned()
        .collect()
    }

    /// "Ver logs" of a container: reads its output, changes nothing.
    pub(super) fn show_container_logs(&mut self, container: &RuntimeContainer) {
        if let Some(command) = container.command(ContainerAction::LogsExisting) {
            self.start_container_execution(command);
        }
    }

    /// The containers of a project seen by the last check, for the search (T038.03).
    pub(super) fn project_containers(&self, project: &Path) -> Vec<&RuntimeContainer> {
        self.container_state
            .runtime_containers
            .iter()
            .filter(|container| container.belongs_to(project))
            .collect()
    }

    /// An engine that is installed but not running: its containers are not in the search.
    pub(super) fn engine_not_running(&self) -> Option<ContainerEngine> {
        self.container_state
            .engines
            .iter()
            .find(|diagnosis| !matches!(engine_summary(diagnosis).0, "Rodando" | "Não encontrado"))
            .map(|diagnosis| diagnosis.engine)
    }

    pub(super) fn container_refresh_pending(&self) -> bool {
        self.container_state.pending.is_some()
    }
    /// Containers live in Containers; Processes only says how many are up and leads there.
    fn show_compose_notice(&mut self, ctx: &egui::Context, folder: &Path) {
        let directory = self
            .container_state
            .projects
            .iter()
            .find(|project| same_folder(&project.directory, folder))
            .map_or_else(|| folder.to_path_buf(), |project| project.directory.clone());
        notice::open_resolve(ctx, compose_notice_id(&directory));
        // The project the Compose folder belongs to (`wp-blog`, not its `docker/`), chosen
        // the same way Containers groups it.
        let root = self
            .projects
            .iter()
            .map(|project| &project.path)
            .filter(|path| path_is_within(&directory, path))
            .max_by_key(|path| path.components().count())
            .cloned()
            .unwrap_or(directory);
        notice::open(ctx, container_group_id(&root));
        // A search typed earlier could hide the notice.
        self.container_state.filter.clear();
        // The notice is on the project's page, in O que roda (T038.04).
        self.show_project_page(root);
    }

    pub(super) fn refresh_containers(&mut self, ctx: egui::Context) {
        self.start_container_refresh(ctx, ContainerRefresh::Full);
    }

    /// After Parar, Iniciar and the like: the state of the containers first, so the card shows
    /// what the engine says in seconds, then the full read. The card only changes with a real
    /// read, never because the command returned (O-3, T055).
    /// See [`StartCheck`].
    fn check_started_containers(&mut self, ctx: &egui::Context) {
        let Some(check) = &mut self.container_state.start_check else {
            return;
        };
        if !check.reading {
            if std::time::Instant::now() < check.due {
                ctx.request_repaint_after(Duration::from_secs(1));
                return;
            }
            if self.container_state.pending.is_some() {
                return;
            }
            check.reading = true;
            self.refresh_after_container_action(ctx.clone());
            return;
        }
        if self.container_state.pending.is_some()
            || !self.container_state.queue.is_empty()
            || self
                .container_state
                .execution
                .as_ref()
                .is_some_and(|session| session.execution.is_some())
        {
            return;
        }
        let Some(check) = self.container_state.start_check.take() else {
            return;
        };
        let mut fallen = Vec::new();
        let mut fallen_in = Vec::new();
        let mut again = Vec::new();
        for command in &check.commands {
            let names = self
                .with_environment(&command.working_directory, |_, environment| {
                    environment
                        .services
                        .iter()
                        .filter_map(|service| {
                            service.container.map(|container| (service, container))
                        })
                        .filter(|(_, container)| {
                            container.state.eq_ignore_ascii_case("exited")
                                && exit_code(&container.status).is_some_and(|code| code != 0)
                        })
                        .map(|(service, _)| service.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !names.is_empty() {
                // Only the services that fell are started again (with what they depend on).
                let mut retry = command.clone();
                retry.args.extend(names.iter().cloned());
                fallen.extend(names);
                fallen_in.push(command.working_directory.clone());
                again.push(retry);
            }
        }
        if fallen.is_empty() {
            return;
        }
        if check.retried {
            for folder in &fallen_in {
                self.mark_start_failed(folder);
            }
            self.notify(fallen_sentence(&fallen));
            return;
        }
        let mut again = again.into_iter();
        let Some(first) = again.next() else {
            return;
        };
        self.container_state
            .queue
            .extend(again.map(|command| Queued {
                retried: true,
                ..Queued::new(command)
            }));
        self.start_container_execution(first);
        if let Some(session) = &mut self.container_state.execution {
            session.retried = true;
            session.logs.push_front(format!(
                "[LocalCodePilot] Tentando iniciar novamente os serviços que pararam: {}.",
                join_names(&fallen)
            ));
        }
    }

    fn refresh_after_container_action(&mut self, ctx: egui::Context) {
        self.container_state.full_after_runtime = true;
        self.start_container_refresh(ctx, ContainerRefresh::RuntimeOnly);
    }

    fn start_container_refresh(&mut self, ctx: egui::Context, scope: ContainerRefresh) {
        self.container_state.last_refresh = Some(std::time::Instant::now());
        let directories = self
            .projects
            .iter()
            .map(|project| project.path.clone())
            .collect::<Vec<_>>();
        let path = self.environment_path.clone();
        let reread_path = rereads_registry_path(scope, &self.container_state.engines);
        let name_cache = self.container_state.compose_names.clone();
        let known_missing = self
            .container_state
            .engines
            .iter()
            .filter(|engine| engine.state == EngineState::Missing)
            .map(|engine| engine.engine)
            .collect::<Vec<_>>();
        let (sender, receiver) = mpsc::channel();
        self.container_state.pending = Some(receiver);
        self.container_state.error = None;
        std::thread::spawn(move || {
            let refreshed_path = reread_path
                .then(|| refreshed_environment_path().ok())
                .flatten();
            let path = refreshed_path.clone().or(path);
            let mut missing = known_missing;
            let (projects, engines, compose_names) = match scope {
                ContainerRefresh::Full => {
                    let mut seen = HashSet::new();
                    let projects: Vec<ContainerProject> = directories
                        .iter()
                        .flat_map(|directory| {
                            localcodepilot_runtime::containers::detect_container_projects(directory)
                        })
                        .filter(|project| seen.insert(project.directory.clone()))
                        .collect();
                    let engines = localcodepilot_platform::containers::inspect_container_engines(
                        path.as_deref(),
                    );
                    let host = localcodepilot_platform::containers::inspect_container_host(
                        path.as_deref(),
                    );
                    let names =
                        resolve_compose_names(&projects, &name_cache, &engines, path.as_deref());
                    missing = engines
                        .iter()
                        .filter(|engine| engine.state == EngineState::Missing)
                        .map(|engine| engine.engine)
                        .collect();
                    (Some(projects), Some((engines, host)), Some(names))
                }
                ContainerRefresh::RuntimeOnly => (None, None, None),
            };
            let volumes_refreshed = scope == ContainerRefresh::Full;
            let runtime = query_engine_runtime(path.as_deref(), &missing, volumes_refreshed);
            let _ = sender.send(ContainerSnapshot {
                projects,
                engines,
                runtime,
                volumes_refreshed,
                compose_names,
                refreshed_path,
            });
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_containers(&mut self, ctx: &egui::Context) {
        self.check_started_containers(ctx);
        if let Some((interval, scope)) = container_refresh_schedule(self.page) {
            ctx.request_repaint_after(interval);
            if self.container_state.pending.is_none()
                && self
                    .container_state
                    .last_refresh
                    .is_none_or(|last| last.elapsed() >= interval)
            {
                self.start_container_refresh(ctx.clone(), scope);
            }
        }
        // O-8: an engine just turned on is checked again every few seconds until it answers.
        if self.container_state.engine_start.verifying.is_some() {
            ctx.request_repaint_after(engine_start_ui::VERIFY_INTERVAL);
            if self.container_state.pending.is_none()
                && self.engine_verification_due(std::time::Instant::now())
            {
                if let Some(verifying) = &mut self.container_state.engine_start.verifying {
                    verifying.next_check = None;
                }
                self.start_container_refresh(ctx.clone(), ContainerRefresh::Full);
            }
        }
        if let Some(receiver) = &self.container_state.pending {
            match receiver.try_recv() {
                Ok(ContainerSnapshot {
                    projects,
                    engines,
                    mut runtime,
                    volumes_refreshed,
                    compose_names,
                    refreshed_path,
                }) => {
                    // A failed read of a running engine is not "nothing runs": its last
                    // confirmed containers stay, and the failure is told (T055, CA-6).
                    let engines_up = engines
                        .as_ref()
                        .map(|(engines, _)| engines.as_slice())
                        .unwrap_or(&self.container_state.engines)
                        .iter()
                        .filter(|diagnosis| diagnosis.state == EngineState::Ready)
                        .map(|diagnosis| diagnosis.engine)
                        .collect::<Vec<_>>();
                    let (containers, unread) = confirmed_containers(
                        &self.container_state.runtime_containers,
                        &runtime,
                        &engines_up,
                    );
                    if !volumes_refreshed {
                        for current in &mut runtime {
                            current.volumes = self
                                .container_state
                                .engine_runtime
                                .iter()
                                .find(|previous| previous.engine == current.engine)
                                .and_then(|previous| previous.volumes.clone());
                        }
                    }
                    self.container_state.engine_runtime = runtime;
                    if let Some(compose_names) = compose_names {
                        self.container_state.compose_names = compose_names;
                    }
                    self.recompute_compose_safety();
                    if refreshed_path.is_some() {
                        self.environment_path = refreshed_path;
                    }
                    let stopped = self
                        .container_state
                        .runtime_containers
                        .iter()
                        .filter(|old| old.state.eq_ignore_ascii_case("running"))
                        .filter_map(|old| {
                            containers
                                .iter()
                                .find(|new| new.engine == old.engine && new.id == old.id)
                                .filter(|new| !new.state.eq_ignore_ascii_case("running"))
                                .map(|new| new.name.clone())
                        })
                        .collect::<Vec<_>>();
                    let engines_checked = engines.is_some();
                    if let Some((engines, host)) = engines {
                        self.container_state.selected_engine =
                            keep_selected_engine(self.container_state.selected_engine, &engines);
                        self.container_state.engines = engines;
                        self.container_state.host = Some(host);
                    }
                    if let Some(projects) = projects {
                        self.container_state.projects = projects;
                    }
                    self.container_state.runtime_containers = containers;
                    self.container_state.pending = None;
                    if !unread.is_empty() && unread != self.container_state.unread_engines {
                        self.notify(unread_containers_message(&unread));
                    }
                    self.container_state.unread_engines = unread;
                    // The quick read after an action is in: the full one follows. A full read
                    // that arrived meanwhile already covers it.
                    if std::mem::take(&mut self.container_state.full_after_runtime)
                        && !engines_checked
                    {
                        self.start_container_refresh(ctx.clone(), ContainerRefresh::Full);
                    }
                    if engines_checked {
                        self.settle_engine_verification(std::time::Instant::now());
                    }
                    self.resume_after_engine_start();
                    if !self
                        .container_state
                        .execution
                        .as_ref()
                        .is_some_and(|session| {
                            // A stop the person asked for is told once, not per container.
                            matches!(
                                session.command.action,
                                ContainerAction::Stop
                                    | ContainerAction::StopExisting
                                    | ContainerAction::RestartExisting
                            )
                        })
                    {
                        for name in stopped {
                            self.notify(format!("Container {name} não está mais em execução"));
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.container_state.pending = None;
                    self.container_state.error =
                        Some("O diagnóstico foi interrompido. Verifique novamente.".into());
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        let Some(session) = &mut self.container_state.execution else {
            return;
        };
        let mut refresh_after_action = false;
        let mut finished = None;
        let mut retry = None;
        let mut next = false;
        let mut cancelled = false;
        let mut started = None;
        let mut succeeded_in = None;
        let mut failed_in = None;
        let retried_start = session.retried;
        loop {
            let event = session
                .execution
                .as_ref()
                .map(|execution| execution.events.try_recv());
            match event {
                Some(Ok(ContainerExecutionEvent::Output(line))) => {
                    let line = if line.len() > 4_096 {
                        format!(
                            "{}… [linha truncada]",
                            line.chars().take(4_096).collect::<String>()
                        )
                    } else {
                        line
                    };
                    session.logs.push_back(line);
                    if session.logs.len() > 1_000 {
                        session.logs.pop_front();
                    }
                }
                Some(Ok(ContainerExecutionEvent::Finished(outcome))) => {
                    refresh_after_action = session.command.action.changes_environment();
                    let failed_start = session.command.action == ContainerAction::Start
                        && matches!(
                            outcome,
                            ContainerExecutionOutcome::Failed(_)
                                | ContainerExecutionOutcome::TimedOut
                        );
                    if session.command.action == ContainerAction::Start
                        && matches!(outcome, ContainerExecutionOutcome::Succeeded)
                    {
                        started = Some(session.command.clone());
                    }
                    // A cause that trying again does not fix is told instead (T067).
                    let hint = if matches!(
                        outcome,
                        ContainerExecutionOutcome::Succeeded | ContainerExecutionOutcome::Cancelled
                    ) {
                        None
                    } else {
                        failure_hint(session.logs.iter().map(String::as_str))
                    };
                    if let Some(hint) = hint {
                        session.logs.push_back(format!("[LocalCodePilot] {hint}"));
                        if let Some(technical) = failure_technical(hint) {
                            session
                                .logs
                                .push_back(format!("[LocalCodePilot] {technical}"));
                        }
                    }
                    if matches!(outcome, ContainerExecutionOutcome::Succeeded) {
                        succeeded_in = Some(session.command.working_directory.clone());
                    }
                    if failed_start && !session.retried && hint.is_none() {
                        retry = Some(session.command.clone());
                    } else {
                        if failed_start {
                            failed_in = Some(session.command.working_directory.clone());
                        }
                        cancelled = matches!(outcome, ContainerExecutionOutcome::Cancelled);
                        next = !cancelled;
                    }
                    finished = Some(match &outcome {
                        ContainerExecutionOutcome::Succeeded => session.done_message.clone(),
                        _ if hint.is_some() => {
                            hint.map(|hint| format!("{}: {hint}", session.command.label))
                        }
                        _ => Some(format!(
                            "{}: não foi concluído. Veja o resultado em O que roda, na página do projeto.",
                            session.command.label
                        )),
                    });
                    session.outcome = Some(outcome);
                    session.execution = None;
                    ctx.request_repaint();
                    break;
                }
                Some(Err(TryRecvError::Disconnected)) => {
                    session.outcome = Some(ContainerExecutionOutcome::Failed(
                        "A execução foi interrompida sem resultado.".into(),
                    ));
                    session.execution = None;
                    break;
                }
                Some(Err(TryRecvError::Empty)) | None => break,
            }
        }
        if session.execution.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(command) = started.filter(|_| retry.is_none()) {
            let due = std::time::Instant::now() + START_CHECK_DELAY;
            match &mut self.container_state.start_check {
                // The environments of one Iniciar are checked together, after the last.
                Some(check) if !check.reading => {
                    if !check.commands.contains(&command) {
                        check.commands.push(command);
                    }
                    check.due = due;
                    check.retried &= retried_start;
                }
                _ => {
                    self.container_state.start_check = Some(StartCheck {
                        commands: vec![command],
                        due,
                        reading: false,
                        retried: retried_start,
                    });
                }
            }
            ctx.request_repaint_after(START_CHECK_DELAY);
        }
        if let Some(folder) = succeeded_in {
            self.container_state
                .failed_starts
                .retain(|known| !same_folder(known, &folder));
        }
        if let Some(folder) = failed_in {
            self.mark_start_failed(&folder);
        }
        if cancelled {
            // Cancelar stops what was waiting in line too.
            self.container_state.queue.clear();
        }
        if let Some(command) = retry {
            // The first failure is not told: Compose often brings up what was missing on the
            // second try (a dependency that was still starting).
            finished = None;
            self.start_container_execution(command);
            if let Some(session) = &mut self.container_state.execution {
                session.retried = true;
                session.logs.push_front(
                    "[LocalCodePilot] Nem todos os containers ficaram de pé; tentando de novo."
                        .into(),
                );
            }
        } else if next && let Some(item) = self.container_state.queue.pop_front() {
            self.run_queued(item);
        }
        if refresh_after_action {
            self.refresh_after_container_action(ctx.clone());
        }
        // Outside Containers the result panel is not visible, so failures are told here too.
        if let Some(message) = finished.flatten().filter(|message| {
            !message.ends_with("Veja o resultado em O que roda, na página do projeto.")
                || self.page != Page::Project
        }) {
            self.notify(message);
        }
    }

    fn start_container_execution(&mut self, command: ContainerCommand) {
        let display = command.display();
        let execution = match self.container_precheck(&command) {
            Some(precheck) => {
                localcodepilot_platform::containers::execute_container_command_checked(
                    command.clone(),
                    self.environment_path.as_deref(),
                    precheck,
                )
            }
            None => localcodepilot_platform::containers::execute_container_command(
                command.clone(),
                self.environment_path.as_deref(),
            ),
        };
        let mut logs = std::collections::VecDeque::new();
        logs.push_back(format!("$ {display}"));
        self.container_state.execution = Some(match execution {
            Ok(execution) => ContainerSession {
                command,
                execution: Some(execution),
                logs,
                outcome: None,
                shown: false,
                done_message: None,
                retried: false,
            },
            Err(error) => ContainerSession {
                command,
                execution: None,
                logs,
                outcome: Some(ContainerExecutionOutcome::Failed(error)),
                shown: false,
                done_message: None,
                retried: false,
            },
        });
    }

    fn engine_readiness(&self, engine: ContainerEngine) -> (bool, bool) {
        self.container_state
            .engines
            .iter()
            .find(|diagnosis| diagnosis.engine == engine)
            .map_or((false, false), |diagnosis| {
                (
                    diagnosis.state == EngineState::Ready,
                    diagnosis.compose_available,
                )
            })
    }

    /// One line with the state of each engine; the notice of an engine that is not ready
    /// opens on its own when the app would use it, and on request otherwise.
    pub(super) fn engine_overview(&mut self, ui: &mut egui::Ui, busy: bool) {
        let selected = self.container_state.selected_engine;
        let usable = |diagnosis: &EngineDiagnosis| {
            diagnosis.state == EngineState::Ready && diagnosis.compose_available
        };
        let none_usable = !self.container_state.engines.iter().any(usable);
        let mut shown = Vec::new();
        ui.horizontal_wrapped(|ui| {
            for diagnosis in &self.container_state.engines {
                // The same words as Ambiente (T038.04): Rodando, Parado, Não encontrado,
                // Com problema; the notice below says why.
                let (status, color, _) = self.engine_status(diagnosis);
                ui.label(RichText::new(format!("{}:", diagnosis.engine)).strong());
                ui.label(RichText::new(status).color(color));
                if engine_message(diagnosis).is_some()
                    && (diagnosis.engine == selected
                        || none_usable
                        || notice::disclosure(
                            ui,
                            egui::Id::unique(("engine-notice-open", diagnosis.engine.to_string())),
                            &format!("Aviso do {}", diagnosis.engine),
                            false,
                        ))
                {
                    shown.push(diagnosis.engine);
                }
                ui.add_space(12.0);
            }
        });
        let mut copied = None;
        let mut check_engines = false;
        let mut start_engine = None;
        for diagnosis in &self.container_state.engines {
            if !shown.contains(&diagnosis.engine) {
                continue;
            }
            if self.container_state.engine_start.starting(diagnosis.engine) {
                ui.add_space(4.0);
                progress_line(ui, diagnosis.engine);
                continue;
            }
            let Some(mut message) = engine_message(diagnosis) else {
                continue;
            };
            let failure = self
                .container_state
                .engine_start
                .failure
                .as_ref()
                .filter(|failure| failure.engine == diagnosis.engine)
                .cloned();
            if let Some(failure) = &failure {
                message.sentence = failure.sentence.clone();
            }
            let guidance = self
                .container_state
                .host
                .as_ref()
                .and_then(|host| engine_guidance(diagnosis, host));
            ui.add_space(4.0);
            let mut notice = notice::Notice::new(
                egui::Id::unique(("engine-notice", diagnosis.engine.to_string())),
                &message.sentence,
            )
            .resolve_label(message.resolve);
            if let Some(action) = message.action {
                // Turning the engine on does not clash with the read-only check that keeps running
                // while the engine is stopped: only a container command or another start waits.
                let enabled = if diagnosis.start.is_some() {
                    self.container_state.execution.is_none()
                        && !self.container_state.engine_start.busy()
                } else {
                    !busy
                };
                notice = notice.action(action, enabled);
            }
            let mut resolve = |ui: &mut egui::Ui| {
                if let Some(hint) = message.hint {
                    ui.label(RichText::new(hint).size(12.0));
                }
                if let Some(guidance) = &guidance
                    && let Some(command) = engine_guidance_panel(ui, guidance)
                {
                    copied = Some(command);
                }
            };
            let mut details = |ui: &mut egui::Ui| {
                notice::detail_line(ui, engine_status(diagnosis.state));
                if diagnosis.state != EngineState::Missing {
                    notice::detail_line(ui, compose_status(diagnosis));
                }
                if let Some(start) = &diagnosis.start {
                    for command in start.commands() {
                        notice::detail_line(ui, &format!("Partida prevista: {command}"));
                    }
                }
                if let Some(error) = &diagnosis.failure {
                    for line in technical_lines(std::slice::from_ref(error)) {
                        notice::detail_line(ui, &line);
                    }
                }
                for line in failure.iter().flat_map(|failure| &failure.technical) {
                    notice::detail_line(ui, line);
                }
            };
            if failure.is_some() {
                notice = notice.live();
            }
            let shown = notice.show_response(
                ui,
                notice::NoticeParts {
                    resolve: if guidance.is_some() {
                        Some(&mut resolve)
                    } else {
                        None
                    },
                    details: Some(&mut details),
                },
            );
            if shown.action {
                if diagnosis.start.is_some() {
                    start_engine = Some((diagnosis.engine, shown.action_id));
                } else {
                    check_engines = true;
                }
            }
        }
        if check_engines {
            self.refresh_containers(ui.ctx().clone());
        }
        // Containers turns on only the engine: no project is started from here.
        if let Some((engine, origin)) = start_engine {
            self.request_engine_start(vec![engine], None, vec![], origin);
        }
        if let Some(command) = copied {
            self.notify(format!("Comando copiado: {command}"));
        }
        // With a single usable engine there is nothing to choose.
        if self
            .container_state
            .engines
            .iter()
            .filter(|diagnosis| usable(diagnosis))
            .count()
            > 1
        {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Iniciar com:");
                ui.selectable_value(
                    &mut self.container_state.selected_engine,
                    ContainerEngine::Docker,
                    "Docker",
                );
                ui.selectable_value(
                    &mut self.container_state.selected_engine,
                    ContainerEngine::Podman,
                    "Podman",
                );
            });
        }
    }

    pub(super) fn compose_name_map(&self) -> HashMap<PathBuf, ComposeName> {
        self.container_state
            .compose_names
            .iter()
            .map(|(folder, (_, name))| (folder.clone(), name.clone()))
            .collect()
    }

    /// Runs `f` on the environment created from `directory`, grouped as Containers shows it.
    fn with_environment<R>(
        &self,
        directory: &Path,
        f: impl FnOnce(&ProjectGroup, &EnvironmentGroup) -> R,
    ) -> Option<R> {
        let catalog = self
            .projects
            .iter()
            .map(|project| (project.name.as_str(), project.path.as_path()))
            .collect::<Vec<_>>();
        let names = self.compose_name_map();
        let overview = group_containers(
            &catalog,
            &self.container_state.projects,
            &names,
            &self.container_state.runtime_containers,
        );
        let (group, environment) = overview.projects.iter().find_map(|group| {
            group
                .environments
                .iter()
                .find(|environment| same_folder(&environment.project.directory, directory))
                .map(|environment| (group, environment))
        })?;
        Some(f(group, environment))
    }

    /// What a confirmation acts on: the project (and folder) of a Compose command, or the
    /// container of a per-container command.
    fn confirmation_target(&self, command: &ContainerCommand) -> Option<String> {
        if command.action == ContainerAction::StopOtherProject {
            let folder = self
                .other_project_containers(command)
                .first()?
                .project_directory
                .clone()?;
            return Some(format!("Outro projeto: {}", display_path(&folder)));
        }
        if matches!(
            command.action,
            ContainerAction::StartExisting
                | ContainerAction::StopExisting
                | ContainerAction::RestartExisting
                | ContainerAction::LogsExisting
        ) {
            let id = command.args.last()?;
            let container = self
                .container_state
                .runtime_containers
                .iter()
                .find(|container| &container.id == id)?;
            return Some(match &container.service {
                Some(service) => format!("Container: {service} ({})", container.name),
                None => format!("Container: {}", container.name),
            });
        }
        self.with_environment(&command.working_directory, |group, environment| match group
            .relative_folder(environment)
        {
            folder if folder.is_empty() => format!("Projeto: {}", group.name),
            folder => format!("Projeto: {} · pasta {folder}/", group.name),
        })
    }

    /// The containers a "Parar containers do outro projeto" command lists, as last queried.
    fn other_project_containers(&self, command: &ContainerCommand) -> Vec<&RuntimeContainer> {
        command
            .args
            .iter()
            .skip(1)
            .filter_map(|id| {
                self.container_state
                    .runtime_containers
                    .iter()
                    .find(|container| &container.id == id)
            })
            .collect()
    }

    /// Environments found in the catalogued projects, for other screens.
    pub(super) fn container_state_projects(&self) -> &[ContainerProject] {
        &self.container_state.projects
    }

    /// Asks to confirm a container command, wherever it was requested.
    /// A start runs at once: it removes nothing, and the Compose protection is checked again
    /// when it runs. Anything else that changes the environment asks first (T067).
    pub(super) fn confirm_container_command(&mut self, command: ContainerCommand) {
        if needs_confirmation(command.action) {
            self.container_state.confirmation = Some(command);
        } else {
            self.start_container_execution(command);
        }
    }

    fn run_queued(&mut self, item: Queued) {
        self.start_container_execution(item.command);
        if let Some(session) = &mut self.container_state.execution {
            session.retried = item.retried;
            session.done_message = item.done_message;
        }
    }

    /// Runs commands one after the other (T067, T068). While another container command
    /// runs, they wait for it in line instead of replacing it. Tells whether they wait.
    fn run_container_commands(&mut self, items: Vec<Queued>) -> bool {
        let current = self
            .container_state
            .execution
            .as_ref()
            .filter(|session| session.execution.is_some())
            .map(|session| session.command.clone());
        let running = current.is_some();
        let mut items = items.into_iter();
        if !running {
            let Some(first) = items.next() else {
                return false;
            };
            self.run_queued(first);
        }
        let waiting = queue_commands(&mut self.container_state.queue, current.as_ref(), items);
        running && waiting
    }

    /// Starts every environment of a project, one after the other (T067). A start runs at
    /// once: it removes nothing, and the Compose protection is checked again when it runs.
    pub(super) fn start_container_commands(&mut self, commands: Vec<ContainerCommand>) {
        debug_assert!(
            commands
                .iter()
                .all(|command| !needs_confirmation(command.action))
        );
        if self.run_container_commands(commands.into_iter().map(Queued::new).collect()) {
            self.notify(
                "Os containers deste projeto vão iniciar quando o comando em andamento terminar.",
            );
        }
    }

    /// What stopping the environment reaches. The reach was tested with Docker Compose as the
    /// provider, so Podman with another provider cannot be stated.
    fn environment_stop_scope(
        &self,
        environment: &EnvironmentGroup,
        engine: ContainerEngine,
    ) -> Option<StopScope> {
        if engine == ContainerEngine::Podman
            && self
                .container_state
                .host
                .as_ref()
                .and_then(|host| host.podman_uses_docker_compose)
                != Some(true)
        {
            return None;
        }
        environment.stop_scope(engine)
    }

    /// The stops a project card can confirm on its own: every environment up, each on one
    /// engine, allowed by the Compose checks, and at least one service reached (T068).
    pub(super) fn card_container_stop(&self, root: &Path) -> Option<Vec<CardStop>> {
        let catalog = self.container_catalog();
        let names = self.compose_name_map();
        let overview = self.container_overview(&catalog, &names);
        self.card_container_stop_in(&overview, root)
    }

    /// The projects as the container grouping takes them.
    pub(super) fn container_catalog(&self) -> Vec<(&str, &Path)> {
        self.projects
            .iter()
            .map(|project| (project.name.as_str(), project.path.as_path()))
            .collect()
    }

    /// The containers grouped by project and environment. Grouping looks at every project,
    /// so a list builds it once and passes it to each row (T064).
    pub(super) fn container_overview<'a>(
        &'a self,
        catalog: &[(&'a str, &'a Path)],
        names: &'a HashMap<PathBuf, ComposeName>,
    ) -> ContainerOverview<'a> {
        group_containers(
            catalog,
            &self.container_state.projects,
            names,
            &self.container_state.runtime_containers,
        )
    }

    pub(super) fn card_container_stop_in(
        &self,
        overview: &ContainerOverview,
        root: &Path,
    ) -> Option<Vec<CardStop>> {
        let group = overview
            .projects
            .iter()
            .find(|group| same_folder(group.root, root))?;
        let mut stops = Vec::new();
        for environment in group
            .environments
            .iter()
            .filter(|environment| !environment.engines_in_use().is_empty())
        {
            // Anything that cannot be stated sends the person to choose in O que roda.
            let [engine] = environment.engines_in_use()[..] else {
                return None;
            };
            let scope = self.environment_stop_scope(environment, engine)?;
            let (ready, compose) = self.engine_readiness(engine);
            let directory = &environment.project.directory;
            let safety = self.compose_environment_safety(directory, engine);
            if !ready
                || !compose
                || guard_environment_action(ContainerAction::Stop, &safety, directory).is_err()
            {
                return None;
            }
            if scope.will_stop.is_empty() {
                // Nothing this stop reaches, but something that would keep running unseen.
                if !scope.keeps_running.is_empty() {
                    return None;
                }
                continue;
            }
            let command = environment
                .project
                .proposed_commands(engine)
                .into_iter()
                .find(|command| command.action == ContainerAction::Stop)?;
            let folder = group.relative_folder(environment);
            stops.push(CardStop {
                label: if folder.is_empty() {
                    "Pasta do projeto".to_owned()
                } else {
                    format!("{folder}/")
                },
                command,
                scope,
            });
        }
        (!stops.is_empty()).then_some(stops)
    }

    /// "Parar" of a project's row or page: one environment opens the usual confirmation;
    /// several open one confirmation for all of them (T068).
    pub(super) fn request_card_stop(&mut self, project: String, mut stops: Vec<CardStop>) {
        if stops.len() == 1 {
            let stop = stops.remove(0);
            self.confirm_container_command(stop.command);
        } else if !stops.is_empty() {
            self.container_state.stop_all = Some(StopAll { project, stops });
        }
    }

    /// The confirmation of "Parar" for every environment of a project (T068).
    pub(super) fn stop_all_confirmation(&mut self, ctx: &egui::Context) {
        let Some(stop_all) = &self.container_state.stop_all else {
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new(format!("Parar todos os ambientes de {}?", stop_all.project))
            .id(egui::Id::unique("container-stop-all-confirmation"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 48.0).clamp(240.0, 520.0));
                ui.label(format!(
                    "{} ambientes serão parados, um depois do outro. Os volumes não serão removidos.",
                    stop_all.stops.len()
                ));
                ui.label(
                    RichText::new("Esta ação altera o ambiente de containers do projeto.")
                        .color(theme::WARNING),
                );
                for stop in &stop_all.stops {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&stop.label).strong());
                    ui.label(format!(
                        "Serão parados: {}",
                        join_names(&stop.scope.will_stop)
                    ));
                    if !stop.scope.already_stopped.is_empty() {
                        ui.label(
                            RichText::new(format!(
                                "Já estão parados: {}",
                                join_names(&stop.scope.already_stopped)
                            ))
                            .color(theme::MUTED),
                        );
                    }
                    if !stop.scope.keeps_running.is_empty() {
                        let kept = stop
                            .scope
                            .keeps_running
                            .iter()
                            .map(|(name, reason)| format!("{name} ({})", reason.label()))
                            .collect::<Vec<_>>();
                        ui.label(
                            RichText::new(format!(
                                "Continuarão rodando: {}. Para parar, use Outras ações em O que roda.",
                                join_names(&kept)
                            ))
                            .color(theme::WARNING),
                        );
                    }
                }
                ui.add_space(4.0);
                if notice::disclosure(
                    ui,
                    egui::Id::unique("container-stop-all-details"),
                    "Detalhes técnicos",
                    false,
                ) {
                    for stop in &stop_all.stops {
                        notice::detail_line(ui, &format!("{}:", stop.label));
                        ui.label(RichText::new(stop.command.display()).monospace());
                        for line in confirmation_location(&stop.command) {
                            ui.add(
                                egui::Label::new(RichText::new(line).monospace().size(10.0))
                                    .wrap(),
                            );
                        }
                    }
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancelar").clicked() {
                        cancel = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Parar todos").color(Color32::WHITE).strong(),
                            )
                            .fill(theme::PRIMARY_FILL),
                        )
                        .clicked()
                    {
                        confirm = true;
                    }
                });
            });
        if cancel {
            self.container_state.stop_all = None;
        }
        if confirm && let Some(stop_all) = self.container_state.stop_all.take() {
            let items = stop_all
                .stops
                .into_iter()
                .map(|stop| Queued {
                    done_message: Some(format!("{}: {}", stop.label, stop_summary(&stop.scope))),
                    ..Queued::new(stop.command)
                })
                .collect();
            if self.run_container_commands(items) {
                self.notify(
                    "Os containers deste projeto vão parar quando o comando em andamento terminar.",
                );
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// What "Iniciar" of a project's row or page does for its containers (T038.02): the same
    /// checks as the environment's own Iniciar. One environment with a Compose file, on the
    /// engine it would use; when that engine is stopped and the plan is safe, turn it on first
    /// and then start (T026).
    pub(super) fn card_container_start(&self, root: &Path) -> CardStart {
        let catalog = self.container_catalog();
        let names = self.compose_name_map();
        let overview = self.container_overview(&catalog, &names);
        self.card_container_start_in(&overview, root, None)
    }

    /// `folders`: the distinguishing folders of the list, when the caller already has them.
    pub(super) fn card_container_start_in(
        &self,
        overview: &ContainerOverview,
        root: &Path,
        folders: Option<&HashMap<PathBuf, String>>,
    ) -> CardStart {
        let Some(group) = overview
            .projects
            .iter()
            .find(|group| same_folder(group.root, root))
        else {
            return CardStart::Elsewhere;
        };
        let mut composed: Vec<_> = group
            .environments
            .iter()
            .filter(|environment| environment.project.compose_file.is_some())
            .collect();
        if composed.len() > 1 {
            // The project's folder first, then the deeper ones (T067).
            composed.sort_by_key(|environment| environment.project.directory.components().count());
            let mut commands = Vec::new();
            for environment in composed {
                let project = environment.project;
                let engine = self.action_engine(environment);
                let Some(command) = project
                    .proposed_commands(engine)
                    .into_iter()
                    .find(|command| command.action == ContainerAction::Start)
                else {
                    continue;
                };
                let (ready, compose) = self.engine_readiness(engine);
                if !(ready && compose) {
                    return CardStart::Elsewhere;
                }
                let safety = self.compose_environment_safety(&project.directory, engine);
                if let Err(blocked) =
                    guard_environment_action(ContainerAction::Start, &safety, &project.directory)
                {
                    return CardStart::Blocked(blocked.summary);
                }
                commands.push(command);
            }
            return if commands.is_empty() {
                CardStart::Elsewhere
            } else {
                CardStart::Run(commands)
            };
        }
        let [environment] = composed[..] else {
            return CardStart::Elsewhere;
        };
        let project = environment.project;
        let engine = self.action_engine(environment);
        let Some(command) = project
            .proposed_commands(engine)
            .into_iter()
            .find(|command| command.action == ContainerAction::Start)
        else {
            return CardStart::Elsewhere;
        };
        let (ready, compose) = self.engine_readiness(engine);
        let engine_ok = ready && compose;
        let safety = self.compose_environment_safety(&project.directory, engine);
        let blocked =
            guard_environment_action(ContainerAction::Start, &safety, &project.directory).err();
        if engine_ok {
            return match blocked {
                Some(blocked) => CardStart::Blocked(blocked.summary),
                None => CardStart::Run(vec![command]),
            };
        }
        // With the engine stopped the environment cannot be verified yet; only that block
        // lets the engine be turned on (the environment is verified again before anything runs).
        let blocked_by_stopped_engine = matches!(safety, ComposeSafety::Unverifiable { .. });
        if let Some(blocked) = blocked.as_ref().filter(|_| !blocked_by_stopped_engine) {
            return CardStart::Blocked(blocked.summary);
        }
        let choices = start_choices(
            &self.container_state.engines,
            &environment.engines_in_use(),
            engine,
        );
        if choices.is_empty() || self.container_state.engine_start.busy() {
            return CardStart::Elsewhere;
        }
        let resume = choices
            .iter()
            .filter_map(|choice| {
                project
                    .proposed_commands(*choice)
                    .into_iter()
                    .find(|command| command.action == ContainerAction::Start)
                    .map(|command| (*choice, command))
            })
            .collect();
        CardStart::StartEngine {
            choices,
            // "loja (a\loja)" when another project has the same name (T039.01, CA-4).
            context: match folders
                .and_then(|folders| folders.get(group.root).cloned())
                .or_else(|| {
                    folders
                        .is_none()
                        .then(|| self.distinguishing_folders().remove(group.root))
                        .flatten()
                }) {
                Some(folder) => format!("{} ({folder})", group.name),
                None => group.name.to_owned(),
            },
            resume,
        }
    }

    /// Opens a project in Containers with the parts that need a choice: the blocked notice,
    /// or "Outras ações" of each environment that is up.
    pub(super) fn choose_containers_to_stop(&mut self, ctx: &egui::Context, root: &Path) {
        let environments = self
            .container_state
            .projects
            .iter()
            .filter(|project| path_is_within(&project.directory, root))
            .map(|project| project.directory.clone())
            .collect::<Vec<_>>();
        if let Some(blocked) = environments.iter().find(|directory| {
            [ContainerEngine::Docker, ContainerEngine::Podman]
                .into_iter()
                .any(|engine| {
                    self.container_state
                        .compose_safety
                        .get(&(engine, (*directory).clone()))
                        .is_some_and(|safety| *safety != ComposeSafety::Safe)
                })
        }) {
            let blocked = blocked.clone();
            self.show_compose_notice(ctx, &blocked);
            return;
        }
        for directory in &environments {
            notice::open(ctx, environment_more_id(directory));
        }
        notice::reveal(ctx, container_group_id(root));
        self.container_state.filter.clear();
        self.focused_project = Some(root.to_path_buf());
        // The choice is on the project's page, in O que roda (T038.04).
        self.show_project_page(root.to_path_buf());
        self.notify("Escolha em O que roda o que parar.");
    }

    /// On the project page, opens and scrolls to the project's containers, where each
    /// environment has its Iniciar with the Compose checks (T038.01).
    pub(super) fn reveal_containers_of(&mut self, ctx: &egui::Context, root: &Path) {
        notice::reveal(ctx, container_group_id(root));
        self.notify("Use Iniciar no ambiente, em O que roda.");
    }

    /// Engine an environment's actions use: the one already running it, or the selected one.
    fn action_engine(&self, environment: &EnvironmentGroup) -> ContainerEngine {
        match environment.engines_in_use().as_slice() {
            [engine] => *engine,
            _ => self.container_state.selected_engine,
        }
    }

    fn environment_safety(&self, environment: &EnvironmentGroup) -> Option<ComposeSafety> {
        environment.project.compose_file.is_some().then(|| {
            self.compose_environment_safety(
                &environment.project.directory,
                self.action_engine(environment),
            )
        })
    }

    /// Blocked groups first, then those with a problem, running and stopped.
    fn group_rank(&self, group: &ProjectGroup) -> u8 {
        let environments = &group.environments;
        if environments.iter().any(|environment| {
            self.environment_safety(environment)
                .is_some_and(|safety| safety != ComposeSafety::Safe)
        }) {
            0
        } else if environments
            .iter()
            .any(|environment| environment.state() == EnvironmentState::Problem)
        {
            1
        } else if environments
            .iter()
            .any(|environment| matches!(environment.state(), EnvironmentState::Running { .. }))
        {
            2
        } else {
            3
        }
    }

    pub(super) fn container_groups(&mut self, ui: &mut egui::Ui, checking: bool, executing: bool) {
        // The project page shows one project: nothing to search (T038.01).
        if self.page != Page::Project
            && (!self.container_state.projects.is_empty()
                || !self.container_state.runtime_containers.is_empty())
        {
            let find = components::find_shortcut(ui);
            components::search_field(
                ui,
                "containers",
                &mut self.container_state.filter,
                "Buscar projeto ou serviço",
                340.0,
                find,
            );
            ui.add_space(8.0);
        }
        let filter = self.container_state.filter.trim().to_lowercase();
        let catalog = self
            .projects
            .iter()
            .map(|project| (project.name.as_str(), project.path.as_path()))
            .collect::<Vec<_>>();
        let names = self.compose_name_map();
        let overview = group_containers(
            &catalog,
            &self.container_state.projects,
            &names,
            &self.container_state.runtime_containers,
        );
        let focus = self.focused_project.as_deref();
        let in_focus = |folder: &Path| focus.is_none_or(|focus| path_is_within(folder, focus));
        let focused_groups = overview
            .projects
            .iter()
            .filter(|group| in_focus(group.root))
            .collect::<Vec<_>>();
        let focused_others = overview
            .others
            .iter()
            .copied()
            .filter(|container| focus.is_none_or(|focus| container.belongs_to(focus)))
            .collect::<Vec<_>>();
        let mut groups = focused_groups
            .into_iter()
            .filter(|group| group.matches(&filter))
            .map(|group| (self.group_rank(group), group))
            .collect::<Vec<_>>();
        groups.sort_by_key(|(rank, group)| (*rank, group.name.to_lowercase()));
        let others = focused_others
            .iter()
            .copied()
            .filter(|container| {
                filter.is_empty()
                    || [
                        container.name.as_str(),
                        container.image.as_str(),
                        container.service.as_deref().unwrap_or_default(),
                    ]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&filter))
            })
            .collect::<Vec<_>>();

        let nothing_found = overview.projects.iter().all(|group| !in_focus(group.root))
            && focused_others.is_empty();
        if nothing_found {
            if !checking {
                ui.label(if self.focused_project.is_some() {
                    "Nenhum arquivo Compose, Dockerfile ou container encontrado neste projeto."
                } else {
                    "Nenhum Dockerfile, Containerfile, manifesto Compose ou container encontrado."
                });
            }
        } else if groups.is_empty() && others.is_empty() {
            ui.label(
                RichText::new("Nenhum projeto ou serviço encontrado. Tente outro termo.")
                    .color(theme::MUTED),
            );
        }

        let mut requests = PageRequests::default();
        for (rank, group) in &groups {
            self.project_group(
                ui,
                group,
                *rank,
                !filter.is_empty(),
                checking,
                executing,
                &mut requests,
            );
            ui.add_space(10.0);
        }
        if !others.is_empty() {
            self.other_containers(ui, &others, !filter.is_empty(), executing, &mut requests);
        }

        if let Some(command) = requests.command {
            self.container_state.queue.clear();
            self.confirm_container_command(command);
        }
        if requests.check_again {
            self.refresh_containers(ui.ctx().clone());
        }
        if let Some((choices, project, resume, origin)) = requests.engine_start {
            self.request_engine_start(choices, Some(project), resume, Some(origin));
        }
        if let Some(snippet) = requests.snippet {
            self.notify(format!("Trecho copiado: {snippet}"));
        }
        if requests.volumes.is_some() {
            self.container_state.volume_confirmation = requests.volumes;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn project_group(
        &self,
        ui: &mut egui::Ui,
        group: &ProjectGroup,
        rank: u8,
        filtering: bool,
        checking: bool,
        executing: bool,
        requests: &mut PageRequests,
    ) {
        Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // Stopped projects start closed; the rest need attention or are in use.
                let default_open = rank < 3 || filtering || self.focused_project.is_some();
                let single = match group.environments.as_slice() {
                    [environment] => Some(environment),
                    _ => None,
                };
                let open = ui
                    .horizontal_wrapped(|ui| {
                        let open = notice::heading_disclosure(
                            ui,
                            container_group_id(group.root),
                            group.name,
                            default_open,
                        );
                        if let Some(environment) = single {
                            self.environment_header(ui, group, environment, executing, requests);
                        }
                        open
                    })
                    .inner;
                project_ui::folder_line(
                    ui,
                    group.root,
                    self.distinguishing_folders()
                        .get(group.root)
                        .map(String::as_str),
                );
                if !open {
                    return;
                }
                for environment in &group.environments {
                    if single.is_none() {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            let folder = group.relative_folder(environment);
                            ui.label(
                                RichText::new(if folder.is_empty() {
                                    "Pasta do projeto".to_owned()
                                } else {
                                    format!("{folder}/")
                                })
                                .strong(),
                            );
                            self.environment_header(ui, group, environment, executing, requests);
                        });
                    }
                    self.environment_body(ui, group, environment, checking, executing, requests);
                }
            });
    }

    /// State, the one main action and "Ver logs" of an environment.
    fn environment_header(
        &self,
        ui: &mut egui::Ui,
        group: &ProjectGroup,
        environment: &EnvironmentGroup,
        executing: bool,
        requests: &mut PageRequests,
    ) {
        // Screen readers hear "Iniciar wp-blog", not one "Iniciar" per project.
        let context = match group.relative_folder(environment) {
            folder if group.environments.len() > 1 && !folder.is_empty() => {
                format!("{} {folder}", group.name)
            }
            _ => group.name.to_owned(),
        };
        // Two projects named "web" are heard as "Iniciar web (acme\web)" (#100).
        let context = match self.distinguishing_folders().remove(group.root) {
            Some(folder) => format!("{context} ({folder})"),
            None => context,
        };
        // The group stays open after an action, even if its new state would close it.
        let mut request = |ui: &egui::Ui, command: ContainerCommand| {
            notice::open(ui.ctx(), container_group_id(group.root));
            requests.command = Some(command);
        };
        let (state, color) = environment_state_text(environment.state(), environment.paused());
        ui.label(RichText::new(state).color(color));
        // A Compose protection is told by the notice under the header, with what to do
        // (T038.04): the state stays one of the four words.
        let project = environment.project;
        let active = environment
            .services
            .iter()
            .any(|row| row.state().is_active());
        // Only optional-profile services or containers no longer in the file are up: a stop
        // of the environment would not reach them.
        let out_of_reach = active
            && self
                .environment_stop_scope(environment, self.action_engine(environment))
                .is_some_and(|scope| scope.will_stop.is_empty());
        let main = if project.compose_file.is_none() {
            ContainerAction::Build
        } else if active && !out_of_reach {
            ContainerAction::Stop
        } else {
            ContainerAction::Start
        };
        if out_of_reach {
            ui.label(
                RichText::new("O que continua rodando para em Outras ações")
                    .color(theme::MUTED)
                    .size(12.0),
            );
        }
        // Containers of one environment running on both engines get one stop per engine.
        let engines = match environment.engines_in_use() {
            engines if main == ContainerAction::Stop && engines.len() > 1 => engines,
            _ => vec![self.action_engine(environment)],
        };
        for engine in &engines {
            let Some(command) = project
                .proposed_commands(*engine)
                .into_iter()
                .find(|command| command.action == main)
            else {
                continue;
            };
            let label = match main {
                ContainerAction::Start => "Iniciar".to_owned(),
                ContainerAction::Stop if engines.len() > 1 => format!("Parar no {engine}"),
                ContainerAction::Stop => "Parar".to_owned(),
                _ => command.label.to_owned(),
            };
            let (ready, compose) = self.engine_readiness(*engine);
            let engine_ok = ready && (project.compose_file.is_none() || compose);
            let safety = project
                .compose_file
                .as_ref()
                .map(|_| self.compose_environment_safety(&project.directory, *engine));
            let blocked = safety.as_ref().and_then(|safety| {
                guard_environment_action(main, safety, &project.directory).err()
            });
            // With the engine stopped, the environment cannot be verified yet. Turning the
            // engine on touches no container, and the environment is verified again before
            // anything runs, so only that block allows the offer (T026).
            let blocked_by_stopped_engine =
                !engine_ok && matches!(safety, Some(ComposeSafety::Unverifiable { .. }));
            // A stopped engine with a safe plan: "Iniciar" asks to turn it on first (T026).
            let start_choices = if !engine_ok
                && main == ContainerAction::Start
                && (blocked.is_none() || blocked_by_stopped_engine)
            {
                start_choices(
                    &self.container_state.engines,
                    &environment.engines_in_use(),
                    *engine,
                )
            } else {
                vec![]
            };
            let startable = !start_choices.is_empty() && !self.container_state.engine_start.busy();
            let button = if main == ContainerAction::Start {
                egui::Button::new(RichText::new(&label).color(Color32::WHITE).strong())
                    .fill(theme::PRIMARY_FILL)
            } else {
                egui::Button::new(&label)
            };
            let response = announced(
                ui.add_enabled(
                    !executing && ((engine_ok && blocked.is_none()) || startable),
                    button,
                ),
                egui::Role::Button,
                &format!("{label} {context}"),
            );
            if !engine_ok && startable {
                if response.clicked() {
                    let resume = start_choices
                        .iter()
                        .filter_map(|choice| {
                            project
                                .proposed_commands(*choice)
                                .into_iter()
                                .find(|command| command.action == main)
                                .map(|command| (*choice, command))
                        })
                        .collect();
                    notice::open(ui.ctx(), container_group_id(group.root));
                    requests.engine_start =
                        Some((start_choices.clone(), context.clone(), resume, response.id));
                }
            } else if let Some(blocked) = blocked {
                response.on_disabled_hover_text(format!("Bloqueado: {}", blocked.summary));
            } else if !engine_ok {
                response.on_disabled_hover_text(format!(
                    "O {engine} não está pronto. Veja o aviso no topo da página."
                ));
            } else if response
                .on_hover_text(command.action.description())
                .clicked()
            {
                request(ui, command);
            }
        }
        if project.compose_file.is_some() {
            let engine = self.action_engine(environment);
            let (ready, compose) = self.engine_readiness(engine);
            if let Some(command) = project
                .proposed_commands(engine)
                .into_iter()
                .find(|command| command.action == ContainerAction::Logs)
                && announced(
                    ui.add_enabled(
                        !executing && ready && compose,
                        egui::Button::new("Ver logs"),
                    ),
                    egui::Role::Button,
                    &format!("Ver logs {context}"),
                )
                .on_hover_text(command.action.description())
                .clicked()
            {
                request(ui, command);
            }
        }
    }

    fn environment_body(
        &self,
        ui: &mut egui::Ui,
        group: &ProjectGroup,
        environment: &EnvironmentGroup,
        checking: bool,
        executing: bool,
        requests: &mut PageRequests,
    ) {
        let project = environment.project;
        if let Some(safety) = self.environment_safety(environment)
            && safety != ComposeSafety::Safe
        {
            ui.add_space(6.0);
            let stop_other = other_project_stop(
                &safety,
                self.action_engine(environment),
                &self.container_state.runtime_containers,
                &project.directory,
            );
            match blocked_panel(
                ui,
                &project.directory,
                &explain(&safety, &project.directory),
                !checking && !executing,
                stop_other.is_some() && !executing,
            ) {
                Some(BlockedPanelAction::Copy(snippet)) => requests.snippet = Some(snippet),
                Some(BlockedPanelAction::StopOther) => requests.command = stop_other,
                Some(BlockedPanelAction::CheckAgain) => requests.check_again = true,
                Some(BlockedPanelAction::ConfirmVolumes) => {
                    if let ComposeSafety::UnconfirmedData { volumes, .. } = &safety {
                        requests.volumes = Some(VolumeConfirmation {
                            engine: self.action_engine(environment),
                            directory: project.directory.clone(),
                            volumes: volumes.clone(),
                        });
                    }
                }
                None => {}
            }
        }
        if let Some(error) = &project.error {
            ui.colored_label(theme::DANGER, error);
        }
        ui.add_space(4.0);
        for row in &environment.services {
            service_row(ui, row);
        }
        if project.compose_file.is_none() {
            ui.label(
                RichText::new("Só há um Dockerfile: dá para construir a imagem, mas não há serviços para iniciar.")
                    .color(theme::MUTED)
                    .size(12.0),
            );
        }
        let directory = &project.directory;
        let (more, details) = ui
            .horizontal_wrapped(|ui| {
                (
                    notice::disclosure(ui, environment_more_id(directory), "Outras ações", false),
                    notice::disclosure(
                        ui,
                        egui::Id::unique(("environment-details", directory)),
                        "Detalhes técnicos",
                        false,
                    ),
                )
            })
            .inner;
        if more {
            self.more_actions(ui, environment, executing, requests);
        }
        if details {
            environment_details(ui, group, environment, self.action_engine(environment));
        }
    }

    /// Checks and per-container actions that most people never need.
    fn more_actions(
        &self,
        ui: &mut egui::Ui,
        environment: &EnvironmentGroup,
        executing: bool,
        requests: &mut PageRequests,
    ) {
        let engine = self.action_engine(environment);
        let (ready, compose) = self.engine_readiness(engine);
        let checks = environment
            .project
            .proposed_commands(engine)
            .into_iter()
            .filter(|command| {
                matches!(
                    command.action,
                    ContainerAction::Validate | ContainerAction::Status
                )
            })
            .collect::<Vec<_>>();
        if !checks.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for command in checks {
                    if ui
                        .add_enabled(
                            !executing && ready && compose,
                            egui::Button::new(command.label),
                        )
                        .on_hover_text(command.action.description())
                        .clicked()
                    {
                        requests.command = Some(command);
                    }
                }
            });
        }
        // "Reconstruir" passes the same Compose protection as Iniciar (T069).
        let directory = &environment.project.directory;
        let rebuild_guard = if ready && compose {
            guard_environment_action(
                ContainerAction::Rebuild,
                &self.compose_environment_safety(directory, engine),
                directory,
            )
            .map_err(|blocked| blocked.summary.to_string())
        } else {
            Err("O motor de containers não está pronto.".to_owned())
        };
        for row in &environment.services {
            let rebuild = environment.project.rebuild_command(engine, &row.name);
            if row.container.is_none() && rebuild.is_none() {
                continue;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&row.name).strong().size(12.0));
                if let Some(container) = row.container {
                    self.container_buttons(ui, container, executing, requests);
                }
                if let Some(command) = rebuild {
                    let response = announced(
                        ui.add_enabled(
                            !executing && rebuild_guard.is_ok(),
                            egui::Button::new(command.label),
                        ),
                        egui::Role::Button,
                        &format!("{} {}", command.label, row.name),
                    );
                    match &rebuild_guard {
                        Err(reason) => {
                            response.on_disabled_hover_text(reason.as_str());
                        }
                        Ok(()) => {
                            if response
                                .on_hover_text(ContainerAction::Rebuild.description())
                                .clicked()
                            {
                                requests.command = Some(command);
                            }
                        }
                    }
                }
            });
        }
    }

    fn container_buttons(
        &self,
        ui: &mut egui::Ui,
        container: &RuntimeContainer,
        executing: bool,
        requests: &mut PageRequests,
    ) {
        for action in [
            ContainerAction::StartExisting,
            ContainerAction::StopExisting,
            ContainerAction::RestartExisting,
            ContainerAction::LogsExisting,
        ] {
            let Some(command) = container.command(action) else {
                continue;
            };
            let label = if action == ContainerAction::LogsExisting {
                "Ver logs"
            } else {
                command.label
            };
            let guard = self.container_action_guard(action, container);
            // Each row repeats the same buttons: the name says which service (T069).
            let who = container.service.as_deref().unwrap_or(&container.name);
            let response = announced(
                ui.add_enabled(!executing && guard.is_ok(), egui::Button::new(label)),
                egui::Role::Button,
                &format!("{label} {who}"),
            );
            match guard {
                Err(blocked) => {
                    response.on_disabled_hover_text(blocked.summary);
                }
                Ok(()) => {
                    if response.on_hover_text(action.description()).clicked() {
                        requests.command = Some(command);
                    }
                }
            }
        }
    }

    fn other_containers(
        &self,
        ui: &mut egui::Ui,
        others: &[&RuntimeContainer],
        filtering: bool,
        executing: bool,
        requests: &mut PageRequests,
    ) {
        Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !notice::heading_disclosure(
                    ui,
                    egui::Id::unique("other-containers"),
                    &format!("Outros containers ({})", others.len()),
                    filtering,
                ) {
                    return;
                }
                ui.label(
                    RichText::new(
                        "Containers que não são de um projeto da lista ou cuja origem não foi confirmada.",
                    )
                    .color(theme::MUTED)
                    .size(12.0),
                );
                for container in others {
                    ui.separator();
                    let state = ServiceState::of(container);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&container.name).strong());
                        ui.label(RichText::new(state.label()).color(service_state_color(state)));
                        if state.is_active() {
                            container_addresses(ui, container);
                        }
                    });
                    if state == ServiceState::Paused {
                        paused_note(ui);
                    }
                    let details = ui
                        .horizontal_wrapped(|ui| {
                            self.container_buttons(ui, container, executing, requests);
                            notice::disclosure(
                                ui,
                                egui::Id::unique((
                                    "other-container-details",
                                    container.engine.to_string(),
                                    &container.id,
                                )),
                                "Detalhes técnicos",
                                false,
                            )
                        })
                        .inner;
                    if details {
                        container_detail_lines(ui, container, false);
                    }
                }
            });
    }

    pub(super) fn container_execution_panel(&mut self, ui: &mut egui::Ui) {
        let Some(session) = &mut self.container_state.execution else {
            return;
        };
        let mut clear = false;
        let frame = Frame::new()
            .fill(theme::BACKGROUND)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(session.command.label).strong());
                    let (status, color) = match &session.outcome {
                        None => ("Em andamento", Color32::from_rgb(255, 205, 75)),
                        // Validating shows no output (T009, R1): the result says it all.
                        Some(ContainerExecutionOutcome::Succeeded)
                            if session.command.discards_output() =>
                        {
                            ("Configuração válida", theme::SUCCESS)
                        }
                        Some(ContainerExecutionOutcome::Succeeded) => ("Concluído", theme::SUCCESS),
                        Some(ContainerExecutionOutcome::Cancelled) => ("Cancelado", theme::MUTED),
                        Some(ContainerExecutionOutcome::TimedOut) => {
                            ("Tempo limite excedido", Color32::from_rgb(235, 87, 87))
                        }
                        Some(ContainerExecutionOutcome::Failed(_)) => {
                            ("Falhou", Color32::from_rgb(235, 87, 87))
                        }
                    };
                    runtime_badge(ui, status, color);
                });
                ui.label(
                    RichText::new(session.command.display())
                        .monospace()
                        .size(10.0),
                );
                ui.label(
                    RichText::new(display_path(&session.command.working_directory))
                        .color(theme::MUTED)
                        .size(10.0),
                );
                if let Some(ContainerExecutionOutcome::Failed(error)) = &session.outcome {
                    ui.colored_label(Color32::from_rgb(255, 112, 112), error);
                } else if matches!(session.outcome, Some(ContainerExecutionOutcome::TimedOut)) {
                    ui.colored_label(
                        Color32::from_rgb(255, 112, 112),
                        "A execução foi encerrada após 30 minutos.",
                    );
                }
                ui.add_space(8.0);
                if ui.button("Copiar logs").clicked() {
                    // The window stays faithful; what leaves the app is masked.
                    ui.ctx().copy_text(
                        session
                            .logs
                            .iter()
                            .map(|line| crate::secrets::mask_secrets(line))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
                egui::ScrollArea::vertical()
                    .id_salt("container-execution-output")
                    .max_height(220.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &session.logs {
                            let text = RichText::new(line).monospace().size(10.0);
                            if line.to_ascii_lowercase().contains("error")
                                || line.to_ascii_lowercase().contains("failed")
                            {
                                ui.label(text.color(Color32::from_rgb(255, 112, 112)));
                            } else {
                                ui.label(text);
                            }
                        }
                    });
                ui.add_space(8.0);
                if let Some(execution) = &session.execution {
                    let cancelling = execution.cancellation_requested();
                    if ui
                        .add_enabled(!cancelling, egui::Button::new("Cancelar execução"))
                        .clicked()
                    {
                        execution.cancel();
                    }
                    if cancelling {
                        ui.label(RichText::new("Cancelando...").color(theme::MUTED));
                    }
                } else if ui.button("Limpar resultado").clicked() {
                    clear = true;
                }
            });
        // A result appears at the top of the page; bring it into view once.
        if !session.shown {
            session.shown = true;
            frame.response.scroll_to_me(Some(Align::TOP));
        }
        if clear {
            self.container_state.execution = None;
        }
    }

    pub(super) fn container_confirmation(&mut self, ctx: &egui::Context) {
        let Some(command) = self.container_state.confirmation.clone() else {
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let scope = (command.action == ContainerAction::Stop)
            .then(|| {
                self.with_environment(&command.working_directory, |_, environment| {
                    self.environment_stop_scope(environment, engine_of(&command))
                })
                .flatten()
            })
            .flatten();
        let target = self.confirmation_target(&command);
        let other_names = self
            .other_project_containers(&command)
            .iter()
            .map(|container| container.name.clone())
            .collect::<Vec<_>>();
        let confirm_label = match scope.as_ref().map(|scope| scope.will_stop.as_slice()) {
            _ if command.action == ContainerAction::StopOtherProject => {
                "Parar containers".to_owned()
            }
            _ if command.action == ContainerAction::Rebuild => "Reconstruir".to_owned(),
            Some(names @ [_, ..]) if names.len() <= 3 => format!("Parar {}", join_names(names)),
            Some([_, ..]) => "Parar serviços".to_owned(),
            _ => "Confirmar e executar".to_owned(),
        };
        egui::Window::new("Confirmar ação de container")
            .id(egui::Id::unique("container-command-confirmation"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 48.0).clamp(240.0, 520.0));
                ui.label(RichText::new(command.label).strong().size(16.0));
                if let Some(target) = &target {
                    ui.label(RichText::new(target).strong());
                }
                // Where it runs and with which engine, from the prepared command itself, so
                // two projects with the same name cannot be confused (#100).
                for line in confirmation_location(&command) {
                    ui.add(egui::Label::new(RichText::new(line).strong()).wrap());
                }
                ui.label(command.action.description());
                if command.action.changes_environment() {
                    ui.label(
                        RichText::new("Esta ação altera o ambiente de containers do projeto.")
                            .color(theme::WARNING),
                    );
                }
                if command.action == ContainerAction::Rebuild {
                    ui.add_space(4.0);
                    ui.label(format!(
                        "Serviços incluídos nesta reconstrução: {}.",
                        join_names(ContainerProject::rebuilt_services(&command))
                    ));
                    ui.label(
                        RichText::new(
                            "Esta ação pode recriar os containers listados e baixar imagens-base. Os dados dos volumes não serão removidos.",
                        )
                        .color(theme::MUTED),
                    );
                }
                if command.action == ContainerAction::StopOtherProject {
                    ui.add_space(4.0);
                    ui.label(format!("Serão parados: {}", join_names(&other_names)));
                    ui.label(
                        RichText::new("Os containers listados serão parados. Os volumes não serão removidos.")
                            .color(theme::WARNING),
                    );
                }
                if command.action == ContainerAction::Stop {
                    ui.add_space(4.0);
                    match &scope {
                        Some(scope) => {
                            if !scope.will_stop.is_empty() {
                                ui.label(format!(
                                    "Serão parados: {}",
                                    join_names(&scope.will_stop)
                                ));
                            }
                            if !scope.already_stopped.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "Já estão parados: {}",
                                        join_names(&scope.already_stopped)
                                    ))
                                    .color(theme::MUTED),
                                );
                            }
                            if !scope.keeps_running.is_empty() {
                                let kept = scope
                                    .keeps_running
                                    .iter()
                                    .map(|(name, reason)| format!("{name} ({})", reason.label()))
                                    .collect::<Vec<_>>();
                                ui.label(
                                    RichText::new(format!(
                                        "Continuarão rodando: {}. Para parar, use Outras ações em O que roda.",
                                        join_names(&kept)
                                    ))
                                    .color(theme::WARNING),
                                );
                            }
                        }
                        None => {
                            ui.label(
                                RichText::new(
                                    "Não foi possível determinar quais containers serão parados.",
                                )
                                .color(theme::WARNING),
                            );
                        }
                    }
                }
                ui.add_space(4.0);
                if notice::disclosure(
                    ui,
                    egui::Id::unique("container-confirmation-details"),
                    "Detalhes técnicos",
                    false,
                ) {
                    notice::detail_line(ui, "Comando:");
                    ui.label(RichText::new(command.display()).monospace());
                    notice::detail_line(ui, "Pasta:");
                    ui.label(
                        RichText::new(display_path(&command.working_directory))
                            .monospace()
                            .size(10.0),
                    );
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancelar").clicked() {
                        cancel = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(&confirm_label).color(Color32::WHITE).strong(),
                            )
                            .fill(theme::PRIMARY_FILL),
                        )
                        .clicked()
                    {
                        confirm = true;
                    }
                });
            });
        if cancel {
            self.container_state.confirmation = None;
        }
        if confirm {
            self.container_state.confirmation = None;
            self.start_container_execution(command);
            if let (Some(scope), Some(session)) = (&scope, &mut self.container_state.execution) {
                session.done_message = Some(stop_summary(scope));
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_command_does_not_keep_the_containers_busy() {
        // T069: an environment waits for free containers before its next Compose stop;
        // the result panel of a finished command must not hold it forever.
        let mut state = ContainerState::default();
        assert!(!state.busy());
        state.execution = Some(ContainerSession {
            command: ContainerCommand {
                action: ContainerAction::Stop,
                label: "Parar",
                program: "docker",
                args: vec!["compose".into(), "stop".into()],
                working_directory: std::env::temp_dir().join("loja"),
            },
            execution: None,
            logs: std::collections::VecDeque::new(),
            outcome: Some(ContainerExecutionOutcome::Succeeded),
            shown: true,
            done_message: None,
            retried: false,
        });
        assert!(!state.busy());
    }

    #[test]
    fn a_start_runs_at_once_and_a_stop_asks_first() {
        assert!(!needs_confirmation(ContainerAction::Start));
        assert!(needs_confirmation(ContainerAction::Stop));
        assert!(!needs_confirmation(ContainerAction::Logs));
    }

    #[test]
    fn a_start_asked_while_another_runs_waits_in_line_once() {
        let start = |folder: &str| ContainerCommand {
            action: ContainerAction::Start,
            label: "Iniciar",
            program: "docker",
            args: vec!["compose".into(), "up".into(), "--detach".into()],
            working_directory: std::env::temp_dir().join(folder),
        };
        let mut queue = std::collections::VecDeque::new();
        let running = start("raiz");
        // Another project: both of its environments wait, in order.
        assert!(queue_commands(
            &mut queue,
            Some(&running),
            [start("outro"), start("outro-front")].map(Queued::new)
        ));
        // A second click: the running start and the queued ones are not added again.
        assert!(!queue_commands(
            &mut queue,
            Some(&running),
            [running.clone(), start("outro")].map(Queued::new)
        ));
        let folders: Vec<_> = queue
            .iter()
            .map(|item| (item.command.working_directory.clone(), item.retried))
            .collect();
        assert_eq!(
            folders,
            vec![
                (std::env::temp_dir().join("outro"), false),
                (std::env::temp_dir().join("outro-front"), false)
            ]
        );
    }

    #[test]
    fn a_docker_error_that_a_retry_does_not_fix_is_told_in_plain_words() {
        let pools = [
            " Network web_default Creating ",
            "failed to create network web_default: Error response from daemon: all predefined address pools have been fully subnetted",
        ];
        let hint = failure_hint(pools.into_iter()).unwrap();
        assert!(hint.contains("sem endereços") && !hint.contains("prune"));
        assert!(failure_technical(hint).is_some_and(|line| line.contains("docker network prune")));
        let port =
            ["Error response from daemon: Bind for 0.0.0.0:8080 failed: port is already allocated"];
        assert!(failure_hint(port.into_iter()).is_some_and(|hint| hint.contains("porta")));
        assert_eq!(failure_hint(["exec format error"].into_iter()), None);
    }

    #[test]
    fn only_a_service_that_exited_with_an_error_counts_as_fallen() {
        assert_eq!(exit_code("Exited (1) 6 seconds ago"), Some(1));
        assert_eq!(exit_code("Exited (0) 2 minutes ago"), Some(0));
        assert_eq!(exit_code("Up 3 seconds"), None);
        assert_eq!(
            fallen_sentence(&["worker".into()]),
            "worker parou com erro depois de iniciar. Veja os logs em O que roda."
        );
        assert!(fallen_sentence(&["a".into(), "b".into()]).contains("pararam com erro"));
    }

    #[test]
    fn confirmation_shows_the_folder_and_engine_of_the_command_that_will_run() {
        let directory = std::env::temp_dir()
            .join("clientes")
            .join("acme")
            .join("web");
        for (program, engine) in [("docker", "Docker"), ("podman", "Podman")] {
            let command = ContainerCommand {
                action: ContainerAction::Stop,
                label: "Parar",
                program,
                args: vec!["compose".into(), "stop".into()],
                working_directory: directory.clone(),
            };
            assert_eq!(
                confirmation_location(&command),
                [
                    format!("Pasta: {}", display_path(&directory)),
                    format!("Motor: {engine}")
                ]
            );
        }
    }

    #[test]
    fn project_cards_keep_container_state_current_with_a_light_refresh() {
        for page in [Page::Projects, Page::Project] {
            assert_eq!(
                container_refresh_schedule(page),
                Some((Duration::from_secs(30), ContainerRefresh::RuntimeOnly))
            );
        }
        assert_eq!(
            container_refresh_schedule(Page::Environment),
            Some((Duration::from_secs(30), ContainerRefresh::Full))
        );
        for page in [Page::Help, Page::Settings] {
            assert_eq!(container_refresh_schedule(page), None);
        }
    }

    #[test]
    fn the_chosen_engine_survives_the_periodic_refresh() {
        let diagnosis = |engine, state| EngineDiagnosis {
            engine,
            state,
            compose_available: true,
            start: None,
            failure: None,
        };
        let both = [
            diagnosis(ContainerEngine::Docker, EngineState::Ready),
            diagnosis(ContainerEngine::Podman, EngineState::Ready),
        ];
        assert_eq!(
            keep_selected_engine(ContainerEngine::Podman, &both),
            ContainerEngine::Podman
        );
        let podman_down = [
            diagnosis(ContainerEngine::Docker, EngineState::Ready),
            diagnosis(ContainerEngine::Podman, EngineState::Unavailable),
        ];
        assert_eq!(
            keep_selected_engine(ContainerEngine::Podman, &podman_down),
            ContainerEngine::Docker
        );
    }

    #[test]
    fn engine_messages_do_not_claim_more_than_the_diagnosis() {
        let diagnosis = |state, compose_available| EngineDiagnosis {
            engine: ContainerEngine::Docker,
            state,
            compose_available,
            start: None,
            failure: None,
        };
        assert_eq!(engine_message(&diagnosis(EngineState::Ready, true)), None);
        let missing = engine_message(&diagnosis(EngineState::Missing, false)).unwrap();
        assert_eq!(
            missing.sentence,
            "Não foi possível encontrar o Docker neste computador."
        );
        // The app does not install engines: no action, only the steps.
        assert_eq!((missing.action, missing.resolve), (None, "Como instalar"));
        let unavailable = engine_message(&diagnosis(EngineState::Unavailable, false)).unwrap();
        assert_eq!(
            unavailable.sentence,
            "O Docker foi encontrado, mas não foi possível acessá-lo."
        );
        assert_eq!(unavailable.action, Some("Verificar de novo"));
        for state in [
            EngineState::Ready,
            EngineState::Missing,
            EngineState::Unavailable,
            EngineState::TimedOut,
            EngineState::QueryFailed,
        ] {
            if let Some(message) = engine_message(&diagnosis(state, false)) {
                assert!(!message.sentence.contains("parado"), "{state:?}");
                assert!(!message.sentence.contains("CLI"), "{state:?}");
            }
        }
    }

    #[test]
    fn rereads_the_path_only_on_full_checks_with_a_missing_engine() {
        let engine = |state| EngineDiagnosis {
            engine: ContainerEngine::Docker,
            state,
            compose_available: false,
            start: None,
            failure: None,
        };
        let missing = [engine(EngineState::Ready), engine(EngineState::Missing)];
        assert!(rereads_registry_path(ContainerRefresh::Full, &missing));
        assert!(!rereads_registry_path(
            ContainerRefresh::RuntimeOnly,
            &missing
        ));
        assert!(!rereads_registry_path(
            ContainerRefresh::Full,
            &[engine(EngineState::Ready), engine(EngineState::Unavailable)]
        ));
        assert!(!rereads_registry_path(ContainerRefresh::Full, &[]));
    }

    #[test]
    fn a_failed_read_never_turns_a_running_container_into_stopped() {
        // T055, CA-6.
        let running = |engine: ContainerEngine, name: &str| RuntimeContainer {
            engine,
            id: name.into(),
            name: name.into(),
            image: "nginx".into(),
            state: "running".into(),
            status: String::new(),
            ports: String::new(),
            service: None,
            project_directory: None,
            running_for: None,
            compose_project: None,
        };
        let previous = vec![
            running(ContainerEngine::Docker, "web-1"),
            running(ContainerEngine::Podman, "db-1"),
        ];
        let read = |docker: Option<Vec<RuntimeContainer>>,
                    podman: Option<Vec<RuntimeContainer>>| {
            vec![
                EngineRuntime {
                    engine: ContainerEngine::Docker,
                    containers: docker,
                    volumes: None,
                },
                EngineRuntime {
                    engine: ContainerEngine::Podman,
                    containers: podman,
                    volumes: None,
                },
            ]
        };
        let both_up = [ContainerEngine::Docker, ContainerEngine::Podman];

        // Docker's read failed while it is up: web-1 stays as last confirmed, and it is told.
        let (shown, unread) = confirmed_containers(&previous, &read(None, Some(vec![])), &both_up);
        assert_eq!(
            shown.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["web-1"]
        );
        assert_eq!(unread, [ContainerEngine::Docker]);
        assert_eq!(
            unread_containers_message(&unread),
            "Não foi possível ler os containers do Docker. O estado mostrado é o da última leitura."
        );

        // An engine that answered with nothing running: its containers are gone (Parado).
        let (shown, unread) =
            confirmed_containers(&previous, &read(Some(vec![]), Some(vec![])), &both_up);
        assert!(shown.is_empty());
        assert!(unread.is_empty());

        // Still running after a stop that did not finish: it stays running.
        let (shown, _) = confirmed_containers(
            &previous,
            &read(
                Some(vec![running(ContainerEngine::Docker, "web-1")]),
                Some(vec![]),
            ),
            &both_up,
        );
        assert_eq!(shown[0].state, "running");

        // An engine that is not up (turned off): nothing of it is kept.
        let (shown, unread) = confirmed_containers(
            &previous,
            &read(Some(vec![]), None),
            &[ContainerEngine::Docker],
        );
        assert!(shown.is_empty());
        assert!(unread.is_empty());
    }

    #[test]
    fn container_summary_omits_an_empty_engine_status() {
        let mut container = RuntimeContainer {
            engine: ContainerEngine::Podman,
            id: "abcdef123456".into(),
            name: "blog-db-1".into(),
            image: "mariadb".into(),
            state: "running".into(),
            status: String::new(),
            ports: String::new(),
            service: None,
            project_directory: None,
            running_for: None,
            compose_project: None,
        };
        assert_eq!(container_summary(&container), "Podman · running");
        container.engine = ContainerEngine::Docker;
        container.status = "Up 2 minutes".into();
        assert_eq!(
            container_summary(&container),
            "Docker · running · Up 2 minutes"
        );
    }
    #[test]
    fn a_stopped_engine_with_a_safe_plan_offers_iniciar_with_the_approved_text() {
        use localcodepilot_core::engine_start::EngineStart;
        let stopped = EngineDiagnosis {
            engine: ContainerEngine::Docker,
            state: EngineState::Unavailable,
            compose_available: false,
            start: Some(EngineStart::DockerDesktopCli),
            failure: None,
        };
        let message = engine_message(&stopped).unwrap();
        assert_eq!(
            message.sentence,
            "O Docker está instalado, mas parado. Para iniciar este projeto, ligue o motor."
        );
        assert_eq!(message.action, Some("Iniciar"));
        // Without a safe plan the old notice stays, with no start offered.
        let unsure = EngineDiagnosis {
            start: None,
            ..stopped
        };
        assert_eq!(
            engine_message(&unsure).unwrap().action,
            Some("Verificar de novo")
        );
    }
}
