#[path = "build_steps.rs"]
mod build_steps;
#[path = "command_trust.rs"]
mod command_trust;
#[path = "command_ui.rs"]
mod command_ui;
#[path = "components.rs"]
mod components;
#[path = "connection_form_ui.rs"]
mod connection_form_ui;
#[path = "container_ui.rs"]
mod container_ui;
#[path = "database_ui.rs"]
mod database_ui;
#[path = "databases_tab_ui.rs"]
mod databases_tab_ui;
use database_ui::{DatabaseStatus, managed_info};
#[path = "environment_ui.rs"]
mod environment_ui;
#[path = "help_ui.rs"]
mod help_ui;
#[path = "language_ui.rs"]
mod language_ui;
#[path = "migration_ui.rs"]
mod migration_ui;
#[path = "notice.rs"]
mod notice;
#[path = "preparation_support.rs"]
mod preparation_support;
use preparation_support::*;
#[path = "preparation_ui.rs"]
mod preparation_ui;
#[path = "process_runtime.rs"]
mod process_runtime;
#[path = "process_state.rs"]
mod process_state;
#[path = "project_ui.rs"]
mod project_ui;
use process_state::{
    HttpHealthCheckResult, HttpHealthStatus, ManagedProcesses, PortConflict,
    PortTerminationRequest, ProcessFailure, RunningProcess,
};
#[path = "recovery_ui.rs"]
mod recovery_ui;
#[path = "services_ui.rs"]
mod services_ui;
#[path = "shell_ui.rs"]
mod shell_ui;
#[path = "telemetry_ui.rs"]
mod telemetry_ui;
#[path = "whats_new_ui.rs"]
mod whats_new_ui;
use semver::Version;

use crate::{
    config, theme, update_progress_ui,
    updates::session::{ActiveRun, UpdateConfirmation, UpdateSession},
    updates::{self, UpdateFailure, UpdateInfo},
};
use eframe::egui::{self, Align, Color32, Frame, Layout, Margin, RichText, Stroke};
use egui_phosphor::regular::{
    ARROW_SQUARE_OUT, BOOK_OPEN, CARET_DOUBLE_LEFT, CARET_DOUBLE_RIGHT, CIRCLE, CODE_SIMPLE,
    FOLDER_OPEN, GEAR, PLAY, PLUS, STAR, TERMINAL,
};
use localcodepilot_core::{
    custom_commands::{self, CustomCommand},
    discovery::DiscoveryService,
    environments::{
        InstallationPlan, InstallationStep, InstallationStepKind, RequirementStatus,
        RuntimeRequirement,
    },
    paths::{display_path, distinguishing_folders, plain_path},
    ports::{LocalServerUrl, Port, extract_local_urls, port_in_use, strip_terminal_sequences},
    processes::{ProcessState, ProjectProcess},
    projects::Project,
    runtimes::RuntimeKind,
    technologies::TechnologyKind,
};
use localcodepilot_platform::{
    filesystem::{FilesystemProjectSource, legacy_installation_root, without_legacy_root},
    installations::{
        ProgramInventory, WindowsWingetProvider, configure_background_command, find_executable,
        inspect_program, managed_bin_directory, refreshed_environment_path,
    },
    ports::{
        PortAvailability, PortOwner, answers_http, inspect_tcp_port, listener_process_ids,
        listening_ports, process_descends_from, process_name, process_started_at,
        terminate_process_tree,
    },
};
use localcodepilot_runtime::database_connection::{
    ConnectionOutcome, ConnectionTest, read_credentials, test_connection,
};
use localcodepilot_runtime::databases::{
    DatabaseEngine, DatabaseRequirement, detect_database_requirements, prepare_sqlite_database,
    probe_local_tcp, probe_sqlite_database,
};

/// The login test of a project's database runs during the project check: short enough not
/// to hold the check, since a closed port is answered at once and only a server that
/// answers is logged into.
const DATABASE_LOGIN_TIMEOUT: Duration = Duration::from_secs(5);
/// Below this window width, in points (so zoom counts), the sidebar shows icons only.
const SIDEBAR_FOLD_WIDTH: f32 = 900.0;
use localcodepilot_runtime::{
    ManifestRuntimeDetector, detect_clojure_java_requirement, detect_clojure_requirement,
    detect_dart_requirement, detect_go_requirement, detect_haskell_requirement,
    detect_java_requirement, detect_node_requirement, detect_php_extensions,
    detect_php_requirement, detect_processes, detect_python_requirement, detect_zig_requirement,
    node_package_manager_spec, node_version_matches, runtime_version_matches,
};
use sha2::{Digest, Sha384};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::{OsStr, OsString},
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant, SystemTime},
};

const NOTIFICATION_DURATION: Duration = Duration::from_millis(4_200);
const NOTIFICATION_FADE: Duration = Duration::from_millis(1_000);
const UPDATE_RESULT_NOTIFICATION_DURATION: Duration = Duration::from_secs(12);
const NOTIFICATION_MAX_WIDTH: f32 = 420.0;
const PROCESS_START_TIMEOUT: Duration = Duration::from_secs(30);
const PROCESS_START_CHECK_INTERVAL: Duration = Duration::from_millis(500);
const PROCESS_HEALTH_CHECK_INTERVAL: Duration = Duration::from_secs(2);
const PROCESS_PORT_LOSS_GRACE: Duration = Duration::from_secs(6);
/// How often a running process without a known port is asked which ports it listens on.
const LISTENER_PROBE_INTERVAL: Duration = Duration::from_secs(3);
const HTTP_HEALTH_CHECK_INTERVAL: Duration = Duration::from_secs(10);
const HTTP_HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(3);
const INSTALLATION_STEP_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Projects,
    /// Ambiente: what this computer has for the projects (T037.05, T038.03).
    Environment,
    Help,
    Settings,
    /// The page of one project (T038.01): `open_project` says which.
    Project,
}

impl Page {
    fn key(self) -> &'static str {
        match self {
            Self::Projects => "projects",
            Self::Environment => "environment",
            Self::Help => "help",
            Self::Settings => "settings",
            // The project may be gone on the next start: Projetos opens instead.
            Self::Project => "projects",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "projects" => Self::Projects,
            "environment" => Self::Environment,
            "help" => Self::Help,
            "settings" => Self::Settings,
            // Projetos is the start page (T038.02). The old pages "overview", "processes",
            // "containers" and "databases" (T038.04) and unknown keys open it.
            _ => Self::Projects,
        }
    }
}

/// A folder of installed programs that an older version saved with the scanned folders,
/// removed when the app opened (#98). Shown on Projects until the person closes the notice.
struct ScanRootMigration {
    removed: PathBuf,
    /// Whether the cleaned list was saved; if not, the removal happens again next time.
    saved: bool,
}

/// Removes the folder of installed programs an older version saved by mistake (#98).
fn migrate_scan_roots(
    saved: Option<Vec<PathBuf>>,
    default_roots: &[PathBuf],
) -> (Option<Vec<PathBuf>>, Option<ScanRootMigration>) {
    let Some(roots) = saved else {
        return (None, None);
    };
    let Some((remaining, removed)) =
        legacy_installation_root().and_then(|legacy| without_legacy_root(&roots, &legacy))
    else {
        return (Some(roots), None);
    };
    // Nothing of the person's own is left: start again from the common folders.
    let remaining = if remaining.is_empty() {
        default_roots.to_vec()
    } else {
        remaining
    };
    let saved = config::save_scan_roots(&remaining).is_ok();
    (Some(remaining), Some(ScanRootMigration { removed, saved }))
}

struct Notification {
    message: String,
    created_at: Instant,
    duration: Duration,
    /// While visible, other notifications do not replace it.
    priority: bool,
}

impl Notification {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            created_at: Instant::now(),
            duration: NOTIFICATION_DURATION,
            priority: false,
        }
    }

    /// The outcome of an update, shown when the app opens. It stays longer and
    /// is not replaced by the "projects updated" notice that follows the scan.
    fn update_result(message: impl Into<String>) -> Self {
        Self {
            duration: UPDATE_RESULT_NOTIFICATION_DURATION,
            priority: true,
            ..Self::new(message)
        }
    }

    fn blocks_replacement(&self) -> bool {
        self.priority && self.created_at.elapsed() < self.duration
    }
}

enum ProcessAction {
    /// "Detalhes" of a process row on the project page (T037.02).
    ToggleDetails(String),
    Start(String),
    Stop(String),
    Restart(String),
    ClearLogs(String),
    ViewLogs(String),
    OpenUrl(String),
    ResolvePortConflict(String),
}

#[derive(Debug, Clone, Default)]
struct ProjectEnvironment {
    command_count: usize,
    missing_programs: Vec<String>,
    /// The project compiles C/C++ (CMake, Meson, Visual Studio, `make run`) and this machine
    /// has no compiler (T033.03).
    missing_compiler: bool,
    missing_dependencies: Vec<String>,
    install_steps: Vec<DependencyInstall>,
    runtime_requirements: Vec<RuntimeRequirement>,
    missing_php_extensions: Vec<String>,
    laravel_constraint: Option<String>,
    databases: Vec<DatabaseStatus>,
    /// Manifests that exist but cannot be read, such as an invalid `package.json`.
    manifest_errors: Vec<String>,
    /// Several plausible entries (two `.pl` files, two Cabal executables): the card asks for
    /// the command and says why, and "Detalhes técnicos" lists them (T028.01).
    ambiguous_entry: Option<String>,
    /// Each command the app found: (name, effective command, working folder), for
    /// "Detalhes técnicos".
    detected_commands: Vec<(String, String, String)>,
}

#[derive(Debug, Clone, Default)]
struct RuntimeInventory {
    node: Option<ProgramInventory>,
    python: Option<ProgramInventory>,
    php: Option<ProgramInventory>,
    java: Option<ProgramInventory>,
    go: Option<ProgramInventory>,
    dart: Option<ProgramInventory>,
    babashka: Option<ProgramInventory>,
    stack: Option<ProgramInventory>,
    zig: Option<ProgramInventory>,
    php_extensions: HashSet<String>,
}

#[derive(Debug, Clone)]
struct DependencyInstall {
    label: String,
    program: String,
    args: Vec<String>,
    working_directory: PathBuf,
}

enum DependencyInstallEvent {
    Log(String),
    Finished(Result<InstallationOutcome, String>),
}

struct InstallationOutcome {
    environment_path: Option<OsString>,
}

#[derive(Debug, Clone)]
enum DependencyInstallStatus {
    Running,
    Cancelling,
    Succeeded,
    Failed { error: String, suggestion: String },
}

struct DependencyInstallSession {
    receiver: Option<Receiver<DependencyInstallEvent>>,
    logs: VecDeque<String>,
    status: DependencyInstallStatus,
    plan: InstallationPlan,
    cancel: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaravelMigrationPhase {
    Confirm,
    Unavailable,
    Previewing,
    Ready,
    Applying,
    Completed,
    Failed,
}

#[derive(Debug, Clone)]
struct LaravelMigrationFiles {
    composer_json: String,
    composer_lock: Option<Vec<u8>>,
}

enum LaravelMigrationEvent {
    Log(String),
    PreviewFinished(Result<LaravelMigrationFiles, String>),
    ApplyFinished(Result<PathBuf, String>),
}

struct LaravelMigration {
    project_path: PathBuf,
    project_name: String,
    current_constraint: String,
    target_constraint: String,
    php_version: String,
    phase: LaravelMigrationPhase,
    receiver: Option<Receiver<LaravelMigrationEvent>>,
    logs: VecDeque<String>,
    preview: Option<LaravelMigrationFiles>,
    backup_path: Option<PathBuf>,
    error: Option<String>,
}

impl DependencyInstallSession {
    fn is_running(&self) -> bool {
        matches!(
            self.status,
            DependencyInstallStatus::Running | DependencyInstallStatus::Cancelling
        )
    }
}

impl ProjectEnvironment {
    fn is_ready(&self) -> bool {
        self.command_count > 0
            && !self.missing_compiler
            && self.missing_programs.is_empty()
            && self.missing_dependencies.is_empty()
            && self.runtime_requirements.iter().all(|requirement| {
                matches!(requirement.status, RequirementStatus::Available { .. })
            })
            && self.missing_php_extensions.is_empty()
    }

