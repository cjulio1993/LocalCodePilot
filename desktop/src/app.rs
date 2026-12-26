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
#[path = "database_password.rs"]
mod database_password;
#[path = "database_ui.rs"]
mod database_ui;
#[path = "databases_tab_ui.rs"]
mod databases_tab_ui;
use database_ui::{DatabaseStatus, managed_info};
#[path = "environment_inspection.rs"]
mod environment_inspection;
use environment_inspection::*;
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
#[path = "pl_language_ui.rs"]
mod pl_language_ui;
#[path = "preparation_support.rs"]
mod preparation_support;
use preparation_support::*;
#[path = "preparation_ui.rs"]
mod preparation_ui;
#[path = "process_runtime.rs"]
mod process_runtime;
#[path = "process_state.rs"]
mod process_state;
#[path = "process_support.rs"]
mod process_support;
use process_support::*;
#[path = "project_groups.rs"]
mod project_groups;
#[path = "project_groups_ui.rs"]
mod project_groups_ui;
#[path = "project_ui.rs"]
mod project_ui;
use process_state::{
    HttpHealthCheckResult, HttpHealthStatus, ManagedProcesses, PortConflict,
    PortTerminationRequest, ProcessFailure, RunningProcess, failure_sentence,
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
        inspect_program, language_package_for, managed_bin_directory, refreshed_environment_path,
    },
    ports::{
        PortAvailability, PortOwner, ProcessSnapshot, answers_http, inspect_tcp_port,
        listener_process_ids, listening_ports, process_descends_from, process_name,
        process_started_at, terminate_process_tree,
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
/// How long a starting process may stay silent without opening its port (T073: the wait is
/// renewed by each log line).
const PROCESS_START_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest wait for the port, from the click on Iniciar. Commands that compile before
/// running (`go run`, `cargo run`...) may use all of it, silent or not (T073).
const PROCESS_START_CEILING: Duration = Duration::from_secs(600);
const PROCESS_START_CHECK_INTERVAL: Duration = Duration::from_millis(500);
const PROCESS_HEALTH_CHECK_INTERVAL: Duration = Duration::from_secs(2);
const PROCESS_PORT_LOSS_GRACE: Duration = Duration::from_secs(6);
/// How often a running process without a known port is asked which ports it listens on.
const LISTENER_PROBE_INTERVAL: Duration = Duration::from_secs(3);
const HTTP_HEALTH_CHECK_INTERVAL: Duration = Duration::from_secs(10);
const HTTP_HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(3);
/// While projects run with nothing new, the interface looks at them this often. It must stay
/// shorter than the checks above, which only run when the interface looks.
const RUNNING_POLL_INTERVAL: Duration = Duration::from_secs(1);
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
    /// The page in the words of the menu, for the slowness log (T064).
    fn spoken_name(self) -> &'static str {
        match self {
            Self::Projects => "Projetos",
            Self::Environment => "Ambiente",
            Self::Help => "Ajuda",
            Self::Settings => "Configurações",
            Self::Project => "página de um projeto",
        }
    }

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
    /// The `.pl` entry has no clear mark of Perl or of Prolog (T088): the card asks unless
    /// the person already chose.
    pl_language_unclear: bool,
    /// The project runs a `.pl` entry file, Perl or Prolog (T088).
    pl_entry: bool,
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
        } else if let Some((language, installs)) = missing_language(&self.missing_programs) {
            // The junior reads what to do without opening "Detalhes". On Windows the app
            // installs most of these languages (T085): "Preparar ambiente" is the action.
            Some(if cfg!(target_os = "windows") && installs {
                format!("Instale {language}")
            } else {
                format!(
                    "O LocalCodePilot ainda não instala {language}. Instale {language} e use Atualizar."
                )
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
                || language_package_for(program).is_some()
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
    /// Perl or Prolog for the project's `.pl` file (T088).
    ChooseLanguage(PathBuf),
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
    /// "Cancelar o preparo" of the project's database (T056).
    CancelDatabasePreparation(PathBuf),
    /// "Alterar dados de conexão" (T040).
    EditConnection(PathBuf),
    /// "Desfazer a alteração" of the access data (T040).
    UndoConnection(PathBuf),
    /// "Testar conexão" of a remote database, in "Detalhes técnicos".
    TestRemoteDatabase(PathBuf),
}

enum DiscoveryEvent {
    /// The projects, the folders where the search stopped (T057) and the folders it could
    /// not read (T060).
    Projects(Vec<Project>, Vec<PathBuf>, Vec<PathBuf>),
    Processes(Vec<ProjectProcess>),
    Environments(HashMap<PathBuf, ProjectEnvironment>),
    /// The PATH as Windows has it now, read off the window's thread (T064).
    EnvironmentPath(Option<OsString>),
    Failed(String),
}

pub struct LocalCodePilot {
    page: Page,
    /// Registro de lentidão (T064): the steps of the frame being drawn.
    frame_clock: Option<crate::slow_frames::FrameClock>,
    /// Until the first frame is drawn: the steps of the opening.
    opening: Option<crate::slow_frames::FrameClock>,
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
    /// "Iniciar" asked for the project's dependencies first: the start goes on once they are
    /// installed, and only then (T054, CA-3).
    start_after_preparation: HashSet<PathBuf>,
    /// "Iniciar" of one process in O que roda, in a project with a database: the project's
    /// checks (database, migrations) run first, then only this process starts (P-3).
    start_only: HashMap<PathBuf, String>,
    dependency_terminal: Option<PathBuf>,
    environment_plan_request: Option<(PathBuf, Receiver<Result<InstallationPlan, String>>)>,
    environment_plan_confirmation: Option<InstallationPlan>,
    /// Project commands waiting for their first-run confirmation (LCP-SEC-001).
    /// Start confirmations waiting, shown one at a time: a second project never replaces the
    /// first one's question.
    command_confirmations: std::collections::VecDeque<command_trust::CommandConfirmation>,
    /// "Ambientes de projetos" being started, by name (T069).
    group_runs: HashMap<String, project_groups::GroupRun>,
    group_windows: project_groups_ui::GroupWindows,
    environment_path: Option<OsString>,
    laravel_migration: Option<LaravelMigration>,
    logo_texture: egui::TextureHandle,
    username: String,
    user_initials: String,
    search: String,
    notification: Option<Notification>,
    scan_roots: Vec<PathBuf>,
    /// Configured folders that were not reachable at the last search (T058).
    unavailable_roots: Vec<PathBuf>,
    /// Folders where "Procurar também nas subpastas" was chosen (T057).
    deep_scan_roots: Vec<PathBuf>,
    /// Folders added by the person where the last search stopped, though their subfolders
    /// hold other projects (T057).
    stopped_roots: Vec<PathBuf>,
    /// Folders the last search could not read: the list may be incomplete (T060).
    unreadable_folders: Vec<PathBuf>,
    scan_root_migration: Option<ScanRootMigration>,
    /// Projects active when a search no longer found them: they stay until stopped (T075).
    outside_search: HashSet<PathBuf>,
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
    /// The project whose `.pl` language is being chosen (T088).
    pl_language_dialog: Option<PathBuf>,
    /// "Limpar histórico de logs?" is open.
    confirm_clear_history: bool,
    /// "Fechar o LocalCodePilot?" is open: closing would stop running projects (#234).
    close_asked: bool,
    /// The person confirmed: the next close request goes through.
    close_confirmed: bool,
    confirm_telemetry_deletion: bool,
}

impl LocalCodePilot {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_update: updates::StartupUpdate) -> Self {
        // Registro de lentidão (T064): the opening, from the launch to the first frame.
        let mut opening = crate::slow_frames::FrameClock::starting_at(crate::slow_frames::launch());
        opening.mark("janela");
        theme::configure(&cc.egui_ctx);
        theme::install_fonts(&cc.egui_ctx);
        opening.mark("fontes");
        let default_source = FilesystemProjectSource::common_locations();
        let (loaded_roots, roots_recovery) = config::load_scan_roots();
        let (saved_roots, scan_root_migration) =
            migrate_scan_roots(loaded_roots, default_source.roots());
        // The folders as configured, those away now included (T058): the search goes only into
        // the reachable ones, and a save never drops the others. A first run keeps only the
        // common folders that exist.
        let scan_roots = saved_roots.unwrap_or_else(|| default_source.roots().to_vec());
        let deep_scan_roots = config::load_deep_scan_roots();
        let source =
            FilesystemProjectSource::new(scan_roots.clone()).with_deep_roots(&deep_scan_roots);
        let unavailable_roots = source.unavailable().to_vec();
        opening.mark("pastas de busca");
        let cached_projects = config::load_project_cache();
        opening.mark("lista guardada");
        // The PATH as Windows has it now comes from PowerShell, which can take seconds on a
        // computer with corporate antivirus: the search reads it, and the window opens with the
        // app's own PATH meanwhile (T064).
        let environment_path: Option<OsString> = None;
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
            true,
            workspace_state.custom_commands.clone(),
            workspace_state.pl_languages.clone(),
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
        opening.mark("estado");
        Self {
            page,
            frame_clock: None,
            opening: Some(opening),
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
            start_after_preparation: HashSet::new(),
            start_only: HashMap::new(),
            dependency_terminal: None,
            environment_plan_request: None,
            environment_plan_confirmation: None,
            command_confirmations: Default::default(),
            group_runs: HashMap::new(),
            group_windows: Default::default(),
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
            unavailable_roots,
            deep_scan_roots,
            stopped_roots: Vec::new(),
            unreadable_folders: Vec::new(),
            scan_root_migration,
            outside_search: HashSet::new(),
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
            pl_language_dialog: None,
            confirm_clear_history: false,
            close_asked: false,
            close_confirmed: false,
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
            Ok(DiscoveryEvent::Projects(projects, stopped, unreadable)) => {
                self.discovery_error = None;
                self.stopped_roots = stopped;
                self.unreadable_folders = unreadable;
                self.notify(format!(
                    "{} projeto(s) encontrado(s) · atualizando diagnósticos...",
                    projects.len()
                ));
                // A project running, starting or compiling stays, even outside the folders
                // searched now; it leaves at a search after it stops (T075).
                let active = self.managed.active_ids();
                let kept = self
                    .projects
                    .iter()
                    .filter(|project| !projects.iter().any(|found| found.path == project.path))
                    .filter(|project| {
                        self.managed.processes.iter().any(|process| {
                            process.project_path == project.path && active.contains(&process.id)
                        })
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                self.outside_search = kept.iter().map(|project| project.path.clone()).collect();
                let mut projects = projects;
                projects.extend(kept);
                self.projects = projects;
                let _ = config::save_project_cache(&self.projects);
                self.refresh_containers(ctx.clone());
            }
            Ok(DiscoveryEvent::Processes(processes)) => {
                self.managed.merge_rescan(processes);
            }
            Ok(DiscoveryEvent::EnvironmentPath(path)) => {
                if path.is_some() {
                    self.environment_path = path;
                }
            }
            Ok(DiscoveryEvent::Environments(mut environments)) => {
                for path in &self.outside_search {
                    if let Some(environment) = self.project_environments.remove(path) {
                        environments.entry(path.clone()).or_insert(environment);
                    }
                }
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

    /// The search over the person's folders, with the choices of "Procurar também nas
    /// subpastas" (T057).
    /// Also notes which configured folders are away now (T058).
    fn project_source(&mut self) -> FilesystemProjectSource {
        let source = FilesystemProjectSource::new(self.scan_roots.clone())
            .with_deep_roots(&self.deep_scan_roots);
        self.unavailable_roots = source.unavailable().to_vec();
        source
    }

    /// "Procurar também nas subpastas": remembered for this folder, then a new search.
    fn search_subfolders_too(&mut self, ctx: &egui::Context, root: PathBuf) {
        if self.discovery.is_some() {
            return;
        }
        if !self.deep_scan_roots.contains(&root) {
            self.deep_scan_roots.push(root.clone());
        }
        self.stopped_roots.retain(|stopped| stopped != &root);
        if let Err(error) = config::save_deep_scan_roots(&self.deep_scan_roots) {
            self.notify(format!(
                "Procurando nas subpastas, mas não foi possível salvar a escolha: {error}"
            ));
        } else {
            self.notify("Procurando projetos nas subpastas...");
        }
        self.forget_database_tests();
        self.discovery = Some(spawn_discovery(
            self.project_source(),
            self.environment_path.clone(),
            self.environment_path.is_none(),
            self.workspace_state.custom_commands.clone(),
            self.workspace_state.pl_languages.clone(),
            ctx.clone(),
        ));
    }

    fn refresh_projects(&mut self, ctx: &egui::Context) {
        if self.discovery.is_some() {
            return;
        }
        self.notify("Atualizando a lista de projetos...");
        self.forget_database_tests();
        // The PATH as Windows has it now: a language installed with the app open (outside
        // it) counts on Atualizar, without reopening the app.
        self.discovery = Some(spawn_discovery(
            self.project_source(),
            self.environment_path.clone(),
            true,
            self.workspace_state.custom_commands.clone(),
            self.workspace_state.pl_languages.clone(),
            ctx.clone(),
        ));
    }

    fn add_scan_root(&mut self, ctx: &egui::Context, path: PathBuf) {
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
            self.project_source(),
            self.environment_path.clone(),
            self.environment_path.is_none(),
            self.workspace_state.custom_commands.clone(),
            self.workspace_state.pl_languages.clone(),
            ctx.clone(),
        ));
    }

    fn remove_scan_root(&mut self, ctx: &egui::Context, path: &Path) {
        self.scan_roots.retain(|root| root != path);
        self.notify(match config::save_scan_roots(&self.scan_roots) {
            Ok(()) => "Pasta removida. Atualizando os projetos...".into(),
            Err(error) => format!("Pasta removida, mas não foi possível salvar: {error}"),
        });
        self.forget_database_tests();
        self.discovery = Some(spawn_discovery(
            self.project_source(),
            self.environment_path.clone(),
            self.environment_path.is_none(),
            self.workspace_state.custom_commands.clone(),
            self.workspace_state.pl_languages.clone(),
            ctx.clone(),
        ));
    }

    fn reset_scan_roots(&mut self, ctx: &egui::Context) {
        self.scan_roots = FilesystemProjectSource::common_locations().roots().to_vec();
        self.notify(match config::save_scan_roots(&self.scan_roots) {
            Ok(()) => "Pastas padrão restauradas. Atualizando os projetos...".into(),
            Err(error) => format!("Pastas restauradas, mas não foi possível salvar: {error}"),
        });
        self.forget_database_tests();
        self.discovery = Some(spawn_discovery(
            self.project_source(),
            self.environment_path.clone(),
            self.environment_path.is_none(),
            self.workspace_state.custom_commands.clone(),
            self.workspace_state.pl_languages.clone(),
            ctx.clone(),
        ));
    }

    fn projects_page(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let scanning = self.discovery.is_some();
        // Folders can change with projects running: the search keeps them (T075).
        let can_change_roots = !scanning;
        let mut add_folder = false;
        let mut refresh = false;
        let mut toggle_roots = false;
        let mut summary = |ui: &mut egui::Ui| {
            ui.label(RichText::new("Projetos").strong().size(theme::TEXT_PAGE));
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
            .action("Ver pastas de busca", true)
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
        // Where the search stopped in a folder of the person's that is a project itself
        // (T057, CA-3); the subfolders are searched only when the person asks.
        let mut search_below = None;
        for root in &self.stopped_roots {
            ui.add_space(6.0);
            let sentence = stopped_root_sentence(root);
            let folder = format!("Pasta: {}", display_path(root));
            let mut details = |ui: &mut egui::Ui| notice::detail_line(ui, &folder);
            let response = notice::Notice::new(egui::Id::unique(("busca-parou", root)), &sentence)
                .action(SEARCH_SUBFOLDERS, can_change_roots)
                .show_response(
                    ui,
                    notice::NoticeParts {
                        resolve: None,
                        details: Some(&mut details),
                    },
                );
            if response.action {
                search_below = Some(root.clone());
            }
        }
        if let Some(root) = search_below {
            self.search_subfolders_too(ctx, root);
        }
        // Folders the search could not read: the list may miss projects (T060, #234).
        if !self.unreadable_folders.is_empty() {
            ui.add_space(6.0);
            let sentence = unreadable_folders_sentence(self.unreadable_folders.len());
            let folders = unreadable_folders_details(&self.unreadable_folders);
            let mut paths = |ui: &mut egui::Ui| notice::detail_line(ui, &folders);
            notice::Notice::new(egui::Id::unique("pastas-nao-examinadas"), &sentence)
                .resolve_label(UNREADABLE_DETAILS)
                .show(
                    ui,
                    notice::NoticeParts {
                        resolve: Some(&mut paths),
                        details: None,
                    },
                );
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
                        let unavailable = self.unavailable_roots.contains(root);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                // A screen reader hears which folder each button removes.
                                let spoken = format!("Remover {}", display_path(root));
                                if announced(
                                    ui.add_enabled(
                                        can_change_roots,
                                        egui::Button::new("Remover").small(),
                                    ),
                                    egui::Role::Button,
                                    &spoken,
                                )
                                .clicked()
                                {
                                    root_to_remove = Some(root.clone());
                                }
                                // T058: in words, not only by color; before the path, so a long
                                // path never cuts it.
                                if unavailable {
                                    ui.label(
                                        RichText::new(ROOT_UNAVAILABLE)
                                            .color(theme::WARNING)
                                            .size(12.0),
                                    );
                                }
                                // A long path is cut to the space left, never widening the page.
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    let path = display_path(root);
                                    let spoken = if unavailable {
                                        format!("{path} — {ROOT_UNAVAILABLE}")
                                    } else {
                                        path.clone()
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&path)
                                                .color(theme::MUTED)
                                                .monospace()
                                                .size(12.0),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&path)
                                    .widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::Label, true, &spoken)
                                    });
                                });
                            });
                        });
                    }
                    if self
                        .scan_roots
                        .iter()
                        .any(|root| self.unavailable_roots.contains(root))
                    {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(ROOT_UNAVAILABLE_HINT)
                                .color(theme::WARNING)
                                .size(12.0),
                        );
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
                // The project's name, state and main action stay in view while its page
                // scrolls, unless the window is too short for that (T051, CA-2).
                let fixed_header = self.page == Page::Project
                    && ui.available_height() >= project_ui::FIXED_HEADER_MIN_HEIGHT;
                if fixed_header {
                    self.project_page(ui, project_ui::PagePart::Header);
                    ui.add_space(8.0);
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    match self.page {
                        Page::Projects => self.projects_page(&ctx, ui),
                        Page::Project => self.project_page(
                            ui,
                            if fixed_header {
                                project_ui::PagePart::Body
                            } else {
                                project_ui::PagePart::All
                            },
                        ),
                        Page::Settings => self.settings_page(ui),
                        Page::Environment => self.environment_page(ui),
                        Page::Help => self.help_page(ui),
                    }
                    self.reveal_focus(ui);
                });
            });
        // Cards and Containers both ask to confirm container actions.
        self.container_confirmation(&ctx);
        self.stop_all_confirmation(&ctx);
        self.show_connection_form(&ctx);
        self.command_dialog(&ctx);
        self.pl_language_dialog(&ctx);
        self.migration_log_window(&ctx);
    }
}