    fn problem_details(&self) -> Option<String> {
        if let Some(requirement) = self.runtime_requirements.iter().find(|requirement| {
            matches!(requirement.status, RequirementStatus::Incompatible { .. })
        }) && let RequirementStatus::Incompatible {
            installed_version,
            required_version,
            ..
        } = &requirement.status
        {
            Some(format!(
                "{} {installed_version} não atende ao projeto ({required_version})",
                requirement.runtime
            ))
        } else if self.missing_compiler {
            Some(missing_compiler_sentence())
        } else if let Some(requirement) = self
            .runtime_requirements
            .iter()
            .find(|requirement| matches!(requirement.status, RequirementStatus::Missing))
        {
            // "latest" and "stable" are what the app recommends, not a version to show.
            Some(match requirement.version.value.as_str() {
                "latest" | "stable" => format!("Instale {}", requirement.runtime),
                version => format!("Instale {} {version}", requirement.runtime),
            })
        } else if !self.missing_programs.is_empty() {
            Some(format!("Instale: {}", self.missing_programs.join(", ")))
        } else if !self.missing_php_extensions.is_empty() {
            Some(format!(
                "Extensões PHP ausentes: {}",
                self.missing_php_extensions.join(", ")
            ))
        } else if !self.missing_dependencies.is_empty() {
            Some(format!(
                "Instale as dependências de: {}",
                self.missing_dependencies.join(", ")
            ))
        } else if let Some(rejection) = self.databases.iter().find_map(DatabaseStatus::rejection) {
            Some(rejection)
        } else if let Some(reason) = self
            .databases
            .iter()
            .find_map(DatabaseStatus::not_preparable_here)
        {
            Some(reason)
        } else if self.databases.iter().any(DatabaseStatus::not_running) {
            Some("O banco de dados deste projeto não está rodando.".into())
        } else if self.databases.iter().any(|database| {
            database.requirement.engine == DatabaseEngine::Sqlite
                && database.available == Some(false)
        }) {
            Some("Arquivo SQLite será preparado ao iniciar o ambiente".into())
        } else {
            None
        }
    }

    fn can_install_dependencies(&self) -> bool {
        self.missing_programs.is_empty()
            && !self.install_steps.is_empty()
            && self.runtime_requirements.iter().all(|requirement| {
                matches!(requirement.status, RequirementStatus::Available { .. })
            })
    }

    fn can_prepare_environment(&self) -> bool {
        if cfg!(target_os = "windows") {
            self.missing_compiler || self.needs_environment_preparation()
        } else {
            // macOS: only the Apple command line tools, through the Apple installer (T033.03).
            cfg!(target_os = "macos")
                && self.missing_compiler
                && !self.needs_environment_preparation()
        }
    }

    fn needs_environment_preparation(&self) -> bool {
        self.runtime_requirements.iter().any(|requirement| {
            matches!(
                requirement.status,
                RequirementStatus::Missing | RequirementStatus::Incompatible { .. }
            )
        }) || self.missing_programs.iter().any(|program| {
            matches!(program.as_str(), "composer" | "pnpm" | "yarn" | "bun")
                || is_build_tool(program)
        }) || !self.missing_php_extensions.is_empty()
    }

    fn legacy_laravel_constraint(&self) -> Option<&str> {
        self.laravel_constraint
            .as_deref()
            .filter(|constraint| laravel_major(constraint).is_some_and(|major| major <= 11))
    }
}

enum ProjectCardAction {
    ViewDetails(PathBuf),
    ViewContainers(PathBuf),
    StopContainers(PathBuf),
    Open(PathBuf),
    OpenUrl(String),
    Start(PathBuf),
    Stop(PathBuf),
    PrepareEnvironment(PathBuf),
    InstallDependencies(PathBuf),
    ViewDependencyLogs(PathBuf),
    /// The output of the last run of the project's migrations (T027).
    ViewMigrationLogs(PathBuf),
    DefineCommand(PathBuf),
    EditCommand(PathBuf, String),
    RemoveCommand(PathBuf, String),
    PrepareLaravelMigration(PathBuf),
    ToggleFavorite(PathBuf),
    ToggleRecentVisibility(PathBuf),
    /// "Exportar diagnóstico", in "Detalhes técnicos" (T034).
    ExportDiagnostic(PathBuf),
    /// "Iniciar" of a Compose project, with the environment's checks (T038.02).
    StartContainers(PathBuf),
    /// The project's name, row or "Detalhes": opens its page (T038.01).
    OpenProject(PathBuf),
    /// A guided fix of the project's database, confirmed first.
    DatabaseFix(PathBuf, database_ui::DatabaseFix),
    /// "Parar o banco de dados", in "Detalhes técnicos".
    StopDatabase(PathBuf),
    /// "Alterar dados de conexão" (T040).
    EditConnection(PathBuf),
    /// "Desfazer a alteração" of the access data (T040).
    UndoConnection(PathBuf),
    /// "Testar conexão" of a remote database, in "Detalhes técnicos".
    TestRemoteDatabase(PathBuf),
}

enum DiscoveryEvent {
    Projects(Vec<Project>),
    Processes(Vec<ProjectProcess>),
    Environments(HashMap<PathBuf, ProjectEnvironment>),
    Failed(String),
}

pub struct LocalCodePilot {
    page: Page,
    /// Process rows of the project page with their details open (T037.02).
    expanded_processes: HashSet<String>,
    /// The project whose page is open (T038.01).
    open_project: Option<PathBuf>,
    /// The widget with the keyboard focus on the last frame, to scroll to a new one.
    last_focus: Option<egui::Id>,
    /// The window is too narrow for the full sidebar (zoom included): it shows icons only.
    sidebar_narrow: bool,
    /// "Parar" of the databases of Ambiente, waiting for the confirmation (T037.06).
    database_stop_request: Option<databases_tab_ui::DatabaseStopRequest>,
    /// "Alterar dados de conexão" while open (T040).
    connection_form: Option<connection_form_ui::ConnectionForm>,
    /// The last saved change of each project's access data, for "Desfazer a alteração".
    credential_changes: HashMap<PathBuf, connection_form_ui::CredentialChange>,
    /// Projects whose access data was just saved: the next test result is said in words.
    credential_retest: HashSet<PathBuf>,
    projects: Vec<Project>,
    /// The managed processes and their ports (T025).
    managed: ManagedProcesses,
    /// Pending migrations of Laravel projects, checked and run on "Iniciar" (T027).
    migrations: migration_ui::MigrationState,
    migration_targets: HashMap<PathBuf, migration_ui::MigrationTarget>,
    /// Lets background work ask for a new frame.
    repaint: egui::Context,
    project_environments: HashMap<PathBuf, ProjectEnvironment>,
    focused_project: Option<PathBuf>,
    dependency_installs: HashMap<PathBuf, DependencyInstallSession>,
    dependency_terminal: Option<PathBuf>,
    environment_plan_request: Option<(PathBuf, Receiver<Result<InstallationPlan, String>>)>,
    environment_plan_confirmation: Option<InstallationPlan>,
    /// Project commands waiting for their first-run confirmation (LCP-SEC-001).
    command_confirmation: Option<command_trust::CommandConfirmation>,
    environment_path: Option<OsString>,
    laravel_migration: Option<LaravelMigration>,
    logo_texture: egui::TextureHandle,
    username: String,
    user_initials: String,
    search: String,
    notification: Option<Notification>,
    scan_roots: Vec<PathBuf>,
    scan_root_migration: Option<ScanRootMigration>,
    discovery: Option<Receiver<DiscoveryEvent>>,
    workspace_state: config::WorkspaceState,
    workspace_dirty: bool,
    /// The configuration recovery notice is shown at the top until closed (T021).
    config_recovery_notice: bool,
    /// The last search for projects failed, and why (T036).
    discovery_error: Option<String>,
    /// "LocalCodePilot atualizado para {versão}", while open (T035).
    whats_new: Option<whats_new_ui::WhatsNew>,
    /// "Ver novidades", focused again on the frame after the modal closes.
    whats_new_focus_return: Option<egui::Id>,
    last_workspace_save: Instant,
    workspace_save_error_reported: bool,
    /// Opt-in usage statistics (T043); inert without a collection endpoint.
    telemetry: crate::telemetry::Telemetry,
    telemetry_update_failure_reported: bool,
    /// The update: check, offer, download, confirmation and restart (T023).
    update_session: UpdateSession,
    container_state: container_ui::ContainerState,
    project_ui: project_ui::ProjectUiState,
    /// Preparing and starting the databases of projects (T019.04).
    database: database_ui::DatabaseState,
    help: help_ui::HelpState,
    languages: language_ui::LanguageState,
    command_draft: Option<command_ui::CommandDraft>,
    /// "Limpar histórico de logs?" is open.
    confirm_clear_history: bool,
    confirm_telemetry_deletion: bool,
}

impl LocalCodePilot {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_update: updates::StartupUpdate) -> Self {
        theme::configure(&cc.egui_ctx);
        theme::install_fonts(&cc.egui_ctx);
        let default_source = FilesystemProjectSource::common_locations();
        let (loaded_roots, roots_recovery) = config::load_scan_roots();
        let (saved_roots, scan_root_migration) =
            migrate_scan_roots(loaded_roots, default_source.roots());
        let configured_roots = saved_roots.unwrap_or_else(|| default_source.roots().to_vec());
        let source = FilesystemProjectSource::new(configured_roots);
        let scan_roots = source.roots().to_vec();
        let cached_projects = config::load_project_cache();
        let environment_path = refreshed_environment_path().ok();
        // A clean install has no saved state yet: the news of an update never show there.
        let state_existed = config::workspace_state_exists();
        let (mut workspace_state, state_recovery) = config::load_workspace_state();
        let app_version = Version::parse(whats_new_ui::app_version())
            .expect("the package version follows semantic versioning");
        let show_news = whats_new_ui::should_show(
            &app_version,
            workspace_state.last_seen_version.as_deref(),
            state_existed,
            startup_update.updated_by_app,
        );
        // Without the news, this version counts as seen; with them, closing records it.
        let mut news_seen_changed = false;
        if !show_news {
            let seen = whats_new_ui::seen_after(
                &app_version,
                workspace_state.last_seen_version.as_deref(),
            );
            news_seen_changed = workspace_state.last_seen_version.as_deref() != Some(&seen);
            workspace_state.last_seen_version = Some(seen);
        }
        let recoveries = state_recovery
            .into_iter()
            .chain(roots_recovery)
            .collect::<Vec<_>>();
        let config_recovery =
            config::ConfigRecovery::from_recoveries(&recoveries, unix_timestamp());
        let config_recovery_notice = config_recovery.is_some();
        if config_recovery.is_some() {
            workspace_state.config_recovery = config_recovery;
        }
        // Older versions saved logs unmasked and without a time limit.
        let saved_logs_changed =
            workspace_state.mask_saved_logs() | workspace_state.expire_old_logs(unix_timestamp());
        let receiver = spawn_discovery(
            source,
            environment_path.clone(),
            workspace_state.custom_commands.clone(),
            cc.egui_ctx.clone(),
        );
        let logo_texture = load_logo_texture(&cc.egui_ctx);
        let username = current_username();
        let user_initials = initials_from_username(&username);
        let recovered_preparation = workspace_state
            .preparations
            .iter_mut()
            .filter(|preparation| preparation.status == "em andamento")
            .map(|preparation| {
                preparation.status = "interrompido".into();
            })
            .count()
            > 0;
        let page = Page::from_key(&workspace_state.last_page);
        let focused_project = workspace_state.focused_project.clone();
        let now = unix_timestamp();
        // When the installer did not finish, the notice with "Tentar de novo" comes back
        // even if a reminder was postponed: the person had just asked to update.
        let installer_failed = startup_update.failure.is_some();
        let available_update = workspace_state
            .cached_update
            .clone()
            .filter(updates::cached_update_is_newer)
            .filter(|_| installer_failed || workspace_state.update_remind_after <= now);
        // After an update by the app, the news modal says it ("LocalCodePilot atualizado
        // para {versão}"): the short notice would repeat it.
        let updated_notice_replaced = show_news && startup_update.updated_by_app;
        let startup_notice = startup_update
            .notice
            .filter(|_| !updated_notice_replaced)
            .or_else(|| {
                startup_update
                    .failure
                    .as_ref()
                    .map(|failure| format!("{}. {}", failure.title(), failure.message()))
            });
        let update_check = (now.saturating_sub(workspace_state.last_update_check)
            >= updates::CHECK_INTERVAL_SECONDS)
            .then(|| updates::spawn_update_check(cc.egui_ctx.clone()));
        Self {
            page,
            projects: cached_projects,
            expanded_processes: HashSet::new(),
            open_project: None,
            last_focus: None,
            sidebar_narrow: false,
            database_stop_request: None,
            connection_form: None,
            credential_changes: HashMap::new(),
            credential_retest: HashSet::new(),
            managed: ManagedProcesses::default(),
            migrations: migration_ui::MigrationState::default(),
            migration_targets: HashMap::new(),
            repaint: cc.egui_ctx.clone(),
            project_environments: HashMap::new(),
            focused_project,
            dependency_installs: HashMap::new(),
            dependency_terminal: None,
            environment_plan_request: None,
            environment_plan_confirmation: None,
            command_confirmation: None,
            environment_path,
            laravel_migration: None,
            logo_texture,
            username,
            user_initials,
            search: String::new(),
            notification: Some(match startup_notice {
                Some(update_result) => Notification::update_result(update_result),
                None => Notification::new("Procurando projetos na máquina..."),
            }),
            scan_roots,
            scan_root_migration,
            discovery: Some(receiver),
            workspace_state,
            workspace_dirty: recovered_preparation
                || saved_logs_changed
                || config_recovery_notice
                || news_seen_changed,
            config_recovery_notice,
            discovery_error: None,
            whats_new: show_news.then(|| whats_new_ui::WhatsNew::current(None)),
            whats_new_focus_return: None,
            last_workspace_save: Instant::now(),
            workspace_save_error_reported: false,
            telemetry: {
                let mut telemetry =
                    crate::telemetry::Telemetry::for_app(config::config_directory());
                telemetry.record_start(&ring::rand::SystemRandom::new());
                telemetry
            },
            telemetry_update_failure_reported: false,
            update_session: UpdateSession::new(
                update_check,
                available_update,
                startup_update.failure,
            ),
            container_state: container_ui::ContainerState::default(),
            project_ui: project_ui::ProjectUiState::default(),
            database: database_ui::DatabaseState::default(),
            help: help_ui::HelpState::default(),
            languages: language_ui::LanguageState::default(),
            command_draft: None,
            confirm_clear_history: false,
            confirm_telemetry_deletion: false,
        }
    }

    fn notify(&mut self, message: impl Into<String>) {
        if self
            .notification
            .as_ref()
            .is_some_and(Notification::blocks_replacement)
        {
            return;
        }
        self.notification = Some(Notification::new(message));
    }

    /// A notice that must be read: it stays longer and the routine ones that follow (such as
    /// "projects updated" after the scan at start) do not replace it.
    fn notify_important(&mut self, message: impl Into<String>) {
        self.notification = Some(Notification::update_result(message));
    }

    fn is_favorite(&self, path: &Path) -> bool {
        self.workspace_state
            .favorite_projects
            .iter()
            .any(|favorite| favorite == path)
    }

    fn toggle_favorite(&mut self, path: &Path) {
        if let Some(index) = self
            .workspace_state
            .favorite_projects
            .iter()
            .position(|favorite| favorite == path)
        {
            self.workspace_state.favorite_projects.remove(index);
            self.notify("Projeto removido dos favoritos");
        } else {
            self.workspace_state
                .favorite_projects
                .push(path.to_path_buf());
            self.notify("Projeto adicionado aos favoritos");
        }
        self.workspace_dirty = true;
    }

    fn touch_project(&mut self, path: &Path) {
        self.workspace_state.touch_project(path, unix_timestamp());
        self.workspace_dirty = true;
    }

    fn toggle_recent_visibility(&mut self, path: &Path) {
        let hidden = &mut self.workspace_state.hidden_recent_projects;
        if let Some(index) = hidden.iter().position(|entry| entry == path) {
            hidden.remove(index);
            self.notify("Projeto visível nos recentes");
        } else {
            hidden.push(path.to_path_buf());
            self.notify("Projeto ocultado dos recentes");
        }
        self.workspace_dirty = true;
    }