impl LocalCodePilot {
    /// The projects that stop if the app closes now, by name, each once.
    pub(super) fn projects_that_stop_on_close(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .managed
            .processes
            .iter()
            .filter(|process| {
                matches!(
                    process.state,
                    ProcessState::Starting | ProcessState::Running
                )
            })
            .map(|process| process.project_name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Closing the window with projects running asks first, since they stop with the app
    /// (#234). The restart of an update already asked.
    fn close_confirmation(&mut self, root_ui: &mut egui::Ui) {
        let ctx = root_ui.ctx().clone();
        let requested = ctx.input(|input| input.viewport().close_requested());
        if requested && !self.close_confirmed && self.update_session.restart_at.is_none() {
            if self.projects_that_stop_on_close().is_empty() {
                return;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_asked = true;
        }
        if !self.close_asked {
            return;
        }
        let names = self.projects_that_stop_on_close();
        if names.is_empty() {
            self.close_asked = false;
            return;
        }
        let mut consequence = close_consequence(&names);
        // "Parar" must not suggest the Compose services stop too: they do not.
        if self.compose_containers_running() {
            consequence.push_str(" Os containers do Compose continuarão rodando.");
        }
        let choice = components::Confirmation {
            id: "close-app",
            title: "Fechar o LocalCodePilot?",
            consequence: &consequence,
            confirm: "Parar projetos e fechar",
            destructive: false,
        }
        .show(&ctx, |_| {});
        match choice {
            Some(components::Choice::Confirm) => {
                self.close_asked = false;
                self.close_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(components::Choice::Cancel) => self.close_asked = false,
            None => {}
        }
    }

    /// Registro de lentidão (T064): ends a step of the frame being drawn.
    fn mark(&mut self, step: &'static str) {
        if let Some(clock) = self.frame_clock.as_mut() {
            clock.mark(step);
        }
    }

    /// Writes the frame (and, once, the opening) to the log when it was slow.
    fn finish_frame_clock(&mut self) {
        let what = format!(
            "{} · {} projetos",
            self.page.spoken_name(),
            self.projects.len()
        );
        if let Some(clock) = self.frame_clock.take()
            && let Some(line) = clock.report(&what)
        {
            crate::slow_frames::record(&line);
        }
        if let Some(mut opening) = self.opening.take() {
            opening.mark("primeiro quadro");
            if let Some(line) = opening.report(&format!("abertura · {what}")) {
                crate::slow_frames::record(&line);
            }
        }
    }
}

impl eframe::App for LocalCodePilot {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_clock = Some(crate::slow_frames::FrameClock::start());
        self.poll_discovery(ctx);
        self.mark("poll_discovery");
        self.poll_environment_plan();
        self.mark("poll_environment_plan");
        self.poll_dependency_installs(ctx);
        self.mark("poll_dependency_installs");
        self.poll_laravel_migration(ctx);
        self.mark("poll_laravel_migration");
        self.poll_processes(ctx);
        self.mark("poll_processes");
        self.poll_builds(ctx);
        self.mark("poll_builds");
        self.poll_update_check();
        self.mark("poll_update_check");
        self.poll_update_install(ctx);
        self.mark("poll_update_install");
        self.poll_migrations();
        self.mark("poll_migrations");
        self.poll_containers(ctx);
        self.mark("poll_containers");
        self.poll_engine_start(ctx);
        self.mark("poll_engine_start");
        self.poll_languages(ctx);
        self.mark("poll_languages");
        self.poll_database_jobs(ctx);
        self.mark("poll_database_jobs");
        self.poll_telemetry();
        self.mark("poll_telemetry");
        self.persist_workspace_state(false);
        self.mark("persist_workspace_state");
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.sidebar(ui);
        self.mark("menu");
        self.topbar(ui);
        self.mark("barra superior");
        self.content(ui);
        self.mark("página");
        self.show_terminal(ui);
        self.show_environment_plan_confirmation(ui);
        self.show_whats_new(ui);
        self.show_command_confirmation(ui);
        self.advance_group_runs(&ui.ctx().clone());
        self.show_group_windows(ui);
        self.show_dependency_terminal(ui);
        self.show_laravel_migration(ui);
        self.show_port_termination_confirmation(ui);
        self.show_clear_history_confirmation(ui);
        self.show_telemetry_deletion_confirmation(ui);
        self.show_update_confirmation(ui);
        self.engine_start_confirmation(ui);
        self.migration_confirmation(ui);
        self.show_database_confirmation(ui);
        self.close_confirmation(ui);
        self.show_notification(ui);
        self.mark("janelas");
        self.finish_frame_clock();
    }
}

/// "O projeto loja vai parar ao fechar o LocalCodePilot.", up to three names, then how many
/// more. Says nothing of "rodando": a project still starting stops too.
pub(super) fn close_consequence(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [name] => format!("O projeto {name} vai parar ao fechar o LocalCodePilot."),
        _ => {
            let listed = if names.len() > 3 {
                format!("{} e mais {}", names[..3].join(", "), names.len() - 3)
            } else {
                let (last, rest) = names.split_last().expect("two names or more");
                format!("{} e {last}", rest.join(", "))
            };
            format!("Os projetos {listed} vão parar ao fechar o LocalCodePilot.")
        }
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

/// `refresh_path`: read the PATH as Windows has it now first, and send it back (T064).
fn spawn_discovery(
    source: FilesystemProjectSource,
    environment_path: Option<OsString>,
    refresh_path: bool,
    custom_commands: Vec<CustomCommand>,
    pl_languages: Vec<crate::config::PlLanguageChoice>,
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
        let environment_path = if refresh_path {
            let refreshed = refreshed_environment_path().ok();
            let _ = sender.send(DiscoveryEvent::EnvironmentPath(refreshed.clone()));
            refreshed.or(environment_path)
        } else {
            environment_path
        };
        let scan = match source.scan() {
            Ok(scan) => scan,
            Err(error) => {
                let _ = sender.send(DiscoveryEvent::Failed(error.to_string()));
                repaint.request_repaint();
                return;
            }
        };
        let service = DiscoveryService::new(FoundFolders(scan.projects), ManifestRuntimeDetector);
        let Ok(catalog) = service.discover();
        let mut projects = catalog.into_projects();
        for project in &mut projects {
            pl_language_ui::apply_pl_choice(project, &pl_languages);
        }
        if sender
            .send(DiscoveryEvent::Projects(
                projects.clone(),
                scan.stopped,
                scan.unreadable,
            ))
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

/// The folders a search already found, for the detectors (T057).
struct FoundFolders(Vec<PathBuf>);

impl localcodepilot_core::discovery::ProjectSource for FoundFolders {
    type Error = std::convert::Infallible;

    fn candidate_paths(&self) -> Result<Vec<PathBuf>, Self::Error> {
        Ok(self.0.clone())
    }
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
                .add(egui::Button::new(label).fill(theme::PRIMARY_FILL))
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
        RuntimeKind::Cobol => Color32::from_rgb(0, 92, 165),
        RuntimeKind::Fortran => Color32::from_rgb(77, 65, 177),
        RuntimeKind::Pascal => Color32::from_rgb(176, 160, 40),
        RuntimeKind::Assembly => Color32::from_rgb(110, 76, 19),
        RuntimeKind::Racket => Color32::from_rgb(60, 92, 170),
        RuntimeKind::CommonLisp => Color32::from_rgb(63, 182, 139),
        RuntimeKind::D => Color32::from_rgb(186, 89, 94),
        RuntimeKind::Nim => Color32::from_rgb(220, 170, 0),
        RuntimeKind::Ocaml => Color32::from_rgb(239, 122, 8),
        RuntimeKind::Ada => Color32::from_rgb(2, 150, 90),
        RuntimeKind::Erlang => Color32::from_rgb(184, 57, 152),
        RuntimeKind::Groovy => Color32::from_rgb(66, 152, 184),
        RuntimeKind::Prolog => Color32::from_rgb(116, 40, 60),
    }
}

fn project_count_text(count: usize) -> String {
    if count == 1 {
        "1 projeto".into()
    } else {
        format!("{count} projetos")
    }
}

pub(super) const SEARCH_SUBFOLDERS: &str = "Procurar também nas subpastas";
pub(super) const UNREADABLE_DETAILS: &str = "Detalhes";

/// The notice of a search that could not read every folder (T060).
pub(crate) fn unreadable_folders_sentence(count: usize) -> String {
    let folders = if count == 1 {
        "1 pasta".to_owned()
    } else {
        format!("{count} pastas")
    };
    format!("Não foi possível examinar {folders}. A lista de projetos pode estar incompleta.")
}

pub(crate) fn unreadable_folders_details(folders: &[PathBuf]) -> String {
    let paths: Vec<_> = folders.iter().map(|folder| display_path(folder)).collect();
    format!("Pastas não examinadas: {}.", paths.join("; "))
}

/// T057: the folder by its name; the full path is in the notice's details.
pub(crate) fn stopped_root_sentence(root: &Path) -> String {
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| display_path(root));
    format!(
        "A busca parou em {name} porque ela foi reconhecida como projeto. Pode haver outros projetos nas subpastas."
    )
}

/// A configured folder that cannot be reached now, and what to do (T058).
pub(super) const ROOT_UNAVAILABLE: &str = "Indisponível";
pub(super) const ROOT_UNAVAILABLE_HINT: &str =
    "Esta pasta não está acessível agora. Reconecte o dispositivo ou a rede e selecione Atualizar.";

/// "pastas de busca": with a folder away, not every one in the count was examined (T058).
fn scan_roots_text(count: usize) -> String {
    if count == 1 {
        "Ver 1 pasta de busca".into()
    } else {
        format!("Ver {count} pastas de busca")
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
mod port_check_tests {
    use super::{PortCheck, PortListener, check_project_port};

    #[test]
    fn the_project_listening_on_its_port_is_recognised_off_the_interface() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = super::Port::new(socket.local_addr().unwrap().port()).unwrap();
        let PortCheck {
            port: checked,
            listener,
            verified,
            shared,
        } = std::thread::spawn(move || check_project_port(port, None, std::process::id()))
            .join()
            .unwrap();
        assert_eq!(checked, port);
        assert!(matches!(listener, PortListener::Project(_)), "{listener:?}");
        // Only this test listens on the port: nothing shares it.
        assert!(!shared);
        // Where the system names the owner, it is confirmed with its start time.
        if let PortListener::Project(Some(process_id)) = listener {
            assert_eq!(
                verified.map(|verified| verified.process_id),
                Some(process_id)
            );
        }
        drop(socket);
    }

    #[test]
    fn only_answers_that_change_the_card_redraw_at_once() {
        use super::{PortOwner, port_check_wakes_interface};

        let other = PortListener::Foreign(PortOwner {
            process_id: 1,
            process_name: None,
        });
        // A healthy running project waits for the regular poll.
        assert!(!port_check_wakes_interface(
            false,
            &PortListener::Project(Some(1))
        ));
        assert!(!port_check_wakes_interface(
            false,
            &PortListener::Project(None)
        ));
        // A lost or taken port, and any answer while starting, are shown at once.
        assert!(port_check_wakes_interface(false, &PortListener::None));
        assert!(port_check_wakes_interface(false, &other));
        assert!(port_check_wakes_interface(
            true,
            &PortListener::Project(Some(1))
        ));
        assert!(port_check_wakes_interface(true, &PortListener::None));
    }

    #[test]
    fn one_port_check_at_a_time_at_the_start_and_running_intervals() {
        use super::{PROCESS_HEALTH_CHECK_INTERVAL, PROCESS_START_CHECK_INTERVAL, port_check_due};
        use std::time::Duration;
        let long_ago = Duration::from_secs(60);
        // A check still running: no second one, whatever the time.
        assert!(!port_check_due(true, true, long_ago));
        assert!(!port_check_due(true, false, long_ago));
        // Starting: every 0.5 s.
        assert_eq!(PROCESS_START_CHECK_INTERVAL, Duration::from_millis(500));
        assert!(!port_check_due(false, true, Duration::from_millis(499)));
        assert!(port_check_due(false, true, Duration::from_millis(500)));
        // Running: every 2 s.
        assert_eq!(PROCESS_HEALTH_CHECK_INTERVAL, Duration::from_secs(2));
        assert!(!port_check_due(false, false, Duration::from_millis(1_999)));
        assert!(port_check_due(false, false, Duration::from_secs(2)));
    }

    #[test]
    fn a_free_port_has_no_listener() {
        let port = {
            let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            socket.local_addr().unwrap().port()
        };
        let check = check_project_port(super::Port::new(port).unwrap(), None, std::process::id());
        assert_eq!(check.listener, PortListener::None);
        assert_eq!(check.verified, None);
    }

    #[cfg(windows)]
    #[test]
    fn another_program_on_the_port_is_not_taken_for_the_project() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = super::Port::new(socket.local_addr().unwrap().port()).unwrap();
        // A project process that is not this test, nor one of its ancestors.
        let check = check_project_port(port, None, u32::MAX - 1);
        match check.listener {
            PortListener::Foreign(owner) => assert_eq!(owner.process_id, std::process::id()),
            other => panic!("{other:?}"),
        }
        drop(socket);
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

    #[test]
    fn a_burst_of_output_asks_for_few_repaints_and_the_end_asks_at_once() {
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let repaint = super::egui::Context::default();
        let recorded = std::sync::Arc::clone(&requests);
        repaint.set_request_repaint_callback(move |info| {
            recorded.lock().unwrap().push(info.delay);
        });
        let output = (0..2_000)
            .map(|line| format!("linha {line}\n"))
            .collect::<String>();

        let (sender, receiver) = std::sync::mpsc::channel();
        super::spawn_output_reader_waking(
            std::io::Cursor::new(output.into_bytes()),
            sender,
            repaint,
        );
        assert_eq!(receiver.iter().count(), 2_000);

        let requests = requests.lock().unwrap();
        let line_requests = requests
            .iter()
            .filter(|delay| **delay == super::OUTPUT_REPAINT_DELAY)
            .count();
        // One request per 50 ms of reading, not one per line.
        assert!(
            (1..=20).contains(&line_requests),
            "{line_requests} requests for 2,000 lines"
        );
        // The process closed its output: the interface looks right away.
        assert_eq!(requests.last(), Some(&std::time::Duration::ZERO));
    }

    #[test]
    fn running_processes_are_not_redrawn_every_100_ms_without_a_reason() {
        use super::process_poll_delay;
        // Nothing new: once a second, still before the 2, 3 and 10 second checks.
        assert_eq!(process_poll_delay(false), super::RUNNING_POLL_INTERVAL);
        assert!(super::RUNNING_POLL_INTERVAL < super::PROCESS_HEALTH_CHECK_INTERVAL);
        assert!(super::RUNNING_POLL_INTERVAL < super::LISTENER_PROBE_INTERVAL);
        assert!(super::RUNNING_POLL_INTERVAL < super::HTTP_HEALTH_CHECK_INTERVAL);
        // Starting: the start check keeps its interval.
        assert_eq!(
            process_poll_delay(true),
            super::PROCESS_START_CHECK_INTERVAL
        );
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;

/// The language behind the missing programs when they all belong to one: "Instale Assembly"
/// instead of "Instale: gcc, nasm" (T086). The flag says whether Windows installs it.
pub(super) fn missing_language(programs: &[String]) -> Option<(&'static str, bool)> {
    if let [program] = programs {
        let language = language_the_app_does_not_install(program)?;
        return Some((language, language_package_for(program).is_some()));
    }
    let package = programs
        .iter()
        .find_map(|program| language_package_for(program))?;
    programs
        .iter()
        .all(|program| {
            package.programs.contains(&program.as_str())
                || package.brings.contains(&program.as_str())
        })
        .then_some((package.language, true))
}

/// The language behind a program the app starts but does not install yet: the card names it
/// instead of the bare program ("Instale: julia").
pub(super) fn language_the_app_does_not_install(program: &str) -> Option<&'static str> {
    Some(match program {
        "julia" => "Julia",
        "ruby" | "bundle" | "rackup" => "Ruby",
        "perl" => "Perl",
        "Rscript" | "R" => "R",
        "lua" => "Lua",
        "elixir" | "mix" | "iex" => "Elixir",
        "swift" => "Swift",
        "kotlin" | "kotlinc" => "Kotlin",
        "sbt" | "scala" | "scala-cli" => "Scala",
        "deno" => "Deno",
        "cobc" => "COBOL",
        "gfortran" => "Fortran",
        "fpc" => "Pascal",
        "nasm" => "Assembly",
        "racket" | "raco" => "Racket",
        "sbcl" => "Common Lisp",
        "dmd" => "D",
        "nim" => "Nim",
        "ocaml" => "OCaml",
        "gnatmake" => "Ada",
        "escript" | "erl" => "Erlang",
        "groovy" => "Groovy",
        "swipl" => "Prolog",
        _ => return None,
    })
}