    fn persist_workspace_state(&mut self, force: bool) {
        let page = self.page.key().to_owned();
        if self.workspace_state.last_page != page {
            self.workspace_state.last_page = page;
            self.workspace_dirty = true;
        }
        if self.workspace_state.focused_project != self.focused_project {
            self.workspace_state.focused_project = self.focused_project.clone();
            self.workspace_dirty = true;
        }
        if !self.workspace_dirty
            || (!force && self.last_workspace_save.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        match config::save_workspace_state(&self.workspace_state) {
            Ok(()) => {
                self.workspace_dirty = false;
                self.workspace_save_error_reported = false;
                self.last_workspace_save = Instant::now();
            }
            Err(error) if !self.workspace_save_error_reported => {
                self.workspace_save_error_reported = true;
                self.notify(format!("Não foi possível salvar o contexto: {error}"));
            }
            Err(_) => {}
        }
    }

    /// A new check of the projects is starting: no earlier login result may still read as
    /// "Banco de dados conectado" while it runs.
    fn forget_database_tests(&mut self) {
        for environment in self.project_environments.values_mut() {
            for database in &mut environment.databases {
                database.connection = None;
            }
        }
    }

    fn poll_discovery(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.discovery else {
            return;
        };
        match receiver.try_recv() {
            Ok(DiscoveryEvent::Projects(projects)) => {
                self.discovery_error = None;
                self.notify(format!(
                    "{} projeto(s) encontrado(s) · atualizando diagnósticos...",
                    projects.len()
                ));
                self.projects = projects;
                let _ = config::save_project_cache(&self.projects);
                self.refresh_containers(ctx.clone());
            }
            Ok(DiscoveryEvent::Processes(processes)) => {
                self.managed.processes = processes;
                self.managed.assigned_ports.clear();
                self.managed.port_conflicts.clear();
                self.managed.failures.clear();
            }
            Ok(DiscoveryEvent::Environments(environments)) => {
                self.project_environments = environments;
                self.discovery = None;
                self.notify("Projetos e ambientes atualizados");
            }
            Ok(DiscoveryEvent::Failed(error)) => {
                self.notify(format!("Não foi possível concluir a varredura: {error}"));
                // The Overview says it too, instead of "Nenhum projeto encontrado" (T036).
                self.discovery_error = Some(error);
                self.discovery = None;
            }
            Err(TryRecvError::Disconnected) => {
                self.notify("A varredura foi interrompida");
                self.discovery = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn refresh_projects(&mut self, ctx: &egui::Context) {
        if self.managed.has_active_processes() {
            self.notify("Pare os processos ativos antes de atualizar os projetos");
            return;
        }
        if self.discovery.is_some() {
            return;
        }
        self.notify("Atualizando a lista de projetos...");
        self.forget_database_tests();
        self.discovery = Some(spawn_discovery(
            FilesystemProjectSource::new(self.scan_roots.clone()),
            self.environment_path.clone(),
            self.workspace_state.custom_commands.clone(),
            ctx.clone(),
        ));
    }

    fn add_scan_root(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.managed.has_active_processes() {
            self.notify("Pare os processos ativos antes de adicionar uma pasta");
            return;
        }
        let path = path.canonicalize().unwrap_or(path);
        if self.scan_roots.iter().any(|root| root == &path) {
            self.notify("Essa pasta já faz parte da varredura");
            return;
        }
        self.scan_roots.push(path);
        self.notify(match config::save_scan_roots(&self.scan_roots) {
            Ok(()) => "Pasta adicionada. Procurando projetos...".into(),
            Err(error) => format!("Pasta adicionada, mas não foi possível salvar: {error}"),
        });
        self.forget_database_tests();
        self.discovery = Some(spawn_discovery(
            FilesystemProjectSource::new(self.scan_roots.clone()),
            self.environment_path.clone(),
            self.workspace_state.custom_commands.clone(),
            ctx.clone(),
        ));
    }

    fn remove_scan_root(&mut self, ctx: &egui::Context, path: &Path) {
        if self.managed.has_active_processes() {
            self.notify("Pare os processos ativos antes de remover uma pasta");
            return;
        }
        self.scan_roots.retain(|root| root != path);
        self.notify(match config::save_scan_roots(&self.scan_roots) {
            Ok(()) => "Pasta removida. Atualizando os projetos...".into(),
            Err(error) => format!("Pasta removida, mas não foi possível salvar: {error}"),
        });
        self.forget_database_tests();
        self.discovery = Some(spawn_discovery(
            FilesystemProjectSource::new(self.scan_roots.clone()),
            self.environment_path.clone(),
            self.workspace_state.custom_commands.clone(),
            ctx.clone(),
        ));
    }

    fn reset_scan_roots(&mut self, ctx: &egui::Context) {
        if self.managed.has_active_processes() {
            self.notify("Pare os processos ativos antes de restaurar as pastas");
            return;
        }
        self.scan_roots = FilesystemProjectSource::common_locations().roots().to_vec();
        self.notify(match config::save_scan_roots(&self.scan_roots) {
            Ok(()) => "Pastas padrão restauradas. Atualizando os projetos...".into(),
            Err(error) => format!("Pastas restauradas, mas não foi possível salvar: {error}"),
        });
        self.forget_database_tests();
        self.discovery = Some(spawn_discovery(
            FilesystemProjectSource::new(self.scan_roots.clone()),
            self.environment_path.clone(),
            self.workspace_state.custom_commands.clone(),
            ctx.clone(),
        ));
    }

    fn projects_page(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let has_active_processes = self.managed.has_active_processes();
        let scanning = self.discovery.is_some();
        let can_change_roots = !scanning && !has_active_processes;
        let mut add_folder = false;
        let mut refresh = false;
        let mut toggle_roots = false;
        let mut summary = |ui: &mut egui::Ui| {
            ui.label(RichText::new("Projetos").strong().size(22.0));
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("{} ·", project_count_text(self.projects.len())))
                    .color(theme::MUTED)
                    .size(13.0),
            );
            if ui.link(scan_roots_text(self.scan_roots.len())).clicked() {
                toggle_roots = true;
            }
            if scanning {
                ui.spinner();
                ui.label(RichText::new("Procurando...").color(theme::MUTED));
            }
        };
        let add_label = format!("{PLUS}  Adicionar pasta");
        let mut buttons = |ui: &mut egui::Ui| {
            add_folder = announced(
                ui.add_enabled(
                    can_change_roots,
                    egui::Button::new(&add_label).fill(theme::PRIMARY_FILL),
                ),
                egui::Role::Button,
                &add_label,
            )
            .clicked();
            refresh = ui
                .add_enabled(can_change_roots, egui::Button::new("Atualizar"))
                .clicked();
        };
        // One line when it fits; in a small window the buttons move to their own line. The
        // buttons are added left to right in both cases, so Tab follows the reading order.
        if ui.available_width() >= 640.0 {
            ui.horizontal(|ui| {
                summary(ui);
                let width = button_width(ui, &add_label)
                    + button_width(ui, "Atualizar")
                    + ui.spacing().item_spacing.x;
                ui.add_space((ui.available_width() - width).max(0.0));
                buttons(ui);
            });
        } else {
            ui.horizontal_wrapped(|ui| summary(ui));
            ui.horizontal(|ui| buttons(ui));
        }
        // The protection stays; the sentence names who holds it and leads there (CA-9).
        if has_active_processes {
            let running = self.running_projects();
            let names = running
                .iter()
                .map(|(_, name)| name.clone())
                .collect::<Vec<_>>();
            ui.label(
                RichText::new(folder_lock_sentence(&names))
                    .color(theme::WARNING)
                    .size(12.0),
            );
            let mut open = None;
            let mut open_running = false;
            ui.horizontal_wrapped(|ui| {
                for (path, name) in running.iter().take(3) {
                    let label = format!("Ver {name}");
                    if announced(ui.link(&label), egui::Role::Link, &label).clicked() {
                        open = Some(path.clone());
                    }
                }
                if running.len() > 3
                    && announced(
                        ui.link("Ver os projetos rodando"),
                        egui::Role::Link,
                        "Ver os projetos rodando",
                    )
                    .clicked()
                {
                    open_running = true;
                }
            });
            if let Some(path) = open {
                self.open_project_page(ctx, path);
            }
            if open_running {
                self.workspace_state.project_filter = "running".to_owned();
                self.workspace_dirty = true;
            }
        }
        if let Some(migration) = &self.scan_root_migration {
            ui.add_space(6.0);
            let removed = format!(
                "Pasta removida da busca: {}",
                display_path(&migration.removed)
            );
            let saved = migration.saved;
            let mut details = |ui: &mut egui::Ui| {
                notice::detail_line(ui, &removed);
                if !saved {
                    notice::detail_line(
                        ui,
                        "Não foi possível salvar a alteração. O LocalCodePilot tentará novamente na próxima abertura.",
                    );
                }
            };
            let response = notice::Notice::new(
                egui::Id::unique("scan-root-migration"),
                "Removemos uma pasta de programas da busca de projetos.",
            )
            .action("Ver pastas examinadas", true)
            .dismiss("Fechar")
            .show_response(
                ui,
                notice::NoticeParts {
                    resolve: None,
                    details: Some(&mut details),
                },
            );
            if response.action {
                self.project_ui.show_roots = true;
            }
            if response.dismiss {
                self.scan_root_migration = None;
            }
        }
        if toggle_roots {
            self.project_ui.show_roots = !self.project_ui.show_roots;
        }
        let mut root_to_remove = None;
        if self.project_ui.show_roots {
            ui.add_space(6.0);
            Frame::new()
                .fill(theme::SURFACE)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(8)
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("O LocalCodePilot procura projetos nestas pastas:")
                            .size(13.0),
                    );
                    ui.add_space(4.0);
                    for root in &self.scan_roots {
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(
                                        can_change_roots,
                                        egui::Button::new("Remover").small(),
                                    )
                                    .clicked()
                                {
                                    root_to_remove = Some(root.clone());
                                }
                                // A long path is cut to the space left, never widening the page.
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(display_path(root))
                                                .color(theme::MUTED)
                                                .monospace()
                                                .size(12.0),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(display_path(root));
                                });
                            });
                        });
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if announced(
                            ui.add_enabled(can_change_roots, egui::Button::new(&add_label)),
                            egui::Role::Button,
                            &add_label,
                        )
                        .clicked()
                        {
                            add_folder = true;
                        }
                        if ui
                            .add_enabled(
                                can_change_roots,
                                egui::Button::new("Restaurar pastas padrão"),
                            )
                            .clicked()
                        {
                            self.reset_scan_roots(ctx);
                        }
                    });
                });
        }
        if let Some(root) = root_to_remove {
            self.remove_scan_root(ctx, &root);
        }
        if refresh {
            self.refresh_projects(ctx);
        }
        if add_folder
            && let Some(path) = rfd::FileDialog::new()
                .set_title("Escolha uma pasta com projetos")
                .pick_folder()
        {
            self.add_scan_root(ctx, path);
        }
        ui.add_space(10.0);
        self.project_catalog(ui);
    }

    fn content(&mut self, root_ui: &mut egui::Ui) {
        let ctx = root_ui.ctx().clone();
        let margin = if root_ui.available_width() < 720.0 {
            16
        } else {
            36
        };
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(Margin::same(margin)),
            )
            .show(root_ui, |ui| {
                self.show_update_banner(ui);
                self.config_recovery_banner(ui);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    match self.page {
                        Page::Projects => self.projects_page(&ctx, ui),
                        Page::Project => self.project_page(ui),
                        Page::Settings => self.settings_page(ui),
                        Page::Environment => self.environment_page(ui),
                        Page::Help => self.help_page(ui),
                    }
                    self.reveal_focus(ui);
                });
            });
        // Cards and Containers both ask to confirm container actions.
        self.container_confirmation(&ctx);
        self.show_connection_form(&ctx);
        self.command_dialog(&ctx);
        self.migration_log_window(&ctx);
    }
}

impl eframe::App for LocalCodePilot {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_discovery(ctx);
        self.poll_environment_plan();
        self.poll_dependency_installs(ctx);
        self.poll_laravel_migration(ctx);
        self.poll_processes(ctx);
        self.poll_builds(ctx);
        self.poll_update_check();
        self.poll_update_install(ctx);
        self.poll_migrations();
        self.poll_containers(ctx);
        self.poll_engine_start(ctx);
        self.poll_languages(ctx);
        self.poll_database_jobs(ctx);
        self.poll_telemetry();
        self.persist_workspace_state(false);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.sidebar(ui);
        self.topbar(ui);
        self.content(ui);
        self.show_terminal(ui);
        self.show_environment_plan_confirmation(ui);
        self.show_whats_new(ui);
        self.show_command_confirmation(ui);
        self.show_dependency_terminal(ui);
        self.show_laravel_migration(ui);
        self.show_port_termination_confirmation(ui);
        self.show_clear_history_confirmation(ui);
        self.show_telemetry_deletion_confirmation(ui);
        self.show_update_confirmation(ui);
        self.engine_start_confirmation(ui);
        self.migration_confirmation(ui);
        self.show_database_confirmation(ui);
        self.show_notification(ui);
    }
}

impl Drop for LocalCodePilot {
    fn drop(&mut self) {
        let active_ids: Vec<_> = self
            .managed
            .processes
            .iter()
            .filter(|process| {
                matches!(
                    process.state,
                    ProcessState::Starting | ProcessState::Running
                )
            })
            .map(|process| process.id.clone())
            .collect();
        for id in &active_ids {
            if let Some(process) = self
                .managed
                .processes
                .iter_mut()
                .find(|process| process.id == *id)
            {
                process.state = ProcessState::Stopped;
            }
            self.record_process_history(id);
        }
        self.persist_workspace_state(true);
        for running in self.managed.running.values_mut() {
            if !running.finished {
                terminate_process(&mut running.child);
            }
        }
        // After the projects: their database servers, with the servers' own shutdown.
        self.stop_session_databases();
    }
}

fn spawn_discovery(
    source: FilesystemProjectSource,
    environment_path: Option<OsString>,
    custom_commands: Vec<CustomCommand>,
    repaint: egui::Context,
) -> Receiver<DiscoveryEvent> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        // Debug builds only: lets the isolated test instance show a failed search (T036).
        if cfg!(debug_assertions) && std::env::var_os("LCP_TESTE_FALHA_VARREDURA").is_some() {
            let _ = sender.send(DiscoveryEvent::Failed(
                "a pasta de teste não pôde ser lida".into(),
            ));
            repaint.request_repaint();
            return;
        }
        let service = DiscoveryService::new(source, ManifestRuntimeDetector);
        let catalog = match service.discover() {
            Ok(catalog) => catalog,
            Err(error) => {
                let _ = sender.send(DiscoveryEvent::Failed(error.to_string()));
                repaint.request_repaint();
                return;
            }
        };
        let projects = catalog.into_projects();
        if sender
            .send(DiscoveryEvent::Projects(projects.clone()))
            .is_err()
        {
            return;
        }
        repaint.request_repaint();
        let processes = projects
            .iter()
            .flat_map(|project| project_processes(project, &custom_commands))
            .collect::<Vec<_>>();
        if sender
            .send(DiscoveryEvent::Processes(processes.clone()))
            .is_err()
        {
            return;
        }
        repaint.request_repaint();
        let runtime_inventory = inspect_runtime_inventory(environment_path.as_deref());
        let environments = projects
            .iter()
            .map(|project| {
                (
                    project.path.clone(),
                    inspect_project_environment_with_inventory(
                        project,
                        &processes,
                        environment_path.as_deref(),
                        &runtime_inventory,
                    ),
                )
            })
            .collect();
        let _ = sender.send(DiscoveryEvent::Environments(environments));
        repaint.request_repaint();
    });
    receiver
}

/// Detected commands of a project, then those the person defined for it.
fn project_processes(project: &Project, custom_commands: &[CustomCommand]) -> Vec<ProjectProcess> {
    let mut processes = detect_processes(project);
    processes.extend(custom_commands::processes_for(project, custom_commands));
    processes
}

fn load_logo_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../../assets/branding/icon-512.png"))
            .expect("the embedded LocalCodePilot logo must be a valid PNG");
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    ctx.load_texture("localcodepilot-logo", image, egui::TextureOptions::LINEAR)
}

fn process_error_suggestion(logs: &[String]) -> Option<String> {
    if logs.is_empty() {
        return None;
    }
    let details = logs.join("\n").to_ascii_lowercase();
    let suggestion = if details.contains("não ficou disponível")
        || details.contains("did not become available")
    {
        "Confira nos logs se o servidor aceitou a porta informada e se terminou de carregar. Depois, tente iniciar novamente."
    } else if details.contains("deixou de responder") {
        "O processo continuou aberto, mas parou de escutar a porta. Verifique o erro imediatamente anterior nos logs e reinicie o serviço."
    } else if details.contains("eaddrinuse")
        || details.contains("address already in use")
        || details.contains("endereço já está em uso")
    {
        "Outra aplicação ocupou a porta durante a inicialização. Tente novamente para o LocalCodePilot selecionar uma nova porta."
    } else if details.contains("cannot find module")
        || details.contains("module not found")
        || details.contains("failed to resolve import")
        || details.contains("could not resolve")
    {
        "Há uma dependência ou importação ausente. Instale as dependências do projeto e confira o nome do módulo indicado nos logs."
    } else if details.contains("command not found")
        || details.contains("não é reconhecido como um comando")
        || details.contains("is not recognized as an internal or external command")
    {
        "Um programa usado pelo script não foi encontrado. Instale-o ou adicione-o ao PATH e tente novamente."
    } else if details.contains("permission denied") || details.contains("eacces") {
        "O sistema negou acesso a um arquivo ou porta. Confira o caminho indicado e as permissões da pasta do projeto."
    } else if details.contains("syntaxerror") || details.contains("syntax error") {
        "Existe um erro de sintaxe. Abra o primeiro arquivo e linha indicados nos logs, corrija-os e tente novamente."
    } else {
        "Use Ver logs para encontrar a primeira mensagem de erro antes do encerramento. Depois de corrigir a causa, use Tentar de novo."
    };
    Some(suggestion.into())
}

fn process_command(process: &ProjectProcess) -> Command {
    process_command_on_port(process, None, None)
}

fn process_command_on_port(
    process: &ProjectProcess,
    port: Option<Port>,
    environment_path: Option<&OsStr>,
) -> Command {
    let args = port
        .and_then(|port| process.args_with_port(port))
        .unwrap_or_else(|| process.args.clone());
    #[cfg(target_os = "windows")]
    {
        let executable = find_executable(&process.program, environment_path)
            .unwrap_or_else(|| PathBuf::from(&process.program));
        // Batch files (npm.cmd, mvnw.cmd, gradlew.bat) included: the standard library runs
        // them through cmd.exe with correct quoting, which a hand-made `cmd /C` did not do
        // for paths with spaces.
        let mut command = Command::new(plain_path(&executable));
        command.args(&args);
        configure_background_command(&mut command);
        if let Some(path) = environment_path {
            command.env("PATH", path);
        }
        // Swift needs the Visual Studio developer environment, and Stack a folder without
        // spaces: set up by the app.
        localcodepilot_platform::toolchains::apply(
            &mut command,
            &process.program,
            environment_path,
        );
        command
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut command = Command::new(&process.program);
        command.args(&args);
        if let Some(path) = environment_path {
            command.env("PATH", path);
        }
        command
    }
}

/// A line of a program's output. Most tools write UTF-8; Windows tools without a console of
/// their own (MSBuild, cl) write in the OEM code page, so "versão" arrived as "vers�o".
fn decode_output(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    #[cfg(windows)]
    if let Some(text) = decode_oem(bytes) {
        return text;
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(windows)]
fn decode_oem(bytes: &[u8]) -> Option<String> {
    use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};
    let length = i32::try_from(bytes.len()).ok()?;
    // SAFETY: the input pointer and length describe `bytes`; the first call writes nothing
    // and returns the size, the second writes at most `wide.len()` units.
    let size = unsafe {
        MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), length, std::ptr::null_mut(), 0)
    };
    if size <= 0 {
        return None;
    }
    let mut wide = vec![0u16; usize::try_from(size).ok()?];
    let written = unsafe {
        MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), length, wide.as_mut_ptr(), size)
    };
    if written <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(
        &wide[..usize::try_from(written).ok()?],
    ))
}

fn spawn_output_reader(reader: impl Read + Send + 'static, sender: mpsc::Sender<String>) {
    std::thread::spawn(move || {
        // Not `lines()`: it stops at the first line that is not UTF-8, and tools such as
        // MSBuild write in the console code page ("Gerando Código..."), so the rest of the
        // output was lost.
        let mut reader = BufReader::new(reader);
        let mut bytes = Vec::new();
        while matches!(reader.read_until(b'\n', &mut bytes), Ok(read) if read > 0) {
            let text = decode_output(&bytes);
            let line = strip_terminal_sequences(text.trim_end_matches(['\r', '\n']));
            bytes.clear();
            if sender.send(line).is_err() {
                break;
            }
        }
    });
}

fn terminate_process(child: &mut Child) {
    // Keep the descendants before terminating their parent. Some launchers
    // exit first, and taskkill can be unavailable in restricted environments.
    // Without the process table only the Child itself is terminated.
    let mut system = sysinfo::System::new().ok();
    let root = sysinfo::Pid::from_u32(child.id());
    let mut tree = vec![root];
    if let Some(system) = system.as_mut() {
        system.refresh_processes(sysinfo::ProcessesToUpdate::All, false);
        let mut index = 0;
        while index < tree.len() {
            let parent = tree[index];
            for (pid, process) in system.processes() {
                if process.parent() == Some(parent) && !tree.contains(pid) {
                    tree.push(*pid);
                }
            }
            index += 1;
        }
    }
    #[cfg(target_os = "windows")]
    {
        let process_id = child.id().to_string();
        let mut command = Command::new("taskkill");
        configure_background_command(&mut command);
        if command
            .args(["/PID", &process_id, "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            let _ = child.wait();
        }
    }
    let _ = child.kill();
    for pid in tree.into_iter().rev().filter(|pid| *pid != root) {
        if let Some(process) = system.as_ref().and_then(|system| system.process(pid)) {
            #[cfg(not(windows))]
            let _ = process.kill();
            #[cfg(windows)]
            {
                use windows_sys::Win32::{
                    Foundation::CloseHandle,
                    System::Threading::{
                        OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
                        WaitForSingleObject,
                    },
                };
                // Only PIDs captured as descendants of our own Child are used.
                // Native termination also works when taskkill's enumeration is denied.
                unsafe {
                    let handle = OpenProcess(
                        PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                        0,
                        process.pid().as_u32(),
                    );
                    if !handle.is_null() {
                        if TerminateProcess(handle, 1) != 0 {
                            WaitForSingleObject(handle, 5_000);
                        }
                        CloseHandle(handle);
                    }
                }
            }
        }
    }
    let _ = child.wait();
}

fn schedule_http_health_check(running: &mut RunningProcess, url: String, now: Instant) {
    if running.http_health_receiver.is_some() {
        return;
    }
    let target_changed = running
        .http_health
        .as_ref()
        .is_none_or(|health| health.url != url);
    let interval_elapsed = running
        .last_http_health_check
        .is_none_or(|last_check| now.duration_since(last_check) >= HTTP_HEALTH_CHECK_INTERVAL);
    if !target_changed && !interval_elapsed {
        return;
    }
    if target_changed {
        running.http_health = None;
    }
    running.last_http_health_check = Some(now);
    let (sender, receiver) = mpsc::channel();
    running.http_health_receiver = Some(receiver);
    std::thread::spawn(move || {
        let _ = sender.send(probe_http_health(url));
    });
}

fn probe_http_health(url: String) -> HttpHealthCheckResult {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_HEALTH_CHECK_TIMEOUT))
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();
    let started_at = Instant::now();
    let status = match agent
        .get(&url)
        .header("User-Agent", "LocalCodePilot-Health-Check")
        .call()
    {
        Ok(response) => {
            classify_http_health(response.status().as_u16(), started_at.elapsed().as_millis())
        }
        Err(error) => HttpHealthStatus::Unreachable {
            error: error.to_string(),
        },
    };
    HttpHealthCheckResult { url, status }
}

fn classify_http_health(status_code: u16, response_time_ms: u128) -> HttpHealthStatus {
    if (200..400).contains(&status_code) {
        HttpHealthStatus::Healthy {
            status_code,
            response_time_ms,
        }
    } else {
        HttpHealthStatus::Attention {
            status_code,
            response_time_ms,
        }
    }
}

fn http_health_display(status: &HttpHealthStatus) -> (String, Color32) {
    match status {
        HttpHealthStatus::Healthy {
            status_code,
            response_time_ms,
        } => (
            format!("HTTP {status_code} · {response_time_ms} ms"),
            theme::SUCCESS,
        ),
        HttpHealthStatus::Attention {
            status_code,
            response_time_ms,
        } => (
            format!("HTTP {status_code} · {response_time_ms} ms · requer atenção"),
            Color32::from_rgb(255, 205, 75),
        ),
        HttpHealthStatus::Unreachable { error } => (
            format!("HTTP sem resposta · {error}"),
            Color32::from_rgb(235, 87, 87),
        ),
    }
}

fn project_process_ids(
    processes: &[ProjectProcess],
    project_path: &Path,
    active_only: bool,
) -> Vec<String> {
    processes
        .iter()
        .filter(|process| process.project_path == project_path)
        .filter(|process| {
            !active_only
                || matches!(
                    process.state,
                    ProcessState::Running | ProcessState::Starting
                )
        })
        .filter(|process| {
            active_only
                || !matches!(
                    process.state,
                    ProcessState::Running | ProcessState::Starting
                )
        })
        .map(|process| process.id.clone())
        .collect()
}

fn process_matches_search(
    process: &ProjectProcess,
    project: Option<&Project>,
    query: &str,
) -> bool {
    query.is_empty()
        || process.project_name.to_lowercase().contains(query)
        || process.name.to_lowercase().contains(query)
        || process.command_line().to_lowercase().contains(query)
        || process
            .expected_port
            .is_some_and(|port| port.value().to_string().contains(query))
        || process
            .project_path
            .to_string_lossy()
            .to_lowercase()
            .contains(query)
        || process
            .working_directory
            .to_string_lossy()
            .to_lowercase()
            .contains(query)
        || project.is_some_and(|project| project.display_stack().to_lowercase().contains(query))
}

/// Collects the answer of a listener probe, or starts one every few seconds. Prefers the port
/// of an address the process printed, and skips debugger ports that are not the site.
fn probe_listening_port(running: &mut RunningProcess, now: Instant) -> Option<Port> {
    if let Some(receiver) = &running.listener_probe {
        match receiver.try_recv() {
            Ok(ports) => {
                running.listener_probe = None;
                return choose_listening_port(&ports, &running.urls);
            }
            Err(TryRecvError::Disconnected) => running.listener_probe = None,
            Err(TryRecvError::Empty) => return None,
        }
    }
    if running
        .last_listener_probe
        .is_some_and(|last| now.duration_since(last) < LISTENER_PROBE_INTERVAL)
    {
        return None;
    }
    running.last_listener_probe = Some(now);
    let root = running.child.id();
    let (sender, receiver) = mpsc::channel();
    running.listener_probe = Some(receiver);
    std::thread::spawn(move || {
        // Only ports that answer like a web server: tools such as the Gradle daemon listen
        // on ports of their own before the site is up.
        let ports = listening_ports(root)
            .into_iter()
            .filter(|port| answers_http(*port))
            .collect::<Vec<_>>();
        let _ = sender.send(ports);
    });
    None
}

/// Node (9229), Java (5005) and live-reload (35729) debug ports are not the site.
fn choose_listening_port(ports: &[Port], printed: &[LocalServerUrl]) -> Option<Port> {
    const DEBUG_PORTS: [u16; 4] = [5005, 9229, 9230, 35729];
    printed
        .iter()
        .rev()
        .map(LocalServerUrl::port)
        .find(|port| ports.contains(port))
        .or_else(|| {
            ports
                .iter()
                .copied()
                .find(|port| !DEBUG_PORTS.contains(&port.value()))
        })
}

fn process_exposes_application_url(project: &Project, process: &ProjectProcess) -> bool {
    // A Flutter app for the desktop opens its own window; the ports it listens on belong to
    // the debugger, not to a site.
    if process.program.eq_ignore_ascii_case("flutter")
        && process.args.windows(2).any(|pair| {
            pair[0] == "-d" && matches!(pair[1].as_str(), "windows" | "macos" | "linux")
        })
    {
        return false;
    }
    if project.technologies.contains(&TechnologyKind::Laravel) {
        return process.program.eq_ignore_ascii_case("php")
            && process
                .args
                .first()
                .is_some_and(|argument| argument == "artisan")
            && process
                .args
                .get(1)
                .is_some_and(|argument| argument == "serve");
    }
    if project.technologies.contains(&TechnologyKind::Lumen) {
        return process.program.eq_ignore_ascii_case("php")
            && process
                .args
                .first()
                .is_some_and(|argument| argument == "-S");
    }
    true
}

fn port_conflict_details(conflict: &PortConflict) -> String {
    match &conflict.owner {
        Some(owner) => format!(
            "Porta {} ocupada por {} · PID {}",
            conflict.port.value(),
            owner
                .process_name
                .as_deref()
                .unwrap_or("processo desconhecido"),
            owner.process_id
        ),
        None => format!("Porta {} ocupada por outro processo", conflict.port.value()),
    }
}

fn port_conflict_message(process_name: &str, conflict: &PortConflict) -> String {
    format!(
        "Não foi possível iniciar {process_name}: {}.",
        port_conflict_details(conflict).to_lowercase()
    )
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

fn relative_time(timestamp: u64) -> String {
    let elapsed = unix_timestamp().saturating_sub(timestamp);
    match elapsed {
        0..=59 => "agora".into(),
        60..=3_599 => format!("há {} min", elapsed / 60),
        3_600..=86_399 => format!("há {} h", elapsed / 3_600),
        _ => format!("há {} dia(s)", elapsed / 86_400),
    }
}

fn update_versions_line(new_version: &str) -> String {
    format!(
        "Versão atual: {} · Nova versão: {new_version}",
        updates::current_version()
    )
}

/// Erro de atualização em camadas: título e mensagem simples, a ação segura e, sob "Detalhes
/// técnicos", o erro original com um botão de copiar. Retorna `true` quando o usuário pede "Tentar
/// de novo". Na falha de verificação não há tentar de novo: a página oficial vira a ação principal.
fn update_failure_panel(
    ui: &mut egui::Ui,
    failure: &UpdateFailure,
    release_url: Option<&str>,
    id: &str,
) -> bool {
    let mut retry = false;
    ui.label(
        RichText::new(failure.title())
            .strong()
            .color(theme::DANGER)
            .size(12.0),
    );
    ui.label(
        RichText::new(failure.message())
            .color(theme::MUTED)
            .size(11.0),
    );
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let release = release_url.zip(failure.release_page_label());
        if failure.can_retry() {
            if ui.button("Tentar de novo").clicked() {
                retry = true;
            }
            if let Some((url, label)) = release
                && ui.link(label).clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        } else if let Some((url, label)) = release
            && ui
                .add(egui::Button::new(label).fill(theme::PRIMARY.gamma_multiply(0.72)))
                .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    });
    let details_key = egui::Id::unique(("update-failure-details", id));
    if notice::disclosure(ui, details_key, "Detalhes técnicos", false) {
        ui.label(
            RichText::new(&failure.technical)
                .monospace()
                .color(theme::MUTED)
                .size(10.0),
        );
        if ui.button("Copiar erro técnico").clicked() {
            ui.ctx().copy_text(failure.technical.clone());
        }
    }
    retry
}

fn process_state_key(state: ProcessState) -> &'static str {
    match state {
        ProcessState::Stopped => "stopped",
        ProcessState::Completed => "completed",
        ProcessState::Starting => "starting",
        ProcessState::Running => "running",
        ProcessState::Failed => "failed",
    }
}

fn service_history_status(status: &str) -> &'static str {
    match status {
        "starting" => "inicialização interrompida",
        "running" => "executado com sucesso",
        "failed" => "falhou",
        "completed" => "concluído com sucesso",
        _ => "finalizado",
    }
}

fn process_state_display(state: ProcessState) -> (&'static str, Color32) {
    match state {
        // Only the four states of the fixed vocabulary (T041, D-01). A command that ended on its
        // own is Parado; one that failed is Com problema, with the reason under the row.
        ProcessState::Stopped | ProcessState::Completed => ("Parado", theme::MUTED),
        ProcessState::Starting => ("Iniciando", theme::PRIMARY),
        ProcessState::Running => ("Rodando", theme::SUCCESS),
        ProcessState::Failed => ("Com problema", theme::WARNING),
    }
}

fn inspect_project_environment(
    project: &Project,
    processes: &[ProjectProcess],
    environment_path: Option<&OsStr>,
) -> ProjectEnvironment {
    let runtime_inventory = inspect_runtime_inventory(environment_path);
    inspect_project_environment_with_inventory(
        project,
        processes,
        environment_path,
        &runtime_inventory,
    )
}

fn inspect_runtime_inventory(environment_path: Option<&OsStr>) -> RuntimeInventory {
    RuntimeInventory {
        node: inspect_program("node", &["--version"], environment_path),
        python: inspect_program("python", &["--version"], environment_path),
        php: inspect_program(
            "php",
            &["-r", "echo PHP_VERSION, PHP_EOL;"],
            environment_path,
        ),
        java: inspect_program("java", &["-version"], environment_path),
        go: inspect_program("go", &["version"], environment_path),
        dart: inspect_program("dart", &["--version"], environment_path),
        babashka: inspect_program("bb", &["--version"], environment_path),
        stack: inspect_program("stack", &["--version"], environment_path),
        zig: inspect_program("zig", &["version"], environment_path),
        php_extensions: inspect_php_extensions(environment_path),
    }
}

fn inspect_project_environment_with_inventory(
    project: &Project,
    processes: &[ProjectProcess],
    environment_path: Option<&OsStr>,
    runtime_inventory: &RuntimeInventory,
) -> ProjectEnvironment {
    let project_processes: Vec<_> = processes
        .iter()
        .filter(|process| process.project_path == project.path)
        .collect();
    let mut missing_programs = Vec::new();
    let mut missing_dependencies = Vec::new();
    let mut install_steps = Vec::new();
    let mut required_php_extensions = project_processes
        .iter()
        .map(|process| process.working_directory.as_path())
        .chain(std::iter::once(project.path.as_path()))
        .flat_map(|directory| detect_php_extensions(directory, &project.path))
        .collect::<Vec<_>>();
    required_php_extensions.sort();
    required_php_extensions.dedup();
    let missing_php_extensions = required_php_extensions
        .into_iter()
        .filter(|extension| !runtime_inventory.php_extensions.contains(extension))
        .collect::<Vec<_>>();
    let mut runtime_requirements = Vec::new();
    for directory in project_processes
        .iter()
        .map(|process| process.working_directory.as_path())
        .chain(std::iter::once(project.path.as_path()))
    {
        let Some(mut requirement) = detect_node_requirement(directory, &project.path) else {
            continue;
        };
        if runtime_requirements
            .iter()
            .any(|existing: &RuntimeRequirement| {
                existing.version == requirement.version && existing.source == requirement.source
            })
        {
            continue;
        }
        requirement.status =
            runtime_requirement_status(&requirement, runtime_inventory.node.as_ref());
        runtime_requirements.push(requirement);
    }
    for directory in project_processes
        .iter()
        .map(|process| process.working_directory.as_path())
        .chain(std::iter::once(project.path.as_path()))
    {
        for (detected, inventory) in [
            (
                detect_python_requirement(directory, &project.path),
                runtime_inventory.python.as_ref(),
            ),
            (
                detect_php_requirement(directory, &project.path),
                runtime_inventory.php.as_ref(),
            ),
            (
                detect_java_requirement(directory, &project.path),
                runtime_inventory.java.as_ref(),
            ),
            (
                detect_go_requirement(directory, &project.path),
                runtime_inventory.go.as_ref(),
            ),
            (
                detect_dart_requirement(directory, &project.path),
                runtime_inventory.dart.as_ref(),
            ),
            (
                detect_clojure_requirement(directory, &project.path),
                runtime_inventory.babashka.as_ref(),
            ),
            (
                detect_clojure_java_requirement(directory, &project.path),
                runtime_inventory.java.as_ref(),
            ),
            (
                detect_haskell_requirement(directory, &project.path),
                runtime_inventory.stack.as_ref(),
            ),
            (
                detect_zig_requirement(directory, &project.path),
                runtime_inventory.zig.as_ref(),
            ),
        ] {
            let Some(mut requirement) = detected else {
                continue;
            };
            if runtime_requirements
                .iter()
                .any(|existing: &RuntimeRequirement| {
                    existing.runtime == requirement.runtime
                        && existing.version == requirement.version
                        && existing.source == requirement.source
                })
            {
                continue;
            }
            requirement.status = runtime_requirement_status(&requirement, inventory);
            runtime_requirements.push(requirement);
        }
    }
    let laravel_constraint = project_processes
        .iter()
        .map(|process| process.working_directory.as_path())
        .chain(std::iter::once(project.path.as_path()))
        .find_map(read_laravel_constraint);

    for process in &project_processes {
        let programs = if process.prepare.is_empty() {
            vec![process.program.clone()]
        } else {
            process
                .prepare
                .iter()
                .map(|step| step.program.clone())
                .collect()
        };
        for program in programs {
            // MSBuild comes with the C/C++ Build Tools: a missing one is a missing compiler.
            if is_msbuild(&program) {
                continue;
            }
            if find_executable(&program, environment_path).is_none()
                && !missing_programs.contains(&program)
            {
                missing_programs.push(program);
            }
        }

        let uses_node = matches!(process.program.as_str(), "npm" | "pnpm" | "yarn" | "bun");
        let missing_node_dependencies = uses_node
            && node_project_needs_dependencies(&process.working_directory)
            && !has_node_dependencies(&process.working_directory, &project.path);
        if missing_node_dependencies {
            if !missing_dependencies.iter().any(|item| item == "Node.js") {
                missing_dependencies.push("Node.js".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == process.program
                    && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: format!("dependências Node.js com {}", process.program),
                    program: process.program.clone(),
                    args: vec!["install".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        let uses_python = process.program == "python"
            || process.program.ends_with("python.exe")
            || process.program.ends_with("/python");
        let requirements_file = process.working_directory.join("requirements.txt");
        let pyproject_file = process.working_directory.join("pyproject.toml");
        let virtual_python = if cfg!(windows) {
            process
                .working_directory
                .join(".venv")
                .join("Scripts")
                .join("python.exe")
        } else {
            process
                .working_directory
                .join(".venv")
                .join("bin")
                .join("python")
        };
        if uses_python
            && (requirements_file.is_file() || pyproject_file.is_file())
            && !virtual_python.is_file()
        {
            if !missing_dependencies.iter().any(|item| item == "Python") {
                missing_dependencies.push("Python".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.label == "ambiente virtual Python"
                    && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: "ambiente virtual Python".into(),
                    program: "python".into(),
                    args: vec!["-m".into(), "venv".into(), ".venv".into()],
                    working_directory: process.working_directory.clone(),
                });
                let args = if requirements_file.is_file() {
                    vec![
                        "-m".into(),
                        "pip".into(),
                        "install".into(),
                        "-r".into(),
                        "requirements.txt".into(),
                    ]
                } else {
                    vec![
                        "-m".into(),
                        "pip".into(),
                        "install".into(),
                        "-e".into(),
                        ".".into(),
                    ]
                };
                install_steps.push(DependencyInstall {
                    label: "dependências Python na .venv".into(),
                    program: virtual_python.to_string_lossy().into_owned(),
                    args,
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        // Stack keeps its build in `.stack-work`; before the first build it also downloads the
        // GHC compiler, which takes a while, so it happens here and not on "Iniciar".
        if process.program == "stack" && !process.working_directory.join(".stack-work").is_dir() {
            if !missing_dependencies
                .iter()
                .any(|item| item == "Haskell (Stack)")
            {
                missing_dependencies.push("Haskell (Stack)".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == "stack" && step.working_directory == process.working_directory
            }) {
                for (label, args) in [
                    (
                        "compilador GHC do projeto (stack setup)",
                        vec!["setup".into()],
                    ),
                    ("dependências Haskell (stack build)", vec!["build".into()]),
                ] {
                    install_steps.push(DependencyInstall {
                        label: label.into(),
                        program: "stack".into(),
                        args,
                        working_directory: process.working_directory.clone(),
                    });
                }
            }
        }

        // Mix keeps the project's dependencies in `deps`.
        if process.program == "mix"
            && process.working_directory.join("mix.exs").is_file()
            && !process.working_directory.join("deps").is_dir()
        {
            if !missing_dependencies
                .iter()
                .any(|item| item == "Elixir (Mix)")
            {
                missing_dependencies.push("Elixir (Mix)".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == "mix" && step.working_directory == process.working_directory
            }) {
                // A fresh Elixir has no Hex or Rebar, and `deps.get` would stop to ask for
                // them; each step does nothing when they are already there.
                for (label, tool) in [
                    ("gerenciador de pacotes Hex", "local.hex"),
                    ("ferramenta de build Rebar", "local.rebar"),
                ] {
                    install_steps.push(DependencyInstall {
                        label: label.into(),
                        program: "mix".into(),
                        args: vec![tool.into(), "--force".into(), "--if-missing".into()],
                        working_directory: process.working_directory.clone(),
                    });
                }
                install_steps.push(DependencyInstall {
                    label: "dependências Elixir (mix deps.get)".into(),
                    program: "mix".into(),
                    args: vec!["deps.get".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        // Ruby gems go to the project's vendor/bundle, so a missing folder means they are not
        // installed yet, like Composer's vendor.
        let uses_bundler = matches!(process.program.as_str(), "ruby" | "bundle" | "rackup")
            && process.working_directory.join("Gemfile").is_file();
        if uses_bundler
            && !process
                .working_directory
                .join("vendor")
                .join("bundle")
                .is_dir()
        {
            if !missing_dependencies
                .iter()
                .any(|item| item == "Ruby (Bundler)")
            {
                missing_dependencies.push("Ruby (Bundler)".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == "bundle" && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: "Bundler na pasta do projeto (gems em vendor/bundle)".into(),
                    program: "bundle".into(),
                    args: ["config", "set", "--local", "path", "vendor/bundle"]
                        .map(str::to_owned)
                        .to_vec(),
                    working_directory: process.working_directory.clone(),
                });
                install_steps.push(DependencyInstall {
                    label: "dependências Ruby (bundle install)".into(),
                    program: "bundle".into(),
                    args: vec!["install".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        let uses_composer = process.program == "composer"
            || (process.program == "php"
                && process.working_directory.join("composer.json").is_file());
        let missing_composer_dependencies = uses_composer
            && !has_dependency_directory(&process.working_directory, &project.path, "vendor");
        if missing_composer_dependencies {
            if !missing_dependencies.iter().any(|item| item == "Composer") {
                missing_dependencies.push("Composer".to_owned());
            }
            if find_executable("composer", environment_path).is_none()
                && !missing_programs.iter().any(|item| item == "composer")
            {
                missing_programs.push("composer".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == "composer" && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: "dependências Composer".into(),
                    program: "composer".into(),
                    args: vec!["install".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        // A cloned Laravel project has `.env.example` but no `.env`, and answers every page with
        // an error until it has one with an application key. The key needs `vendor`, so these
        // steps come after Composer.
        let serves_laravel = process.program == "php"
            && process
                .args
                .first()
                .is_some_and(|argument| argument == "artisan");
        let directory = &process.working_directory;
        // Lumen serves with `php -S` from its root and has no `key:generate`: only the copy.
        let serves_lumen = process.program == "php"
            && process
                .args
                .first()
                .is_some_and(|argument| argument == "-S")
            && directory.join("artisan").is_file();
        if (serves_laravel || serves_lumen)
            && directory.join(".env.example").is_file()
            && !directory.join(".env").is_file()
            && !install_steps.iter().any(|step: &DependencyInstall| {
                step.args.first().is_some_and(|argument| argument == "-r")
                    && step.working_directory == *directory
            })
        {
            let framework = if serves_laravel { "Laravel" } else { "Lumen" };
            let configuration = format!("configuração do {framework}");
            if !missing_dependencies.contains(&configuration) {
                missing_dependencies.push(configuration);
            }
            install_steps.push(DependencyInstall {
                label: "Criar o arquivo .env a partir de .env.example".into(),
                program: "php".into(),
                args: vec!["-r".into(), "copy('.env.example', '.env');".into()],
                working_directory: directory.clone(),
            });
        }
        if serves_laravel
            && directory.join(".env.example").is_file()
            && !directory.join(".env").is_file()
            && !install_steps.iter().any(|step: &DependencyInstall| {
                step.args
                    .get(1)
                    .is_some_and(|argument| argument == "key:generate")
                    && step.working_directory == *directory
            })
        {
            install_steps.push(DependencyInstall {
                label: "Gerar a chave da aplicação Laravel (APP_KEY)".into(),
                program: "php".into(),
                args: vec!["artisan".into(), "key:generate".into(), "--ansi".into()],
                working_directory: directory.clone(),
            });
            // New projects keep sessions, cache and jobs in SQLite: without tables every page
            // fails with "no such table". The database is new here, so nothing is lost.
            if fs::read_to_string(directory.join(".env.example")).is_ok_and(|example| {
                example
                    .lines()
                    .any(|line| line.trim() == "DB_CONNECTION=sqlite")
            }) {
                install_steps.push(DependencyInstall {
                    label: "Criar as tabelas do banco SQLite (php artisan migrate)".into(),
                    program: "php".into(),
                    args: vec![
                        "artisan".into(),
                        "migrate".into(),
                        "--force".into(),
                        "--no-interaction".into(),
                    ],
                    working_directory: directory.clone(),
                });
            }
        }

        let uses_pub = matches!(process.program.as_str(), "dart" | "flutter");
        let missing_pub_dependencies = uses_pub
            && process.working_directory.join("pubspec.yaml").is_file()
            && !process
                .working_directory
                .join(".dart_tool")
                .join("package_config.json")
                .is_file();
        if missing_pub_dependencies {
            let dependency_name = if process.program == "flutter" {
                "Flutter"
            } else {
                "Dart"
            };
            if !missing_dependencies
                .iter()
                .any(|item| item == dependency_name)
            {
                missing_dependencies.push(dependency_name.to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == process.program
                    && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: format!("dependências {dependency_name}"),
                    program: process.program.clone(),
                    args: vec!["pub".into(), "get".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }
    }

    missing_programs.sort();
    missing_dependencies.sort();
    let databases = detect_database_requirements(&project.path)
        .into_iter()
        .map(|database| {
            let available = if database.engine == DatabaseEngine::Sqlite {
                probe_sqlite_database(&database, &project.path)
            } else {
                probe_local_tcp(&database)
            };
            // Only a server that answers is logged into; nothing to test on a closed port.
            let connection = (available == Some(true))
                .then(|| {
                    test_connection(
                        &database,
                        &read_credentials(&database),
                        DATABASE_LOGIN_TIMEOUT,
                    )
                })
                .flatten();
            let managed = managed_info(&database);
            DatabaseStatus {
                requirement: database,
                available,
                connection,
                managed,
            }
        })
        .collect();
    let missing_compiler = project_processes
        .iter()
        .any(|process| compiles_cpp(process))
        && !localcodepilot_runtime::build_languages::cpp_compiler_available(environment_path);
    if missing_compiler && cfg!(target_os = "macos") {
        // make comes with the Apple command line tools.
        missing_programs.retain(|program| program != "make");
    }
    ProjectEnvironment {
        command_count: project_processes.len(),
        missing_programs,
        missing_compiler,
        missing_dependencies,
        install_steps,
        runtime_requirements,
        missing_php_extensions,
        laravel_constraint,
        databases,
        manifest_errors: manifest_errors(&project.path),
        ambiguous_entry: localcodepilot_runtime::entry_languages::ambiguous_entries(project),
        detected_commands: project_processes
            .iter()
            .map(|process| {
                let folder = process
                    .working_directory
                    .strip_prefix(&project.path)
                    .ok()
                    .filter(|relative| !relative.as_os_str().is_empty())
                    .map_or_else(
                        || "pasta do projeto".to_owned(),
                        |relative| relative.display().to_string(),
                    );
                // Compile steps come first, as the confirmation shows them (T028.02).
                let command = process
                    .prepare
                    .iter()
                    .map(localcodepilot_core::processes::PrepareStep::command_line)
                    .chain(std::iter::once(process.command_line()))
                    .collect::<Vec<_>>()
                    .join(" → ");
                (process.name.clone(), command, folder)
            })
            .collect(),
    }
}

/// JSON manifests in the project folder that exist but are not valid JSON. Without this the
/// project only shows that nothing can be started, with no reason.
fn manifest_errors(project_path: &Path) -> Vec<String> {
    ["package.json", "composer.json"]
        .into_iter()
        .filter_map(|name| {
            let contents = fs::read_to_string(project_path.join(name)).ok()?;
            let error = serde_json::from_str::<serde_json::Value>(&contents).err()?;
            Some(format!("{name} inválido (linha {})", error.line()))
        })
        .collect()
}

fn inspect_php_extensions(environment_path: Option<&OsStr>) -> HashSet<String> {
    let args = vec!["-m".to_owned()];
    let Ok(output) = installation_command("php", &args, environment_path)
        .and_then(|mut command| command.output().map_err(|error| error.to_string()))
    else {
        return HashSet::new();
    };
    if !output.status.success() {
        return HashSet::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('['))
        .map(|line| line.to_ascii_lowercase().replace('-', "_"))
        .collect()
}

fn runtime_requirement_status(
    requirement: &RuntimeRequirement,
    inventory: Option<&ProgramInventory>,
) -> RequirementStatus {
    match inventory {
        Some(inventory)
            if requirement.version.recommended
                || runtime_version_matches(&requirement.version.value, &inventory.version)
                    != Some(false) =>
        {
            RequirementStatus::Available {
                version: inventory.version.clone(),
                path: inventory.path.clone(),
            }
        }
        Some(inventory) => RequirementStatus::Incompatible {
            installed_version: inventory.version.clone(),
            required_version: requirement.version.value.clone(),
            path: inventory.path.clone(),
        },
        None => RequirementStatus::Missing,
    }
}

fn read_laravel_constraint(directory: &Path) -> Option<String> {
    let contents = fs::read_to_string(directory.join("composer.json")).ok()?;
    let document: serde_json::Value = serde_json::from_str(&contents).ok()?;
    document
        .get("require")?
        .get("laravel/framework")?
        .as_str()
        .map(str::to_owned)
}

fn laravel_major(constraint: &str) -> Option<u64> {
    constraint
        .split(|character: char| !character.is_ascii_digit())
        .find(|part| !part.is_empty())?
        .parse()
        .ok()
}

fn node_project_needs_dependencies(directory: &Path) -> bool {
    let manifest = directory.join("package.json");
    if !manifest.is_file() {
        return false;
    }
    let Some(document) = fs::read_to_string(manifest)
        .ok()
        .and_then(|contents| serde_json::from_str::<serde_json::Value>(&contents).ok())
    else {
        return true;
    };
    document.get("workspaces").is_some()
        || [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ]
        .iter()
        .any(|key| {
            document
                .get(*key)
                .and_then(serde_json::Value::as_object)
                .is_some_and(|items| !items.is_empty())
        })
}

fn has_node_dependencies(directory: &Path, project_root: &Path) -> bool {
    has_dependency_directory(directory, project_root, "node_modules")
        || has_dependency_file(directory, project_root, ".pnp.cjs")
        || has_dependency_file(directory, project_root, ".pnp.js")
        || has_dependency_file(directory, project_root, ".yarn/install-state.gz")
}

fn has_dependency_directory(directory: &Path, project_root: &Path, name: &str) -> bool {
    has_project_ancestor_entry(directory, project_root, name, Path::is_dir)
}

fn has_dependency_file(directory: &Path, project_root: &Path, name: &str) -> bool {
    has_project_ancestor_entry(directory, project_root, name, Path::is_file)
}

fn has_project_ancestor_entry(
    directory: &Path,
    project_root: &Path,
    name: &str,
    matches: impl Fn(&Path) -> bool,
) -> bool {
    let mut current = Some(directory);
    while let Some(path) = current {
        if !path.starts_with(project_root) {
            break;
        }
        if matches(&path.join(name)) {
            return true;
        }
        if path == project_root {
            break;
        }
        current = path.parent();
    }
    false
}

fn is_localcodepilot_qa_project(path: &Path) -> bool {
    let normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    normalized.contains("/localcodepilot/qa/")
        || normalized.contains("/localcodepilot/tests/fixtures/")
}

fn current_username() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "Usuário".to_owned())
}

fn initials_from_username(username: &str) -> String {
    let username = username.trim();
    let words: Vec<_> = username.split_whitespace().collect();
    let initials: String = if words.len() >= 2 {
        words
            .iter()
            .take(2)
            .filter_map(|word| word.chars().next())
            .flat_map(char::to_uppercase)
            .collect()
    } else {
        username
            .chars()
            .take(2)
            .flat_map(char::to_uppercase)
            .collect()
    };

    if initials.is_empty() {
        "?".to_owned()
    } else {
        initials
    }
}

fn open_in_vscode(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let mut candidates = Vec::new();
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local_app_data)
                    .join("Programs")
                    .join("Microsoft VS Code")
                    .join("Code.exe"),
            );
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            candidates.push(
                PathBuf::from(program_files)
                    .join("Microsoft VS Code")
                    .join("Code.exe"),
            );
        }
        if let Some(executable) = candidates.into_iter().find(|candidate| candidate.is_file()) {
            return Command::new(executable)
                .arg(plain_path(path))
                .spawn()
                .map(|_| ())
                .map_err(|error| format!("Não foi possível abrir o VS Code: {error}"));
        }
    }

    let mut command = Command::new(if cfg!(windows) { "code.cmd" } else { "code" });
    configure_background_command(&mut command);
    command
        .arg(plain_path(path))
        .spawn()
        .map(|_| ())
        .map_err(|_| {
            "VS Code não encontrado. Instale-o ou adicione o comando 'code' ao PATH.".into()
        })
}

fn runtime_badge(ui: &mut egui::Ui, label: &str, color: Color32) {
    Frame::new()
        .fill(color.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.55)))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(label).color(color).strong().size(12.0));
        });
}

fn runtime_color(runtime: RuntimeKind) -> Color32 {
    match runtime {
        RuntimeKind::Rust => Color32::from_rgb(244, 125, 76),
        RuntimeKind::Node => Color32::from_rgb(104, 190, 101),
        RuntimeKind::Php => Color32::from_rgb(137, 147, 210),
        RuntimeKind::Python => Color32::from_rgb(255, 205, 75),
        RuntimeKind::Java => Color32::from_rgb(237, 79, 63),
        RuntimeKind::Go => Color32::from_rgb(0, 173, 216),
        RuntimeKind::Dart => Color32::from_rgb(0, 180, 171),
        RuntimeKind::Flutter => Color32::from_rgb(84, 197, 248),
        RuntimeKind::Dotnet => Color32::from_rgb(162, 125, 230),
        RuntimeKind::Ruby => Color32::from_rgb(224, 76, 76),
        RuntimeKind::Kotlin => Color32::from_rgb(169, 123, 255),
        RuntimeKind::Elixir => Color32::from_rgb(155, 111, 191),
        RuntimeKind::Deno => Color32::from_rgb(112, 255, 175),
        RuntimeKind::Cpp => Color32::from_rgb(101, 154, 210),
        RuntimeKind::Swift => Color32::from_rgb(240, 81, 56),
        RuntimeKind::Scala => Color32::from_rgb(220, 50, 47),
        RuntimeKind::Clojure => Color32::from_rgb(99, 177, 50),
        RuntimeKind::Haskell => Color32::from_rgb(140, 120, 200),
        RuntimeKind::Perl => Color32::from_rgb(57, 69, 126).gamma_multiply(1.8),
        RuntimeKind::Lua => Color32::from_rgb(80, 110, 230),
        RuntimeKind::R => Color32::from_rgb(39, 109, 195).gamma_multiply(1.4),
        RuntimeKind::Julia => Color32::from_rgb(149, 88, 178),
        RuntimeKind::Zig => Color32::from_rgb(247, 164, 29),
    }
}

fn project_count_text(count: usize) -> String {
    if count == 1 {
        "1 projeto".into()
    } else {
        format!("{count} projetos")
    }
}

fn scan_roots_text(count: usize) -> String {
    if count == 1 {
        "Ver 1 pasta examinada".into()
    } else {
        format!("Ver {count} pastas examinadas")
    }
}

/// Who listens on the port reserved for a running project.
#[derive(Debug, PartialEq, Eq)]
enum PortListener {
    /// The project's process or a child. `None` when the system did not report the owner
    /// (macOS, Linux, or `netstat` failing on Windows): the port is then taken at face value,
    /// without confirmation.
    Project(Option<u32>),
    Foreign(PortOwner),
    None,
}

/// A listener already confirmed as the project's. The start time tells it apart from a later
/// process that got the same PID after it exited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VerifiedListener {
    process_id: u32,
    started_at: Option<u64>,
}

/// Whether `process_id` is still the confirmed listener: same PID and same start time. Without
/// a start time, the earlier confirmation is not reused.
fn still_verified(
    verified: Option<VerifiedListener>,
    process_id: u32,
    started_at: impl Fn(u32) -> Option<u64>,
) -> bool {
    verified.is_some_and(|verified| {
        verified.process_id == process_id
            && verified.started_at.is_some()
            && started_at(process_id) == verified.started_at
    })
}

fn port_listener(
    availability: PortAvailability,
    verified: Option<VerifiedListener>,
    project_process: u32,
    descends_from: impl Fn(u32, u32) -> bool,
    started_at: impl Fn(u32) -> Option<u64>,
) -> PortListener {
    match availability {
        PortAvailability::Available => PortListener::None,
        PortAvailability::Occupied { owner: None } => {
            PortListener::Project(verified.map(|verified| verified.process_id))
        }
        PortAvailability::Occupied { owner: Some(owner) } => {
            if still_verified(verified, owner.process_id, started_at)
                || descends_from(owner.process_id, project_process)
            {
                PortListener::Project(Some(owner.process_id))
            } else {
                PortListener::Foreign(owner)
            }
        }
    }
}

/// Log line naming the program that holds the port reserved for a project.
fn port_owner_detail(port: Port, owner: &PortOwner) -> String {
    match &owner.process_name {
        Some(name) => format!(
            "A porta {} está em uso por {name} (PID {}), que não pertence a este projeto.",
            port.value(),
            owner.process_id
        ),
        None => format!(
            "A porta {} está em uso pelo PID {}, que não pertence a este projeto.",
            port.value(),
            owner.process_id
        ),
    }
}

/// Words of a label that starts with an icon glyph, for assistive technologies.
pub(crate) fn words(text: &str) -> &str {
    text.trim_start_matches(|c: char| !c.is_alphanumeric())
}

/// Announces a button or link by its words only; the icon glyph would be read as noise.
pub(crate) fn announced(response: egui::Response, role: egui::Role, text: &str) -> egui::Response {
    let enabled = response.enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(role, enabled, words(text)));
    response
}

/// Width a button needs for `text`, to lay buttons out right-aligned in reading order.
fn button_width(ui: &egui::Ui, text: &str) -> f32 {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    galley.size().x + 2.0 * ui.spacing().button_padding.x
}

/// Why "Adicionar pasta" and "Atualizar" wait (T039.03, CA-9): up to three running
/// projects by name, then how many more.
fn folder_lock_sentence(names: &[String]) -> String {
    let shown = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    match names.len() {
        0 => "Não é possível alterar as pastas enquanto houver projetos rodando.".to_owned(),
        1..=3 => {
            format!("Não é possível alterar as pastas enquanto houver projetos rodando: {shown}.")
        }
        count => format!(
            "Não é possível alterar as pastas enquanto houver projetos rodando: {shown}, e mais {}.",
            count - 3
        ),
    }
}

/// Gives a search field without a visible label a name for assistive technologies.
pub(crate) fn name_search_field(response: &egui::Response, name: &str, value: &str) {
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::text_edit(true, value, value, "");
        info.label = Some(name.to_owned());
        info
    });
}

/// Sidebar group title; collapsed, only a separator remains.
fn nav_group(ui: &mut egui::Ui, collapsed: bool, title: &str) {
    if collapsed {
        ui.separator();
    } else {
        ui.label(RichText::new(title).color(theme::MUTED).strong().size(11.0));
    }
    ui.add_space(4.0);
}

/// Name read by assistive technologies and shown as the tooltip of a collapsed item.
fn nav_name(label: &str, projects: Option<usize>) -> String {
    match projects {
        Some(1) => format!("{label}, 1 projeto"),
        Some(count) => format!("{label}, {count} projetos"),
        None => label.to_owned(),
    }
}

fn technology_color(technology: TechnologyKind) -> Color32 {
    match technology {
        TechnologyKind::Laravel => Color32::from_rgb(255, 70, 70),
        TechnologyKind::Lumen => Color32::from_rgb(239, 110, 80),
        TechnologyKind::WordPress => Color32::from_rgb(50, 130, 190),
        TechnologyKind::Vue => Color32::from_rgb(66, 184, 131),
        TechnologyKind::React => Color32::from_rgb(97, 218, 251),
        TechnologyKind::TypeScript => Color32::from_rgb(49, 120, 198),
        TechnologyKind::JavaScript => Color32::from_rgb(240, 219, 79),
        TechnologyKind::Flutter => Color32::from_rgb(84, 197, 248),
        TechnologyKind::StaticSite => Color32::from_rgb(70, 180, 140),
        TechnologyKind::Containers => Color32::from_rgb(90, 160, 240),
    }
}

#[cfg(test)]
mod output_tests {
    #[test]
    fn output_lines_keep_utf8_and_do_not_stop_at_other_encodings() {
        assert_eq!(super::decode_output("versão".as_bytes()), "versão");
        // "versão" in code page 850 (Windows consoles in Portuguese) is not UTF-8.
        let oem = super::decode_output(b"vers\xc6o");
        assert!(oem.starts_with("vers") && oem.ends_with('o'));

        let (sender, receiver) = std::sync::mpsc::channel();
        super::spawn_output_reader(
            std::io::Cursor::new(b"um\r\nvers\xc6o\ntr\xc3\xaas\n".to_vec()),
            sender,
        );
        let lines = receiver.iter().collect::<Vec<_>>();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "um");
        assert_eq!(lines[2], "três");
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
