//! The project's database around "Iniciar" (T019.04) and its guided fixes (T019.05).
//!
//! Before any process of a project starts, a local PostgreSQL, MySQL or MariaDB it needs must
//! accept the project's own login. On Windows the app prepares (after a confirmation) or
//! starts its own server, gives the project its database and user, and tests the login again.
//! When something stands in the way, the card says why and, where it is safe, offers a fix
//! that is confirmed first and checked by the project's login afterwards: another port (with
//! a copy of `.env`), the user's password on the app's server, or a new data folder that
//! keeps the old one. Agreed with product in `.internal/conversas/2026-11-20-t019-04-*.md`
//! and `.internal/conversas/2026-11-20-t019-05-correcoes.md`.
//!
//! SQL Server (T019.06) runs in a container of Docker or Podman that the app creates after the
//! person accepts Microsoft's license terms; its ids carry the `mssql:` prefix. Agreed in
//! `.internal/conversas/2026-11-20-t019-06-sql-server.md`.

use super::*;
use localcodepilot_runtime::{
    database_connection::{loopback_address, test_remote_connection},
    database_packages::{self, DatabasePackage},
    database_servers::{self, ManagedServer, Recognition, ServerError, SystemVault},
    sql_server_container::{
        self, ContainerKind, ContainerState, ContainerStep, SqlServerContainer,
    },
};
use sha2::{Digest, Sha256};
use std::sync::mpsc::{Receiver, Sender};

/// Where the app keeps database packages and servers: `%LOCALAPPDATA%\LocalCodePilot\bancos`
/// on Windows, `~/Library/Application Support/LocalCodePilot/bancos` on macOS and
/// `$XDG_DATA_HOME/localcodepilot/bancos` (or `~/.local/share/...`) on Linux (T029).
pub(super) fn database_root() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA")
            .map(|folder| PathBuf::from(folder).join("LocalCodePilot").join("bancos"));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home.map(|home| {
            home.join("Library")
                .join("Application Support")
                .join("LocalCodePilot")
                .join("bancos")
        });
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.map(|home| home.join(".local").join("share")))
        .map(|data| data.join("localcodepilot").join("bancos"))
}

/// The app prepares the servers of `engine` on this computer: SQL Server as a container on
/// Windows; a native pinned package where this system has one (T029); otherwise, on macOS
/// and Linux, the engine's official image in a container (PostgreSQL T030, MySQL and MariaDB
/// T032).
fn engine_preparable_here(engine: DatabaseEngine) -> bool {
    match container_kind_here(engine) {
        Some(ContainerKind::SqlServer) => cfg!(windows),
        Some(_) => true,
        None => database_packages::package_for_this_system(engine).is_some(),
    }
}

/// The databases the app runs in a container on this computer: SQL Server (the gate itself
/// refuses it outside Windows); on macOS and Linux, PostgreSQL always (no verifiable package,
/// T030), and MySQL or MariaDB where this system has no native package or does not meet it
/// (MariaDB on macOS, both on Linux ARM, an old glibc or macOS..., T032). Windows keeps the
/// native packages.
fn container_kind_here(engine: DatabaseEngine) -> Option<ContainerKind> {
    let without_package =
        || !cfg!(windows) && database_packages::package_for_this_system(engine).is_none();
    match engine {
        DatabaseEngine::SqlServer => Some(ContainerKind::SqlServer),
        DatabaseEngine::PostgreSql if !cfg!(windows) => Some(ContainerKind::PostgreSql),
        DatabaseEngine::MySql if without_package() => Some(ContainerKind::MySql),
        DatabaseEngine::MariaDb if without_package() => Some(ContainerKind::MariaDb),
        _ => None,
    }
}

fn kind_name(kind: ContainerKind) -> &'static str {
    kind.name()
}

/// The card's sentence when no container engine is ready for `kind`.
fn no_container_engine(kind: ContainerKind) -> String {
    match kind {
        ContainerKind::SqlServer => NO_CONTAINER_ENGINE.into(),
        other => format!(
            "O {} deste projeto não está rodando. Para prepará-lo, instale o Docker ou o Podman e ligue-o em Ambiente.",
            other.name()
        ),
    }
}

fn engine_key(engine: DatabaseEngine) -> Option<&'static str> {
    match engine {
        DatabaseEngine::PostgreSql => Some("postgresql"),
        DatabaseEngine::MySql => Some("mysql"),
        DatabaseEngine::MariaDb => Some("mariadb"),
        _ => None,
    }
}

/// The Visual C++ files each server imports and its package does not bring.
fn runtime_dlls(engine: &str) -> &'static [&'static str] {
    match engine {
        "postgresql" => &["vcruntime140.dll"],
        "mysql" => &["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"],
        _ => &[],
    }
}

/// The id of an app SQL Server container among the app's servers.
const SQL_PREFIX: &str = "mssql:";

fn sql_id(id: &str) -> Option<&str> {
    id.strip_prefix(SQL_PREFIX)
}

/// The engines whose local database the app looks after.
/// A database on another computer that the app can test on request (T037.06): not a server of
/// this computer, not a Compose service, an engine the app knows, with a host.
pub(super) fn is_remote_database(requirement: &DatabaseRequirement) -> bool {
    !local_server(requirement)
        && requirement.compose_service.is_none()
        && looked_after(requirement.engine)
        && requirement.host.is_some()
}

fn looked_after(engine: DatabaseEngine) -> bool {
    engine_key(engine).is_some() || engine == DatabaseEngine::SqlServer
}

const NO_CONTAINER_ENGINE: &str =
    "Para preparar o SQL Server, prepare o Docker ou o Podman e ligue-o em Ambiente.";

/// The first container engine that answers (Docker first).
fn ready_container_engine(path: Option<&std::ffi::OsStr>) -> Option<&'static str> {
    localcodepilot_platform::containers::inspect_container_engines(path)
        .into_iter()
        .find(|diagnosis| diagnosis.state == localcodepilot_core::containers::EngineState::Ready)
        .map(|diagnosis| diagnosis.engine.program())
}

fn local_server(requirement: &DatabaseRequirement) -> bool {
    requirement.compose_service.is_none()
        && requirement
            .host
            .as_deref()
            .and_then(loopback_address)
            .is_some()
}

/// One decimal with a comma; GB from 1 GB on.
pub(super) fn size_label(bytes: u64) -> String {
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    if megabytes >= 1024.0 {
        format!("{:.1} GB", megabytes / 1024.0).replace('.', ",")
    } else {
        format!("{megabytes:.0} MB")
    }
}

const PORT_TAKEN: &str =
    "já está em uso. O LocalCodePilot não iniciou outro banco para proteger seus dados.";
const ENV_NOT_RESTORED: &str =
    "Não foi possível recuperar a configuração anterior. Uma cópia foi guardada.";
const NEW_DATA_NOTE: &str =
    "O projeto está conectado a um banco novo. Os dados anteriores foram guardados.";

/// A fix the card can offer, always confirmed first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DatabaseFix {
    OtherPort,
    FixPassword,
    NewData,
    /// SQL Server needs Docker or Podman ready: the page where they are prepared.
    OpenContainers,
    /// No administrator password the app keeps logs in to its SQL Server: a new container and
    /// volume; the old ones are kept.
    NewSqlServer,
    /// The same for the app's other containers (PostgreSQL, MySQL, MariaDB on macOS and Linux).
    NewContainer(ContainerKind),
}

impl DatabaseFix {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::OtherPort => "Usar outra porta",
            Self::FixPassword => "Corrigir conexão",
            Self::NewData => "Criar banco novo",
            Self::OpenContainers => "Abrir Ambiente",
            Self::NewSqlServer => "Criar SQL Server novo",
            Self::NewContainer(kind) => match kind {
                ContainerKind::SqlServer => "Criar SQL Server novo",
                ContainerKind::PostgreSql => "Criar PostgreSQL novo",
                ContainerKind::MySql => "Criar MySQL novo",
                ContainerKind::MariaDb => "Criar MariaDB novo",
            },
        }
    }
}

/// Why the last start stopped at the project's database, and what can be done.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DatabaseFailure {
    pub reason: String,
    /// The card's main action, when a fix is safe here.
    pub fix: Option<DatabaseFix>,
    /// A fix offered in "Detalhes técnicos" only ("Usar outra porta" when a database on the port
    /// refuses access, "Criar SQL Server novo").
    pub detail_fix: Option<DatabaseFix>,
    /// "Tentar de novo": the app's server did not start, for a reason that may pass.
    pub retry: bool,
    /// Lines for "Detalhes técnicos".
    pub details: Vec<String>,
    /// A cancelled preparation left something of its own running: Iniciar waits until it is
    /// stopped (T056, CA-6).
    pub blocks_start: bool,
}

impl DatabaseFailure {
    fn plain(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            fix: None,
            detail_fix: None,
            retry: false,
            details: vec![],
            blocks_start: false,
        }
    }
}

/// The card after "Cancelar o preparo" (T056).
pub(super) const PREPARATION_CANCELLED: &str = "Preparo cancelado. Você pode iniciar novamente.";
/// The step shown once the cancellation was asked, until the job stops.
pub(super) const CANCELLING: &str = "Cancelando o preparo…";
pub(super) const CANCEL_INCOMPLETE: &str = "Não foi possível concluir o cancelamento. O banco de dados ainda tem itens desta tentativa. Não inicie novamente antes de resolver. Veja os detalhes.";

/// "Cancelar o preparo" (T056): asked on the screen, read by the job between its steps and
/// during a download.
#[derive(Clone, Default)]
pub(super) struct Cancel(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Cancel {
    fn requested(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn request(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// How a cancelled preparation ended. Nothing is deleted but the partial download: what the
/// app prepared stays for the next start, stopped, and "Detalhes técnicos" says what.
#[derive(Default)]
struct CancelOutcome {
    kept: Vec<String>,
    /// What this attempt started and could not stop.
    left: Vec<String>,
    /// That server or container, stopped again on close.
    server_id: Option<String>,
}

/// What the app needs to prepare or start the database of one project.
#[derive(Debug, Clone)]
pub(super) struct DatabaseRequest {
    pub project: PathBuf,
    pub requirement: DatabaseRequirement,
    pub package: &'static DatabasePackage,
    pub port: u16,
    pub database: String,
    pub user: String,
    password: String,
    /// The app has no server for this engine and port yet: it will be created.
    pub new_server: bool,
    /// Visual C++ files missing on this computer (MySQL, PostgreSQL).
    pub missing_runtime: Vec<String>,
    /// PostgreSQL with an empty password (T048): the file that receives the password the app
    /// creates after the confirmation.
    pub generate_in: Option<PathBuf>,
}

impl DatabaseRequest {
    fn engine_label(&self) -> &'static str {
        self.requirement.engine.label()
    }
}

/// The container the app would create for a project (SQL Server, waiting for the terms, or
/// PostgreSQL on macOS and Linux), waiting for the person's confirmation.
#[derive(Debug, Clone)]
pub(super) struct SqlServerRequest {
    pub kind: ContainerKind,
    /// The container that "Preparar e iniciar" creates, named already for the confirmation.
    pub planned: SqlServerContainer,
    pub project: PathBuf,
    pub requirement: DatabaseRequirement,
    /// `docker` or `podman`.
    pub engine: &'static str,
    pub port: u16,
    pub database: String,
    pub user: String,
    password: String,
    /// "Criar SQL Server novo": the container the app lets go of (kept, with its volume).
    pub replaces: Option<SqlServerContainer>,
    /// The terms checkbox; never checked by the app.
    pub accepted: bool,
    path: Option<std::ffi::OsString>,
    /// PostgreSQL with an empty password (T048): see [`DatabaseRequest::generate_in`].
    pub generate_in: Option<PathBuf>,
}

/// A fix waiting for the person's confirmation.
#[derive(Debug, Clone)]
pub(super) enum FixConfirmation {
    OtherPort {
        project: PathBuf,
        env: PathBuf,
        from: u16,
        to: u16,
    },
    FixPassword {
        project: PathBuf,
        server_id: String,
        requirement: DatabaseRequirement,
        user: String,
        /// The project's password is empty (T048): the app creates one in this file first.
        generate_in: Option<PathBuf>,
    },
    NewData {
        project: PathBuf,
        server_id: String,
        requirement: DatabaseRequirement,
    },
}

/// A `.env` the app changed, until the project's login confirms the change.
#[derive(Debug, Clone)]
pub(super) struct PortChange {
    pub env: PathBuf,
    pub backup: PathBuf,
    /// SHA-256 of what the app wrote: restored only if the file is still exactly that.
    pub written: String,
    pub from: u16,
    pub to: u16,
}

/// The steps shown under "Iniciando".
#[derive(Debug, Clone, PartialEq)]
pub(super) enum DatabaseStep {
    Downloading {
        received: u64,
        total: u64,
    },
    /// The download is complete and its SHA-256 is being checked against the pinned one.
    Verifying,
    Preparing,
    StartingServer,
    /// The app's containers (T030): the image download, its digest check, the container,
    /// the project's database and user, the project's login.
    PullingImage,
    VerifyingImage,
    CreatingContainer,
    PreparingProject,
    TestingLogin,
}

impl DatabaseStep {
    pub(super) fn text(&self, engine: &str) -> String {
        match self {
            Self::Downloading { received, total } if *total > 0 => format!(
                "Baixando {engine}: {:.0}% ({} de {} MB)",
                *received as f64 * 100.0 / *total as f64,
                received / (1024 * 1024),
                total / (1024 * 1024)
            ),
            Self::Downloading { .. } => format!("Baixando {engine}..."),
            Self::Verifying => format!("Verificando o pacote de {engine}…"),
            Self::Preparing => "Preparando o banco de dados…".into(),
            Self::StartingServer => "Iniciando o banco de dados…".into(),
            Self::PullingImage => format!("Baixando a imagem do {engine}…"),
            Self::VerifyingImage => format!("Conferindo a imagem do {engine}…"),
            Self::CreatingContainer => format!("Criando o container do {engine}…"),
            Self::PreparingProject => "Preparando o banco e o usuário…".into(),
            Self::TestingLogin => "Testando a conexão do projeto…".into(),
        }
    }
}

/// What a background job ends with.
enum JobResult {
    /// The project's login was accepted: start the project.
    Ready {
        server_id: String,
        actions: Vec<String>,
        new_data: Option<PathBuf>,
        /// Shown with "Rodando" until the next start.
        note: Option<String>,
    },
    Failed(JobFailure),
    Stopped(Result<(), String>),
    Tested(Option<ConnectionTest>),
    /// "Testar conexão de novo" of a database of this computer (T039.01).
    Retested(DatabaseRequirement, Option<ConnectionTest>),
    /// "Cancelar o preparo" (T056).
    Cancelled(CancelOutcome),
}

/// The card's sentence when a database job stops without a result.
const JOB_INTERRUPTED: &str =
    "Não foi possível concluir o preparo do banco de dados. Confira os detalhes e tente novamente.";

/// The message of a panic payload, for "Detalhes técnicos".
fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "erro interno sem mensagem".into())
}

struct JobFailure {
    message: String,
    outcome: Option<ConnectionOutcome>,
    server_id: Option<String>,
    /// The app's server did not start and its log shows damaged data.
    damaged: bool,
    /// SQL Server: the recovery that fits (no "Tentar de novo" then).
    recovery: Option<DatabaseFix>,
    details: Vec<String>,
}

impl JobFailure {
    fn text(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            outcome: None,
            server_id: None,
            damaged: false,
            recovery: None,
            details: vec![],
        }
    }

    /// The job stopped without finishing (a panic, a lost thread). No "Tentar de novo": the
    /// server and the data are not known to be in a state another try can safely resume;
    /// Iniciar checks them again from the start.
    fn interrupted(detail: String) -> Self {
        let mut failure = Self::text(JOB_INTERRUPTED);
        failure.details = vec![format!(
            "A tarefa do banco de dados foi interrompida: {detail}"
        )];
        failure
    }

    /// A step of the app's container failed: the sentence for the card, the rest in
    /// "Detalhes técnicos".
    fn sql(kind: ContainerKind, error: String, server_id: Option<String>) -> Self {
        let recovery = if error.starts_with(kind.stop_not_confirmed()) {
            Some(DatabaseFix::OpenContainers)
        } else if sql_server_container::needs_new_container(&error) {
            Some(match kind {
                ContainerKind::SqlServer => DatabaseFix::NewSqlServer,
                other => DatabaseFix::NewContainer(other),
            })
        } else {
            None
        };
        let (message, details) = match error.strip_prefix(kind.preparation_failed()) {
            Some(rest) => (
                kind.preparation_failed().to_owned(),
                vec![
                    rest.trim()
                        .trim_start_matches('(')
                        .trim_end_matches(')')
                        .to_owned(),
                ],
            ),
            None => match error.find(" (") {
                Some(at) if recovery == Some(DatabaseFix::OpenContainers) => (
                    error[..at].to_owned(),
                    vec![
                        error[at..]
                            .trim()
                            .trim_start_matches('(')
                            .trim_end_matches(')')
                            .to_owned(),
                    ],
                ),
                _ => (error, vec![]),
            },
        };
        Self {
            message,
            outcome: None,
            server_id,
            damaged: false,
            recovery,
            details,
        }
    }
}

enum JobEvent {
    Step(DatabaseStep),
    Done(JobResult),
}

pub(super) struct DatabaseJob {
    pub engine: &'static str,
    pub step: DatabaseStep,
    /// Shown under "Iniciando" (stop and remote tests run without it).
    pub visible: bool,
    /// The job reads `cancel` (T056): "Cancelar o preparo" is offered.
    cancellable: bool,
    cancel: Cancel,
    receiver: Receiver<JobEvent>,
}

impl DatabaseJob {
    /// The step under "Iniciando"; once cancelled, that the cancellation is under way.
    pub(super) fn shown_step(&self) -> String {
        if self.cancel.requested() {
            CANCELLING.to_owned()
        } else {
            self.step.text(self.engine)
        }
    }

    /// `Some(cancelling)` while "Cancelar o preparo" applies.
    pub(super) fn cancel_state(&self) -> Option<bool> {
        (self.visible && self.cancellable).then(|| self.cancel.requested())
    }
}

/// The decision before starting a project's processes.
pub(super) enum DatabaseGate {
    Ready,
    /// A confirmation or a background job now owns the start.
    Waiting,
    Blocked(DatabaseFailure),
}

#[derive(Default)]
pub(super) struct DatabaseState {
    pub confirmation: Option<DatabaseRequest>,
    /// The SQL Server preparation waiting for the person (with the license terms).
    pub sql_confirmation: Option<SqlServerRequest>,
    pub fix_confirmation: Option<FixConfirmation>,
    pub jobs: HashMap<PathBuf, DatabaseJob>,
    pub failures: HashMap<PathBuf, DatabaseFailure>,
    /// Servers this app started (or found still running after a failed close); stopped on
    /// close.
    pub session_servers: Vec<String>,
    /// What was created or changed for each project, for "Detalhes técnicos".
    pub actions: HashMap<PathBuf, Vec<String>>,
    /// A `.env` changed by "Usar outra porta", until the login confirms it.
    pub port_changes: HashMap<PathBuf, PortChange>,
    /// Consecutive starts of the app's server that failed with damaged data.
    pub damaged_starts: HashMap<PathBuf, u32>,
    /// Shown with "Rodando" after "Criar banco novo", until the next start.
    pub notes: HashMap<PathBuf, String>,
    /// A preparation the person cancelled, until the next start (T056).
    pub cancelled: HashSet<PathBuf>,
    /// "Testar conexão" results of remote databases.
    pub remote_tests: HashMap<PathBuf, ConnectionTest>,
    /// Servers left running by the last close were looked at.
    checked_left_running: bool,
    /// The app's containers found running at start, checked off the first frame (an engine
    /// that is off may take long to answer): (session id, kind, flagged by a failed close).
    left_running_containers: Option<Receiver<Vec<(String, ContainerKind, bool)>>>,
}

/// What the card shows about the project's database beyond its state.
#[derive(Debug, Clone, Default)]
pub(super) struct DatabaseCardExtras {
    pub failure: Option<DatabaseFailure>,
    /// The app's server of this project is running and may be stopped.
    pub can_stop: bool,
    /// Other running projects that use the same server.
    pub stop_blocked_by: Vec<String>,
    pub remote: bool,
    pub remote_test: Option<ConnectionTest>,
    pub lines: Vec<String>,
}

impl LocalCodePilot {
    /// The project's local database requirements the app looks after.
    fn managed_requirements(environment: &ProjectEnvironment) -> Vec<DatabaseRequirement> {
        environment
            .databases
            .iter()
            .map(|status| status.requirement.clone())
            .filter(|requirement| local_server(requirement) && looked_after(requirement.engine))
            .collect()
    }

    /// Other known projects whose local database uses `engine` on `port` (and, with
    /// `user`, that user).
    fn projects_sharing(
        &self,
        project_path: &Path,
        engine: DatabaseEngine,
        port: u16,
        user: Option<&str>,
    ) -> Vec<(PathBuf, String)> {
        self.project_environments
            .iter()
            .filter(|(path, _)| path.as_path() != project_path)
            .filter(|(_, environment)| {
                Self::managed_requirements(environment)
                    .iter()
                    .any(|requirement| {
                        requirement.engine == engine
                            && requirement.port == Some(port)
                            && user.is_none_or(|user| {
                                read_credentials(requirement).user.as_deref() == Some(user)
                            })
                    })
            })
            .map(|(path, _)| {
                let name = self
                    .projects
                    .iter()
                    .find(|project| project.path == *path)
                    .map_or_else(
                        || path.display().to_string(),
                        |project| project.name.clone(),
                    );
                (path.clone(), name)
            })
            .collect()
    }

    /// Before the processes of a project start: every local database it needs must accept
    /// its login (CA-5). Returns `Waiting` when a confirmation or a preparation took over.
    pub(super) fn project_database_gate(
        &mut self,
        project_path: &Path,
        environment: &ProjectEnvironment,
    ) -> DatabaseGate {
        for status in &environment.databases {
            let requirement = &status.requirement;
            if let Some(kind) = container_kind_here(requirement.engine)
                && local_server(requirement)
            {
                match self.sql_server_gate(kind, project_path, status) {
                    Some(gate) => return gate,
                    None => continue,
                }
            }
            let Some(engine) = engine_key(requirement.engine).filter(|_| local_server(requirement))
            else {
                continue;
            };
            let credentials = read_credentials(requirement);
            // A `DATABASE_URL` with login options the test does not apply (`sslmode`…): the
            // test cannot confirm the login, so it does not hold the start either; the card
            // says it was not verified and why (T053).
            if !credentials.url_options.is_empty() {
                continue;
            }
            // A fresh test: the card may be from an earlier check.
            let test = test_connection(requirement, &credentials, DATABASE_LOGIN_TIMEOUT);
            let outcome = test.as_ref().map(|test| test.outcome.clone());
            if outcome == Some(ConnectionOutcome::Connected) {
                continue;
            }
            let Some(port) = requirement.port else {
                continue;
            };
            let status_now = DatabaseStatus {
                requirement: requirement.clone(),
                available: status.available,
                connection: test.clone(),
                managed: None,
            };
            let root = database_root();
            let managed = root
                .as_deref()
                .and_then(|root| database_servers::find_server(root, engine, port));
            let can_manage = root.is_some()
                && database_packages::package_for_this_system(requirement.engine).is_some();
            let listener = localcodepilot_core::ports::Port::new(port)
                .and_then(localcodepilot_platform::ports::listener_process_id)
                .is_some();
            let port_taken = format!("A porta {port} {PORT_TAKEN}");
            // Something that is not a database the test can read answers on the port.
            if managed.is_none()
                && listener
                && matches!(
                    outcome,
                    Some(ConnectionOutcome::Failed(_) | ConnectionOutcome::TimedOut)
                )
            {
                return DatabaseGate::Blocked(DatabaseFailure {
                    blocks_start: false,
                    reason: port_taken,
                    fix: other_port(requirement).filter(|_| can_manage),
                    detail_fix: None,
                    retry: false,
                    details: vec![],
                });
            }
            // A database that is not the app's answers and refuses: explain; another port
            // is an explicit option in "Detalhes técnicos" only.
            if managed.is_none()
                && matches!(
                    outcome,
                    Some(ConnectionOutcome::AccessDenied | ConnectionOutcome::DatabaseMissing)
                )
            {
                return DatabaseGate::Blocked(DatabaseFailure {
                    blocks_start: false,
                    reason: status_now.rejection().unwrap_or_default(),
                    fix: None,
                    detail_fix: other_port(requirement).filter(|_| can_manage),
                    retry: false,
                    details: vec![
                        "O servidor nesta porta não é o do LocalCodePilot; nada foi alterado nele."
                            .into(),
                    ],
                });
            }
            let fixable = can_manage
                && (outcome == Some(ConnectionOutcome::NotResponding)
                    || (managed.is_some()
                        && matches!(
                            outcome,
                            Some(
                                ConnectionOutcome::DatabaseMissing
                                    | ConnectionOutcome::AccessDenied
                            )
                        )));
            if !fixable {
                return DatabaseGate::Blocked(DatabaseFailure::plain(
                    status_now
                        .rejection()
                        .or_else(|| {
                            status_now
                                .not_running()
                                .then(|| "O banco de dados deste projeto não está rodando.".into())
                        })
                        .unwrap_or_else(|| status_now.card_state(None)),
                ));
            }
            let (Some(database), Some(user)) =
                (credentials.database.clone(), credentials.user.clone())
            else {
                return DatabaseGate::Blocked(DatabaseFailure::plain(status_now.card_state(None)));
            };
            if !database_servers::creatable_name(&database)
                || !database_servers::creatable_name(&user)
            {
                return DatabaseGate::Blocked(DatabaseFailure::plain(
                    ServerError::InvalidName.to_string(),
                ));
            }
            if managed.is_none() && listener {
                return DatabaseGate::Blocked(DatabaseFailure {
                    blocks_start: false,
                    reason: port_taken,
                    fix: other_port(requirement),
                    detail_fix: None,
                    retry: false,
                    details: vec![],
                });
            }
            let package = database_packages::package_for_this_system(requirement.engine)
                .expect("checked above");
            let root = root.expect("checked above");
            let missing_runtime = if package.is_prepared(&root) {
                localcodepilot_platform::vc_runtime::missing_runtime(
                    &package.folder(&root).join(&package.server_program),
                    runtime_dlls(engine),
                )
            } else {
                vec![]
            };
            let generate_in = match generated_password_file(requirement, &credentials) {
                Ok(file) => file,
                Err(failure) => return DatabaseGate::Blocked(failure),
            };
            let request = DatabaseRequest {
                project: project_path.to_path_buf(),
                requirement: requirement.clone(),
                package,
                port,
                database,
                user,
                password: credentials.password_for_setup(),
                new_server: managed.is_none(),
                missing_runtime,
                generate_in,
            };
            // The person also confirms a password the app would write in the project (T048).
            if request.new_server || request.generate_in.is_some() {
                // First time: the person decides (CA-3).
                self.database.confirmation = Some(request);
            } else {
                self.spawn_cancellable_job(
                    project_path,
                    request.engine_label(),
                    true,
                    move |sender, cancel| run_start_job(&request, sender, cancel),
                );
            }
            return DatabaseGate::Waiting;
        }
        DatabaseGate::Ready
    }

    /// A database the app runs in a container (SQL Server; PostgreSQL on macOS and Linux):
    /// `None` when the project's login is accepted. The app's container starts after a click
    /// on "Iniciar"; a new one is confirmed first (SQL Server: with the terms accepted).
    fn sql_server_gate(
        &mut self,
        kind: ContainerKind,
        project_path: &Path,
        status: &DatabaseStatus,
    ) -> Option<DatabaseGate> {
        let requirement = &status.requirement;
        let test = test_connection(
            requirement,
            &read_credentials(requirement),
            DATABASE_LOGIN_TIMEOUT,
        );
        let outcome = test.as_ref().map(|test| test.outcome.clone());
        if outcome == Some(ConnectionOutcome::Connected) {
            return None;
        }
        let port = requirement.port?;
        let status_now = DatabaseStatus {
            requirement: requirement.clone(),
            available: status.available,
            connection: test,
            managed: None,
        };
        let plain_reason = || {
            status_now
                .rejection()
                .or_else(|| {
                    status_now
                        .not_running()
                        .then(|| "O banco de dados deste projeto não está rodando.".into())
                })
                .unwrap_or_else(|| status_now.card_state(None))
        };
        let Some(root) = database_root().filter(|_| engine_preparable_here(requirement.engine))
        else {
            return Some(DatabaseGate::Blocked(
                DatabaseFailure::plain(plain_reason()),
            ));
        };
        // Only a container of this kind is the project's; another kind on the port is another
        // program for this project.
        if let Some(server) =
            sql_server_container::find(&root, port).filter(|server| server.kind == kind)
        {
            let credentials = read_credentials(requirement);
            let (Some(database), Some(user)) =
                (credentials.database.clone(), credentials.user.clone())
            else {
                return Some(DatabaseGate::Blocked(
                    DatabaseFailure::plain(plain_reason()),
                ));
            };
            let requirement = requirement.clone();
            let password = credentials.password_for_setup();
            let path = self.environment_path.clone();
            self.spawn_cancellable_job(
                project_path,
                kind_name(kind),
                true,
                move |sender, cancel| {
                    run_sql_start_job(
                        &server,
                        &requirement,
                        &database,
                        &user,
                        &password,
                        path.as_deref(),
                        sender,
                        cancel,
                    )
                },
            );
            return Some(DatabaseGate::Waiting);
        }
        if matches!(
            outcome,
            Some(ConnectionOutcome::AccessDenied | ConnectionOutcome::DatabaseMissing)
        ) {
            return Some(DatabaseGate::Blocked(DatabaseFailure {
                blocks_start: false,
                reason: plain_reason(),
                fix: None,
                detail_fix: other_port(requirement),
                retry: false,
                details: vec![
                    "O servidor nesta porta não é o do LocalCodePilot; nada foi alterado nele."
                        .into(),
                ],
            }));
        }
        let listener = localcodepilot_core::ports::Port::new(port)
            .and_then(localcodepilot_platform::ports::listener_process_id)
            .is_some();
        if listener {
            return Some(DatabaseGate::Blocked(DatabaseFailure {
                blocks_start: false,
                reason: format!("A porta {port} {PORT_TAKEN}"),
                fix: other_port(requirement),
                detail_fix: None,
                retry: false,
                details: vec![],
            }));
        }
        if outcome != Some(ConnectionOutcome::NotResponding) {
            return Some(DatabaseGate::Blocked(
                DatabaseFailure::plain(plain_reason()),
            ));
        }
        // An engine installed but stopped: "Ligar o {motor}?" (T026), then "Iniciar" again
        // goes on by itself, without a command.
        if ready_container_engine(self.environment_path.as_deref()).is_none()
            && let Some(choices) = self.startable_engines()
        {
            self.request_engine_start(choices, Some(display_path(project_path)), vec![], None);
            self.resume_project_after_engine_start(project_path.to_path_buf());
            return Some(DatabaseGate::Waiting);
        }
        Some(
            match self.sql_server_request(kind, project_path, requirement, None) {
                Ok(request) => {
                    // A new container: the person confirms it first (and, for SQL Server,
                    // reads and accepts the terms).
                    self.database.sql_confirmation = Some(request);
                    DatabaseGate::Waiting
                }
                Err(failure) => DatabaseGate::Blocked(failure),
            },
        )
    }

    /// Engines installed and stopped that the app knows how to turn on (T026).
    fn startable_engines(&self) -> Option<Vec<localcodepilot_core::containers::ContainerEngine>> {
        let choices: Vec<_> = self
            .container_state
            .engines
            .iter()
            .filter(|diagnosis| diagnosis.start.is_some())
            .map(|diagnosis| diagnosis.engine)
            .collect();
        (!choices.is_empty()).then_some(choices)
    }

    /// What the container confirmation needs: the project's names and a ready engine.
    fn sql_server_request(
        &self,
        kind: ContainerKind,
        project_path: &Path,
        requirement: &DatabaseRequirement,
        replaces: Option<SqlServerContainer>,
    ) -> Result<SqlServerRequest, DatabaseFailure> {
        let credentials = read_credentials(requirement);
        let (Some(database), Some(user), Some(port)) = (
            credentials.database.clone(),
            credentials.user.clone(),
            requirement.port,
        ) else {
            return Err(DatabaseFailure::plain(
                "Faltam o nome do banco ou o usuário na configuração deste projeto.",
            ));
        };
        if !database_servers::creatable_name(&database) || !database_servers::creatable_name(&user)
        {
            return Err(DatabaseFailure::plain(ServerError::InvalidName.to_string()));
        }
        let generate_in = generated_password_file(requirement, &credentials)?;
        let path = self.environment_path.clone();
        let Some(engine) = ready_container_engine(path.as_deref()) else {
            return Err(DatabaseFailure {
                blocks_start: false,
                reason: no_container_engine(kind),
                fix: Some(DatabaseFix::OpenContainers),
                detail_fix: None,
                retry: false,
                details: vec![],
            });
        };
        let planned =
            sql_server_container::planned(kind, engine, port).map_err(DatabaseFailure::plain)?;
        Ok(SqlServerRequest {
            kind,
            planned,
            project: project_path.to_path_buf(),
            requirement: requirement.clone(),
            engine,
            port,
            database,
            user,
            password: credentials.password_for_setup(),
            replaces,
            accepted: false,
            path,
            generate_in,
        })
    }

    fn spawn_job(
        &mut self,
        project: &Path,
        engine: &'static str,
        visible: bool,
        work: impl FnOnce(&Sender<JobEvent>, &Cancel) -> JobResult + Send + 'static,
    ) {
        let (sender, receiver) = std::sync::mpsc::channel();
        if visible {
            self.database.failures.remove(project);
            self.database.notes.remove(project);
            self.database.cancelled.remove(project);
        }
        let cancel = Cancel::default();
        self.database.jobs.insert(
            project.to_path_buf(),
            DatabaseJob {
                engine,
                step: DatabaseStep::Preparing,
                visible,
                cancellable: false,
                cancel: cancel.clone(),
                receiver,
            },
        );
        std::thread::spawn(move || {
            // A panic in a library (a TLS backend, a driver) must not leave the card on
            // "Preparando…" forever: it becomes a failure the card can show.
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&sender, &cancel)))
                    .unwrap_or_else(|panic| {
                        JobResult::Failed(JobFailure::interrupted(panic_text(panic.as_ref())))
                    });
            let _ = sender.send(JobEvent::Done(result));
        });
    }

    /// A preparation started by "Iniciar" that reads "Cancelar o preparo" (T056).
    fn spawn_cancellable_job(
        &mut self,
        project: &Path,
        engine: &'static str,
        visible: bool,
        work: impl FnOnce(&Sender<JobEvent>, &Cancel) -> JobResult + Send + 'static,
    ) {
        self.spawn_job(project, engine, visible, work);
        if let Some(job) = self.database.jobs.get_mut(project) {
            job.cancellable = true;
        }
    }

    /// "Cancelar o preparo": acknowledged at once; the job stops at its next check. The
    /// notification, a live region, makes screen readers announce it (T056, CA-7).
    pub(super) fn cancel_database_preparation(&mut self, project: &Path) {
        if let Some(job) = self.database.jobs.get(project)
            && job.cancel_state() == Some(false)
        {
            job.cancel.request();
            self.notify(CANCELLING);
        }
    }

    /// A start stopped at the database: remembered on the card. A `.env` the app changed for
    /// this start goes back first, only if it is still what the app wrote.
    pub(super) fn record_database_failure(&mut self, project: &Path, mut failure: DatabaseFailure) {
        if let Some(change) = self.database.port_changes.remove(project) {
            match restore_env(&change) {
                Ok(()) => failure.details.push(format!(
                    "A porta voltou para {} em {}; a cópia continua em {}.",
                    change.from,
                    display_path(&change.env),
                    display_path(&change.backup)
                )),
                Err(why) => {
                    failure.details.insert(0, why);
                    failure
                        .details
                        .push(format!("Cópia: {}", display_path(&change.backup)));
                    failure.reason = ENV_NOT_RESTORED.into();
                    failure.fix = None;
                }
            }
        }
        self.notify(failure.reason.clone());
        self.database
            .failures
            .insert(project.to_path_buf(), failure);
    }

    /// Reads the progress of database jobs; a finished preparation starts the project again.
    pub(super) fn poll_database_jobs(&mut self, ctx: &egui::Context) {
        if !self.database.checked_left_running {
            self.database.checked_left_running = true;
            self.check_databases_left_running();
        }
        self.poll_left_running_containers();
        let mut finished = vec![];
        for (project, job) in &mut self.database.jobs {
            loop {
                match job.receiver.try_recv() {
                    Ok(JobEvent::Step(step)) => job.step = step,
                    Ok(JobEvent::Done(result)) => {
                        finished.push((project.clone(), result));
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    // The job's thread ended without a result: never "Preparando…" forever.
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        finished.push((
                            project.clone(),
                            JobResult::Failed(JobFailure::interrupted(
                                "a tarefa do banco de dados terminou sem resultado".into(),
                            )),
                        ));
                        break;
                    }
                }
            }
        }
        if !self.database.jobs.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        for (project, result) in finished {
            self.database.jobs.remove(&project);
            match result {
                JobResult::Ready {
                    server_id,
                    actions,
                    new_data,
                    note,
                } => {
                    if !self.database.session_servers.contains(&server_id) {
                        self.database.session_servers.push(server_id);
                    }
                    self.database.damaged_starts.remove(&project);
                    let mut lines = actions;
                    if let Some(change) = self.database.port_changes.remove(&project) {
                        lines.push(format!(
                            "porta alterada de {} para {} em {}; cópia em {}",
                            change.from,
                            change.to,
                            display_path(&change.env),
                            display_path(&change.backup)
                        ));
                    }
                    if let Some(kept) = new_data {
                        lines.push(format!(
                            "banco novo criado; os dados anteriores estão em {}",
                            display_path(&kept)
                        ));
                        self.database
                            .notes
                            .insert(project.clone(), NEW_DATA_NOTE.into());
                    }
                    if let Some(note) = note {
                        self.database.notes.insert(project.clone(), note);
                    }
                    self.database.actions.insert(project.clone(), lines);
                    self.refresh_project_environment(&project);
                    self.start_project(&project);
                }
                JobResult::Failed(failure) => {
                    let failure = self.failure_from_job(&project, failure);
                    self.record_database_failure(&project, failure);
                    self.refresh_project_environment(&project);
                }
                JobResult::Stopped(result) => {
                    match result {
                        Ok(()) => {
                            // What a cancelled preparation left running is now stopped (T056).
                            if self
                                .database
                                .failures
                                .get(&project)
                                .is_some_and(|failure| failure.blocks_start)
                            {
                                self.database.failures.remove(&project);
                            }
                            self.notify("Banco de dados parado.");
                        }
                        Err(error) => self.notify(error),
                    }
                    self.refresh_project_environment(&project);
                }
                JobResult::Tested(test) => {
                    if let Some(test) = test {
                        self.database.remote_tests.insert(project, test);
                    }
                }
                // The new result replaces the old one: the card and the page follow it.
                JobResult::Retested(requirement, test) => {
                    if let Some(environment) = self.project_environments.get_mut(&project) {
                        for status in environment
                            .databases
                            .iter_mut()
                            .filter(|status| status.requirement == requirement)
                        {
                            status.connection = test.clone();
                        }
                    }
                    // After "Alterar e testar", the result in words (T040, CA-7).
                    self.credential_test_finished(&project, test.as_ref());
                }
                JobResult::Cancelled(outcome) => self.preparation_cancelled(&project, outcome),
            }
        }
    }

    /// The end of "Cancelar o preparo" (T056): "Parado" when nothing of this attempt is left
    /// running, "Com problema" with Iniciar blocked otherwise. A `.env` changed for this start
    /// goes back, as when the person gives up a confirmation.
    fn preparation_cancelled(&mut self, project: &Path, outcome: CancelOutcome) {
        if let Some(id) = outcome.server_id
            && !self.database.session_servers.contains(&id)
        {
            self.database.session_servers.push(id);
        }
        if !outcome.left.is_empty() {
            let mut failure = DatabaseFailure::plain(CANCEL_INCOMPLETE);
            failure.blocks_start = true;
            failure.details = outcome.left;
            failure.details.extend(outcome.kept);
            self.record_database_failure(project, failure);
        } else if let Some(change) = self.database.port_changes.remove(project)
            && let Err(why) = restore_env(&change)
        {
            let mut failure = DatabaseFailure::plain(ENV_NOT_RESTORED);
            failure.details = vec![why, format!("Cópia: {}", display_path(&change.backup))];
            failure.details.extend(outcome.kept);
            self.record_database_failure(project, failure);
        } else {
            self.database
                .actions
                .insert(project.to_path_buf(), outcome.kept);
            self.database.cancelled.insert(project.to_path_buf());
            self.notify(PREPARATION_CANCELLED);
        }
        self.refresh_project_environment(project);
    }

    /// Turns a job failure into the card's reason and, where safe, its fix.
    fn failure_from_job(&mut self, project: &Path, failure: JobFailure) -> DatabaseFailure {
        let mut result = DatabaseFailure::plain(failure.message.clone());
        result.details.extend(failure.details.iter().cloned());
        // The app's server did not start: another try may pass (a locked file, an antivirus).
        result.retry = failure.server_id.is_some() && failure.outcome.is_none();
        match failure.recovery {
            Some(DatabaseFix::OpenContainers) => {
                result.retry = false;
                result.fix = Some(DatabaseFix::OpenContainers);
            }
            Some(fix @ (DatabaseFix::NewSqlServer | DatabaseFix::NewContainer(_))) => {
                result.retry = false;
                result.detail_fix = Some(fix);
                result.details.push(format!(
                    "{} cria outro container e outro volume; o volume atual é mantido, com os dados.",
                    fix.label()
                ));
            }
            _ => {}
        }
        if failure.damaged {
            let count = self
                .database
                .damaged_starts
                .entry(project.to_path_buf())
                .or_default();
            *count += 1;
            // Only after two starts that failed with recognized damage.
            if *count >= 2 {
                result.fix = Some(DatabaseFix::NewData);
            }
            result
                .details
                .push("O registro do servidor indica dados danificados.".into());
        } else {
            self.database.damaged_starts.remove(project);
        }
        if failure.outcome == Some(ConnectionOutcome::AccessDenied) && failure.server_id.is_some() {
            result.reason = "O banco não aceitou os dados de acesso deste projeto.".into();
            let shared = self
                .project_environments
                .get(project)
                .map(Self::managed_requirements)
                .unwrap_or_default()
                .first()
                .map(|requirement| {
                    let user = read_credentials(requirement).user;
                    self.projects_sharing(
                        project,
                        requirement.engine,
                        requirement.port.unwrap_or_default(),
                        user.as_deref(),
                    )
                })
                .unwrap_or_default();
            let refusal = self
                .project_environments
                .get(project)
                .map(Self::managed_requirements)
                .unwrap_or_default()
                .first()
                .and_then(|requirement| {
                    generated_password_file(requirement, &read_credentials(requirement)).err()
                });
            if let Some(refusal) = refusal {
                result.reason = refusal.reason;
                result.details.extend(refusal.details);
            } else if shared.is_empty() {
                result.fix = Some(DatabaseFix::FixPassword);
            } else {
                let names: Vec<_> = shared.into_iter().map(|(_, name)| name).collect();
                result.details.push(format!(
                    "O usuário também é usado por: {}. Corrija a senha na configuração deste projeto.",
                    names.join(", ")
                ));
            }
        }
        result
    }

    pub(super) fn refresh_project_environment(&mut self, project_path: &Path) {
        if let Some(project) = self
            .projects
            .iter()
            .find(|project| project.path == project_path)
        {
            let environment = inspect_project_environment(
                project,
                &self.managed.processes,
                self.environment_path.as_deref(),
            );
            self.project_environments
                .insert(project_path.to_path_buf(), environment);
        }
    }

    /// The card's database extras, for the grid.
    pub(super) fn database_card_extras(&self, project_path: &Path) -> DatabaseCardExtras {
        let mut extras = DatabaseCardExtras {
            failure: self.database.failures.get(project_path).cloned(),
            remote_test: self.database.remote_tests.get(project_path).cloned(),
            lines: self
                .database
                .actions
                .get(project_path)
                .cloned()
                .unwrap_or_default(),
            ..DatabaseCardExtras::default()
        };
        let Some(environment) = self.project_environments.get(project_path) else {
            return extras;
        };
        for status in &environment.databases {
            let requirement = &status.requirement;
            if !local_server(requirement)
                && requirement.compose_service.is_none()
                && looked_after(requirement.engine)
                && requirement.host.is_some()
            {
                extras.remote = true;
            }
            if let Some(managed) = &status.managed {
                extras.lines.push(managed.summary.clone());
                if managed.running {
                    extras.stop_blocked_by = self
                        .projects_sharing(
                            project_path,
                            requirement.engine,
                            requirement.port.unwrap_or_default(),
                            None,
                        )
                        .into_iter()
                        .filter(|(path, _)| self.managed.project_is_running(path))
                        .map(|(_, name)| name)
                        .collect();
                    extras.can_stop = !self.managed.project_is_running(project_path)
                        && extras.stop_blocked_by.is_empty();
                }
            }
        }
        extras
    }

    /// A fix button of the card or of "Detalhes técnicos": opens its confirmation.
    pub(super) fn ask_database_fix(&mut self, project_path: &Path, fix: DatabaseFix) {
        let Some(requirement) = self
            .project_environments
            .get(project_path)
            .map(Self::managed_requirements)
            .and_then(|requirements| requirements.into_iter().next())
        else {
            return;
        };
        let Some(port) = requirement.port else {
            return;
        };
        let kind = container_kind_here(requirement.engine);
        let sql_server = database_root()
            .filter(|_| kind.is_some())
            .and_then(|root| sql_server_container::find(&root, port))
            .filter(|server| Some(server.kind) == kind);
        match fix {
            DatabaseFix::OpenContainers => {
                self.touch_project(project_path);
                // The engine is turned on in Ambiente, where the app's containers are too
                // (T038.04).
                self.page = Page::Environment;
                return;
            }
            DatabaseFix::NewSqlServer | DatabaseFix::NewContainer(_) => {
                let kind = kind.unwrap_or_default();
                match self.sql_server_request(kind, project_path, &requirement, sql_server) {
                    Ok(request) => self.database.sql_confirmation = Some(request),
                    Err(failure) => self.record_database_failure(project_path, failure),
                }
                return;
            }
            _ => {}
        }
        let engine = engine_key(requirement.engine).unwrap_or_default();
        let server = database_root()
            .as_deref()
            .and_then(|root| database_servers::find_server(root, engine, port))
            .map(|server| server.id)
            .or_else(|| sql_server.map(|server| format!("{SQL_PREFIX}{}", server.id)));
        self.database.fix_confirmation = match fix {
            DatabaseFix::OtherPort => {
                let Some(to) = free_port_after(requirement.engine.default_port().unwrap_or(port))
                else {
                    self.notify("Não foi encontrada uma porta livre para o banco deste projeto.");
                    return;
                };
                Some(FixConfirmation::OtherPort {
                    project: project_path.to_path_buf(),
                    env: requirement.source.clone(),
                    from: port,
                    to,
                })
            }
            DatabaseFix::FixPassword => server.map(|server_id| {
                let credentials = read_credentials(&requirement);
                FixConfirmation::FixPassword {
                    project: project_path.to_path_buf(),
                    server_id,
                    user: credentials.user.clone().unwrap_or_default(),
                    generate_in: database_password::needs_generated_password(
                        &requirement,
                        &credentials,
                    )
                    .then(|| requirement.source.clone()),
                    requirement: requirement.clone(),
                }
            }),
            DatabaseFix::NewData => {
                server
                    .filter(|server_id| sql_id(server_id).is_none())
                    .map(|server_id| FixConfirmation::NewData {
                        project: project_path.to_path_buf(),
                        server_id,
                        requirement: requirement.clone(),
                    })
            }
            DatabaseFix::OpenContainers
            | DatabaseFix::NewSqlServer
            | DatabaseFix::NewContainer(_) => None,
        };
    }

    /// "Parar o banco de dados" in "Detalhes técnicos": only the app's server, only when no
    /// project that uses it is running.
    pub(super) fn stop_project_database(&mut self, project_path: &Path) {
        let extras = self.database_card_extras(project_path);
        if !extras.can_stop {
            return;
        }
        let Some(server) = self
            .project_environments
            .get(project_path)
            .and_then(|environment| {
                environment
                    .databases
                    .iter()
                    .find_map(|status| status.managed.clone())
            })
        else {
            return;
        };
        self.stop_managed_server(project_path, server);
    }

    /// Stops one server the app created, for the databases of Ambiente (T037.06): the row
    /// names the server, so a project with more than one never stops the wrong one. The caller
    /// checks that no project using it is running.
    pub(super) fn stop_managed_server(&mut self, project_path: &Path, server: ManagedInfo) {
        if let Some(id) = sql_id(&server.id).map(str::to_owned) {
            let path = self.environment_path.clone();
            self.spawn_job(project_path, "", false, move |_, _| {
                let Some(server) = database_root().and_then(|root| {
                    sql_server_container::load_registry(&root)
                        .into_iter()
                        .find(|known| known.id == id)
                }) else {
                    return JobResult::Stopped(Err("o servidor não está mais registrado".into()));
                };
                JobResult::Stopped(sql_server_container::stop(&server, path.as_deref()))
            });
            return;
        }
        self.spawn_job(project_path, "", false, move |_, _| {
            let Some(root) = database_root() else {
                return JobResult::Stopped(Err(
                    "a pasta do LocalCodePilot não foi encontrada".into()
                ));
            };
            let Some(mut server) = database_servers::load_registry(&root)
                .into_iter()
                .find(|known| known.id == server.id)
            else {
                return JobResult::Stopped(Err("o servidor não está mais registrado".into()));
            };
            JobResult::Stopped(
                database_servers::stop(&mut server, &root, &SystemVault)
                    .map_err(|error| error.to_string()),
            )
        });
    }

    /// "Testar conexão" of a remote database, in "Detalhes técnicos".
    pub(super) fn test_remote_database(&mut self, project_path: &Path) {
        let Some(requirement) =
            self.project_environments
                .get(project_path)
                .and_then(|environment| {
                    environment
                        .databases
                        .iter()
                        .map(|status| status.requirement.clone())
                        .find(|requirement| {
                            !local_server(requirement) && requirement.compose_service.is_none()
                        })
                })
        else {
            return;
        };
        self.test_remote_requirement(project_path, requirement);
    }

    /// The database whose login the server refused or whose database is missing: the one
    /// "Testar conexão de novo" tests again (T039.01).
    pub(super) fn rejected_database(&self, project_path: &Path) -> Option<DatabaseRequirement> {
        self.project_environments
            .get(project_path)?
            .databases
            .iter()
            .find(|status| status.rejection().is_some())
            .map(|status| status.requirement.clone())
    }

    /// "Testar conexão de novo": logs in again with the project's data. Reads only; nothing
    /// changes in the database.
    pub(super) fn retest_database(&mut self, project_path: &Path) {
        let Some(requirement) = self.rejected_database(project_path) else {
            return;
        };
        self.retest_requirement(project_path, requirement);
    }

    /// Logs in again to one database with the project's data, in the background. Reads only.
    pub(super) fn retest_requirement(
        &mut self,
        project_path: &Path,
        requirement: DatabaseRequirement,
    ) {
        self.spawn_job(project_path, "", false, move |_, _| {
            let test = test_connection(
                &requirement,
                &read_credentials(&requirement),
                Duration::from_secs(5),
            );
            JobResult::Retested(requirement, test)
        });
    }

    /// Tests one remote database, for the row of the databases of Ambiente that shows it.
    pub(super) fn test_remote_requirement(
        &mut self,
        project_path: &Path,
        requirement: DatabaseRequirement,
    ) {
        self.spawn_job(project_path, "", false, move |_, _| {
            JobResult::Tested(test_remote_connection(
                &requirement,
                &read_credentials(&requirement),
                Duration::from_secs(10),
            ))
        });
    }

    /// The first-time confirmation (CA-3), with the texts agreed with product.
    pub(super) fn show_database_confirmation(&mut self, root_ui: &mut egui::Ui) {
        self.show_fix_confirmation(root_ui);
        self.show_sql_server_confirmation(root_ui);
        let Some(request) = self.database.confirmation.clone() else {
            return;
        };
        let mut open = true;
        let mut cancel = false;
        let mut confirm = false;
        let mut retry = false;
        let shown = egui::Window::new("Preparar banco de dados para este projeto?")
            .id(egui::Id::unique("database-prepare-confirmation"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(520.0)
            .show(root_ui, |ui| {
                let size = size_label(request.package.size_bytes);
                if request.new_server {
                    ui.label(format!(
                        "O LocalCodePilot vai baixar {} ({size}), criar o banco {} e o usuário {}. O servidor aceitará conexões só deste computador. O programa e os dados ficarão na pasta do LocalCodePilot. Ao fechar o aplicativo, tentaremos encerrar o servidor; os dados permanecerão.",
                        request.engine_label(),
                        request.database,
                        request.user
                    ));
                }
                if let Some(file) = &request.generate_in {
                    ui.add_space(6.0);
                    ui.label(database_password::prepare_paragraph(file));
                }
                if request.new_server {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("Download: {size}")).color(theme::MUTED));
                    ui.label(
                        RichText::new(format!(
                            "Espaço necessário após o preparo: {}",
                            size_label(request.package.space_bytes)
                        ))
                        .color(theme::MUTED),
                    );
                }
                egui::CollapsingHeader::new("Detalhes técnicos")
                    .id_salt("database-prepare-details")
                    .show(ui, |ui| {
                        let folder = database_root().unwrap_or_default();
                        for line in [
                            format!(
                                "{} {} em 127.0.0.1:{}",
                                request.engine_label(),
                                request.package.version,
                                request.port
                            ),
                            format!("Pasta: {}", display_path(&folder)),
                            format!("Configuração: {}", display_path(&request.requirement.source)),
                            format!("Origem do pacote: {}", request.package.url),
                            format!("SHA-256 conferido: {}", request.package.sha256),
                        ] {
                            ui.label(RichText::new(line).color(theme::MUTED).size(12.0));
                        }
                    });
                ui.add_space(10.0);
                if !request.missing_runtime.is_empty() {
                    ui.colored_label(
                        theme::WARNING,
                        format!(
                            "Para preparar {}, este computador precisa do Microsoft Visual C++ Redistributable. Instale-o pelo site oficial e depois escolha Tentar de novo.",
                            request.engine_label()
                        ),
                    );
                    ui.add_space(6.0);
                }
                ui.horizontal(|ui| {
                    let not_now = ui.button("Agora não");
                    focus_safe_choice_once(ui, PREPARE_FOCUS, &not_now);
                    if not_now.clicked() {
                        cancel = true;
                    }
                    if request.missing_runtime.is_empty() {
                        if ui
                            .add(egui::Button::new("Preparar e iniciar").fill(theme::PRIMARY_FILL))
                            .clicked()
                        {
                            confirm = true;
                        }
                    } else if ui.button("Tentar de novo").clicked() {
                        retry = true;
                    }
                });
            });
        if escape_pressed(root_ui) {
            cancel = true;
        }
        if !(confirm || retry || cancel || !open) {
            super::notice::keep_focus_inside(
                root_ui.ctx(),
                shown.as_ref().map(|shown| &shown.response),
            );
        }
        if confirm || retry || cancel || !open {
            forget_first_focus(root_ui, PREPARE_FOCUS);
        }
        let project = request.project.clone();
        if confirm {
            self.database.confirmation = None;
            let mut request = request;
            // The file first (T048); the server gets the same password in the job.
            if let Some(file) = request.generate_in.clone() {
                match database_password::write_generated_password(&file) {
                    Ok(password) => request.password = password,
                    Err(why) => {
                        self.record_database_failure(&project, password_impediment(&file, why));
                        return;
                    }
                }
            }
            self.spawn_cancellable_job(
                &project,
                request.engine_label(),
                true,
                move |sender, cancel| run_start_job(&request, sender, cancel),
            );
        } else if retry {
            self.database.confirmation = None;
            self.start_project(&project);
        } else if cancel || !open {
            self.database.confirmation = None;
            // A `.env` changed for this start goes back when the person gives up.
            if let Some(change) = self.database.port_changes.remove(&project)
                && let Err(why) = restore_env(&change)
            {
                let mut failure = DatabaseFailure::plain(ENV_NOT_RESTORED);
                failure.details = vec![why, format!("Cópia: {}", display_path(&change.backup))];
                self.database.failures.insert(project, failure);
            }
        }
    }

    /// A new SQL Server container: the person reads and accepts Microsoft's license terms
    /// (never accepted by the app) and sees where the data stays.
    fn show_sql_server_confirmation(&mut self, root_ui: &mut egui::Ui) {
        let Some(mut request) = self.database.sql_confirmation.clone() else {
            return;
        };
        match sql_server_confirmation_window(root_ui, &mut request) {
            SqlChoice::Cancel => self.database.sql_confirmation = None,
            SqlChoice::Waiting => self.database.sql_confirmation = Some(request),
            SqlChoice::Confirm => {
                self.database.sql_confirmation = None;
                let project = request.project.clone();
                let mut request = request;
                if let Some(file) = request.generate_in.clone() {
                    match database_password::write_generated_password(&file) {
                        Ok(password) => request.password = password,
                        Err(why) => {
                            self.record_database_failure(&project, password_impediment(&file, why));
                            return;
                        }
                    }
                }
                self.spawn_cancellable_job(
                    &project,
                    kind_name(request.kind),
                    true,
                    move |sender, cancel| run_sql_prepare_job(&request, sender, cancel),
                );
            }
        }
    }
    fn show_fix_confirmation(&mut self, root_ui: &mut egui::Ui) {
        let Some(confirmation) = self.database.fix_confirmation.clone() else {
            return;
        };
        let (title, text, button) = match &confirmation {
            FixConfirmation::OtherPort { from, to, .. } => (
                "Usar outra porta?",
                format!(
                    "Para conectar este projeto ao banco do LocalCodePilot, vamos mudar a porta de {from} para {to} em .env. Guardaremos uma cópia da configuração atual. Isso pode fazer o projeto usar outro banco de dados."
                ),
                "Alterar e iniciar",
            ),
            FixConfirmation::FixPassword {
                user, generate_in, ..
            } => (
                "Corrigir conexão?",
                match generate_in {
                    Some(file) => database_password::fix_text(user, file),
                    None => format!(
                        "Vamos trocar, no banco gerenciado pelo LocalCodePilot, a senha do usuário {user} pela senha configurada neste projeto. Outros projetos que usam esse usuário podem precisar atualizar a conexão."
                    ),
                },
                "Corrigir e iniciar",
            ),
            FixConfirmation::NewData { .. } => (
                "Criar banco novo?",
                "Não foi possível iniciar o banco com os dados atuais. Podemos guardar a pasta atual e criar outra. O projeto poderá abrir com um banco vazio; seus dados anteriores continuarão guardados.".to_owned(),
                "Criar banco novo",
            ),
        };
        let mut open = true;
        let mut cancel = false;
        let mut confirm = false;
        egui::Window::new(title)
            .id(egui::Id::unique("database-fix-confirmation"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(500.0)
            .show(root_ui, |ui| {
                ui.label(text);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let not_now = ui.button("Agora não");
                    focus_safe_choice_once(ui, FIX_FOCUS, &not_now);
                    if not_now.clicked() {
                        cancel = true;
                    }
                    if ui
                        .add(egui::Button::new(button).fill(theme::PRIMARY_FILL))
                        .clicked()
                    {
                        confirm = true;
                    }
                });
            });
        if escape_pressed(root_ui) {
            cancel = true;
        }
        if confirm || cancel || !open {
            forget_first_focus(root_ui, FIX_FOCUS);
        }
        if cancel || !open {
            self.database.fix_confirmation = None;
            return;
        }
        if !confirm {
            return;
        }
        self.database.fix_confirmation = None;
        match confirmation {
            FixConfirmation::OtherPort {
                project,
                env,
                from,
                to,
            } => match change_env_port(&env, from, to, &env_copies_directory()) {
                Ok(change) => {
                    self.database.failures.remove(&project);
                    self.database.port_changes.insert(project.clone(), change);
                    self.refresh_project_environment(&project);
                    self.start_project(&project);
                }
                Err(why) => self.record_database_failure(&project, DatabaseFailure::plain(why)),
            },
            FixConfirmation::FixPassword {
                project,
                server_id,
                requirement,
                user,
                generate_in,
            } => {
                // The file first (T048): the job then reads the new password from it.
                if let Some(file) = &generate_in
                    && let Err(why) = database_password::write_generated_password(file)
                {
                    self.record_database_failure(&project, password_impediment(file, why));
                    return;
                }
                let engine = requirement.engine.label();
                self.spawn_job(&project, engine, true, move |_, _| {
                    run_fix_password_job(&server_id, &requirement, &user)
                });
            }
            FixConfirmation::NewData {
                project,
                server_id,
                requirement,
            } => {
                let engine = requirement.engine.label();
                self.spawn_job(&project, engine, true, move |sender, _| {
                    run_new_data_job(&server_id, &requirement, sender)
                });
            }
        }
    }

    /// On close: the clean shutdown of every server the app started, and of every other server
    /// or container proven to be the app's that is still running (one whose first preparation
    /// was interrupted by this close, T031). One that does not stop in time is left running and
    /// remembered, never forced.
    pub(super) fn stop_session_databases(&mut self) {
        let Some(root) = database_root() else {
            return;
        };
        let mut ids = std::mem::take(&mut self.database.session_servers);
        ids.extend(running_app_servers(&root, self.environment_path.as_deref()));
        ids.sort();
        ids.dedup();
        for id in ids {
            if let Some(id) = sql_id(&id) {
                if let Some(server) = sql_server_container::load_registry(&root)
                    .into_iter()
                    .find(|server| server.id == id)
                    && sql_server_container::stop(&server, self.environment_path.as_deref())
                        .is_err()
                {
                    let _ = sql_server_container::mark_stop_failed(&root, &server, true);
                }
                continue;
            }
            let Some(mut server) = database_servers::load_registry(&root)
                .into_iter()
                .find(|server| server.id == id)
            else {
                continue;
            };
            if database_servers::stop(&mut server, &root, &SystemVault).is_err() {
                let _ = database_servers::mark_stop_failed(&root, &server, true);
            }
        }
    }

    /// At start: a server that did not stop when the app last closed is reported only if it
    /// is still the app's and still running; otherwise the mark is cleared. A server of the app
    /// that is running without the mark (the app closed during its first preparation, or did
    /// not close normally) is reported the same way and stopped at the next close (T031).
    pub(super) fn check_databases_left_running(&mut self) {
        let Some(root) = database_root() else {
            return;
        };
        for server in database_servers::load_registry(&root)
            .into_iter()
            .filter(|server| server.stop_failed || server.process_id.is_some())
        {
            match database_servers::recognize(&server) {
                Recognition::Managed => {
                    self.database.session_servers.push(server.id.clone());
                    self.notify_important(left_running_notice(server.stop_failed, None));
                }
                Recognition::NotRunning | Recognition::Existing { .. } => {
                    let _ = database_servers::mark_stop_failed(&root, &server, false);
                }
            }
        }
        // Containers: every one of the app's, on a thread, so an engine that is off and slow
        // to answer never holds the first frame.
        let containers = sql_server_container::load_registry(&root);
        if containers.is_empty() {
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let path = self.environment_path.clone();
        std::thread::spawn(move || {
            let mut running = vec![];
            for server in containers {
                if sql_server_container::state(&server, path.as_deref())
                    == Ok(ContainerState::Running)
                {
                    running.push((
                        format!("{SQL_PREFIX}{}", server.id),
                        server.kind,
                        server.stop_failed,
                    ));
                } else if server.stop_failed {
                    let _ = sql_server_container::mark_stop_failed(&root, &server, false);
                }
            }
            let _ = sender.send(running);
        });
        self.database.left_running_containers = Some(receiver);
    }

    fn poll_left_running_containers(&mut self) {
        let Some(receiver) = &self.database.left_running_containers else {
            return;
        };
        let Ok(running) = receiver.try_recv() else {
            return;
        };
        self.database.left_running_containers = None;
        for (id, kind, flagged) in running {
            if !self.database.session_servers.contains(&id) {
                self.database.session_servers.push(id);
            }
            self.notify_important(left_running_notice(flagged, Some(kind)));
        }
    }
}

/// The notice at start for a server or container of the app that is still running: the one
/// after a close that could not stop it, or the one for a server left running without that
/// mark (the app closed during a first preparation or did not close normally, T031).
fn left_running_notice(flagged: bool, kind: Option<ContainerKind>) -> String {
    match (flagged, kind) {
        (true, None) => {
            "O banco de dados não parou quando o aplicativo foi fechado e ainda está rodando."
                .into()
        }
        (true, Some(kind)) => format!(
            "O {} não parou quando o aplicativo foi fechado e ainda está rodando.",
            kind_name(kind)
        ),
        (false, _) => "Um banco de dados do LocalCodePilot continuou rodando após o fechamento anterior. Ao fechar o aplicativo, tentaremos pará-lo normalmente; seus dados permanecerão guardados.".into(),
    }
}

/// Servers and containers proven to be the app's that are running now, as session ids: the
/// same proofs as everywhere else (PID, start time, program, data folder and PID file for a
/// server; name, label and pinned image for a container). Anything else is never touched.
fn running_app_servers(root: &Path, path: Option<&std::ffi::OsStr>) -> Vec<String> {
    let mut ids: Vec<String> = database_servers::load_registry(root)
        .into_iter()
        .filter(|server| server.process_id.is_some())
        .filter(|server| database_servers::recognize(server) == Recognition::Managed)
        .map(|server| server.id)
        .collect();
    ids.extend(
        sql_server_container::load_registry(root)
            .into_iter()
            .filter(|server| {
                sql_server_container::state(server, path) == Ok(ContainerState::Running)
            })
            .map(|server| format!("{SQL_PREFIX}{}", server.id)),
    );
    ids
}

const PREPARE_FOCUS: &str = "database-prepare-confirmation";
const FIX_FOCUS: &str = "database-fix-confirmation";
const SQL_FOCUS: &str = "sql-server-confirmation";

fn first_focus_id(key: &'static str) -> egui::Id {
    egui::Id::unique(("first-focus", key))
}

/// The database confirmations open with the focus on the safe choice, as the app's other
/// confirmations do: opened from the keyboard, it would stay on the button behind the
/// window. Tab reaches the main action.
fn focus_safe_choice_once(ui: &egui::Ui, key: &'static str, button: &egui::Response) {
    let id = first_focus_id(key);
    if !ui
        .ctx()
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(false)
    {
        button.request_focus();
        ui.ctx().data_mut(|data| data.insert_temp(id, true));
    }
}

/// A closed confirmation forgets it was focused, so the next one starts on the safe choice.
fn forget_first_focus(ui: &egui::Ui, key: &'static str) {
    ui.ctx()
        .data_mut(|data| data.remove::<bool>(first_focus_id(key)));
}

/// Escape cancels a database confirmation, as "Agora não" does.
fn escape_pressed(ui: &egui::Ui) -> bool {
    ui.input(|input| input.key_pressed(egui::Key::Escape))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SqlChoice {
    Waiting,
    Cancel,
    /// Only with the terms accepted.
    Confirm,
}

/// "Preparar SQL Server para este projeto?": what is downloaded, where the data stays, the
/// terms checkbox (unchecked) and "Preparar e iniciar", enabled only once it is checked.
fn sql_server_confirmation_window(
    root_ui: &mut egui::Ui,
    request: &mut SqlServerRequest,
) -> SqlChoice {
    if request.kind != ContainerKind::SqlServer {
        return postgres_confirmation_window(root_ui, request);
    }
    let engine_name = if request.engine == "podman" {
        "Podman"
    } else {
        "Docker"
    };
    let mut open = true;
    let mut cancel = false;
    let mut confirm = false;
    egui::Window::new("Preparar SQL Server para este projeto?")
        .id(egui::Id::unique("sql-server-confirmation"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .default_width(540.0)
        .show(root_ui, |ui| {
            ui.label(format!(
                "O LocalCodePilot vai baixar a imagem oficial do SQL Server ({}) e criar um container com o {engine_name}. O SQL Server Developer é gratuito para desenvolvimento e teste, nos termos da Microsoft. Os dados ficarão num volume do {engine_name}. Ao fechar o aplicativo, o LocalCodePilot tentará parar o container.",
                sql_server_container::APPROXIMATE_DOWNLOAD
            ));
            if let Some(old) = &request.replaces {
                ui.add_space(6.0);
                ui.label(format!(
                    "O projeto passará a usar um banco vazio. Os dados anteriores continuam no volume {}.",
                    old.volume()
                ));
            }
            ui.label(
                RichText::new(format!(
                    "Espaço em disco depois do preparo: {}",
                    sql_server_container::APPROXIMATE_SPACE
                ))
                .color(theme::MUTED),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Banco {} e usuário {}, com acesso só a esse banco.",
                    request.database, request.user
                ))
                .color(theme::MUTED),
            );
            egui::CollapsingHeader::new("Detalhes técnicos")
                .id_salt("sql-server-confirmation-details")
                .show(ui, |ui| {
                    for line in [
                        format!(
                            "{} em 127.0.0.1:{}",
                            sql_server_container::VERSION_LABEL,
                            request.port
                        ),
                        format!("Imagem: {}", sql_server_container::IMAGE),
                        format!(
                            "Container e volume: {}",
                            request.planned.container()
                        ),
                        format!("Configuração: {}", display_path(&request.requirement.source)),
                        "Quem administra o motor de containers consegue ver a senha inicial do administrador, que o LocalCodePilot troca logo depois do preparo.".to_owned(),
                    ] {
                        ui.label(RichText::new(line).color(theme::MUTED).size(12.0));
                    }
                });
            ui.add_space(8.0);
            ui.checkbox(
                &mut request.accepted,
                "Li e aceito os termos de licença do Microsoft SQL Server",
            );
            ui.hyperlink_to(
                "Ler os termos de licença (site da Microsoft)",
                sql_server_container::TERMS_URL,
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let not_now = ui.button("Agora não");
                focus_safe_choice_once(ui, SQL_FOCUS, &not_now);
                if not_now.clicked() {
                    cancel = true;
                }
                if ui
                    .add_enabled(
                        request.accepted,
                        egui::Button::new("Preparar e iniciar").fill(theme::PRIMARY_FILL),
                    )
                    .clicked()
                {
                    confirm = true;
                }
            });
        });
    if escape_pressed(root_ui) {
        cancel = true;
    }
    let confirm = confirm && request.accepted;
    if confirm || cancel || !open {
        forget_first_focus(root_ui, SQL_FOCUS);
    }
    if cancel || !open {
        SqlChoice::Cancel
    } else if confirm {
        SqlChoice::Confirm
    } else {
        SqlChoice::Waiting
    }
}
/// "Preparar {motor} para este projeto?" for the containers without license terms: PostgreSQL
/// (T030), MySQL and MariaDB (T032); the texts of the specs.
fn postgres_confirmation_window(
    root_ui: &mut egui::Ui,
    request: &mut SqlServerRequest,
) -> SqlChoice {
    let engine_name = if request.engine == "podman" {
        "Podman"
    } else {
        "Docker"
    };
    let mut open = true;
    let mut cancel = false;
    let mut confirm = false;
    let kind = request.kind;
    let name = kind.name();
    let shown = egui::Window::new(format!("Preparar {name} para este projeto?"))
        .id(egui::Id::unique("postgres-container-confirmation"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .default_width(540.0)
        .show(root_ui, |ui| {
            ui.label(format!(
                "O LocalCodePilot vai baixar a imagem oficial do {name} e criar um container com o {engine_name}. Os dados ficarão num volume do {engine_name} e permanecerão após fechar o aplicativo. O banco aceitará conexões deste computador, em 127.0.0.1. Ao fechar o aplicativo, o LocalCodePilot tentará parar o container."
            ));
            if let Some(old) = &request.replaces {
                ui.add_space(6.0);
                ui.label(format!(
                    "O projeto passará a usar um banco vazio. Os dados anteriores continuam no volume {}.",
                    old.volume()
                ));
            }
            if let Some(file) = &request.generate_in {
                ui.add_space(6.0);
                ui.label(database_password::prepare_paragraph(file));
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Download estimado: {}. Espaço em disco depois do preparo: {}. Banco {} e usuário {}, com acesso só a esse banco.",
                    kind.approximate_download(),
                    kind.approximate_space(),
                    request.database,
                    request.user
                ))
                .color(theme::MUTED),
            );
            egui::CollapsingHeader::new("Detalhes técnicos")
                .id_salt("postgres-container-confirmation-details")
                .show(ui, |ui| {
                    for line in [
                        format!("{name} em 127.0.0.1:{}.", request.port),
                        format!("Imagem: {}.", kind.image()),
                        format!("Container: {}.", request.planned.container()),
                        format!("Volume: {}.", request.planned.volume()),
                        format!("Configuração: {}.", display_path(&request.requirement.source)),
                        "Quem administra o motor de containers pode ver a senha inicial do administrador; o LocalCodePilot a troca logo após o preparo.".to_owned(),
                    ] {
                        ui.label(RichText::new(line).color(theme::MUTED).size(12.0));
                    }
                });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let not_now = ui.button("Agora não");
                focus_safe_choice_once(ui, SQL_FOCUS, &not_now);
                if not_now.clicked() {
                    cancel = true;
                }
                if ui
                    .add(egui::Button::new("Preparar e iniciar").fill(theme::PRIMARY_FILL))
                    .clicked()
                {
                    confirm = true;
                }
            });
        });
    if escape_pressed(root_ui) {
        cancel = true;
    }
    if !(confirm || cancel || !open) {
        super::notice::keep_focus_inside(
            root_ui.ctx(),
            shown.as_ref().map(|shown| &shown.response),
        );
    }
    if confirm || cancel || !open {
        forget_first_focus(root_ui, SQL_FOCUS);
    }
    if cancel || !open {
        SqlChoice::Cancel
    } else if confirm {
        SqlChoice::Confirm
    } else {
        SqlChoice::Waiting
    }
}

/// The file that receives the password the app creates for a PostgreSQL project without one
/// (T048), `None` when none is needed, or the card's impediment when the file cannot be changed
/// safely: then neither the file nor the server is touched (CA-4).
fn generated_password_file(
    requirement: &DatabaseRequirement,
    credentials: &localcodepilot_runtime::database_connection::DatabaseCredentials,
) -> Result<Option<PathBuf>, DatabaseFailure> {
    if !database_password::needs_generated_password(requirement, credentials) {
        return Ok(None);
    }
    let file = &requirement.source;
    let tracked = connection_form_ui::tracked_by_git(file);
    match database_password::generated_password_refusal(file, tracked) {
        Some(why) => Err(password_impediment(file, why)),
        None => Ok(Some(file.clone())),
    }
}

fn password_impediment(file: &Path, why: String) -> DatabaseFailure {
    DatabaseFailure {
        blocks_start: false,
        reason: database_password::impediment(file),
        fix: None,
        detail_fix: None,
        // "Tentar de novo" after the person fixes the file (out of Git, say).
        retry: true,
        details: vec![why],
    }
}

/// The first free port after `default` that no server of the app uses either.
fn free_port_after(default: u16) -> Option<u16> {
    let registered: Vec<u16> = database_root()
        .map(|root| {
            database_servers::load_registry(&root)
                .into_iter()
                .map(|server| server.port)
                .collect()
        })
        .unwrap_or_default();
    (default.saturating_add(1)..default.saturating_add(100)).find(|port| {
        !registered.contains(port)
            && std::net::TcpListener::bind(("127.0.0.1", *port)).is_ok()
            && localcodepilot_core::ports::Port::new(*port)
                .and_then(localcodepilot_platform::ports::listener_process_id)
                .is_none()
    })
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// "Usar outra porta", when the project's file is one where `DB_PORT` sets the port: not a
/// `DATABASE_URL`, Node names or `wp-config.php` (T053). There the card explains without it.
fn other_port(requirement: &DatabaseRequirement) -> Option<DatabaseFix> {
    localcodepilot_runtime::connection_edit::port_setting_editable(&requirement.source)
        .then_some(DatabaseFix::OtherPort)
}

/// `contents` with `DB_PORT` set to `to` (the line is added when missing). Nothing else
/// changes, line endings included.
fn with_port(contents: &str, to: u16) -> String {
    let newline = if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut found = false;
    let mut lines: Vec<String> = contents
        .split(newline)
        .map(|line| {
            let key = line
                .trim_start()
                .strip_prefix("export ")
                .unwrap_or(line.trim_start());
            if key.split('=').next().map(str::trim) == Some("DB_PORT") && !found {
                found = true;
                format!("DB_PORT={to}")
            } else {
                line.to_owned()
            }
        })
        .collect();
    if !found {
        if lines.last().is_some_and(String::is_empty) {
            lines.pop();
            lines.push(format!("DB_PORT={to}"));
            lines.push(String::new());
        } else {
            lines.push(format!("DB_PORT={to}"));
        }
    }
    lines.join(newline)
}

/// "Usar outra porta": a copy of `.env` next to it, then only `DB_PORT` changes.
/// "28/11/2026 às 14:02 (há 2 min)": the date and time of a test in the computer's time zone,
/// or in UTC (said) when the time zone cannot be read (T039.01, CA-2).
fn test_moment(at: std::time::SystemTime) -> String {
    let seconds = at
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let relative = relative_time(seconds);
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(seconds as i64) else {
        return relative;
    };
    let (moment, zone) = match time::UtcOffset::local_offset_at(utc) {
        Ok(offset) => (utc.to_offset(offset), ""),
        Err(_) => (utc, " UTC"),
    };
    format!(
        "{:02}/{:02}/{} às {:02}:{:02}{zone} ({relative})",
        moment.day(),
        u8::from(moment.month()),
        moment.year(),
        moment.hour(),
        moment.minute(),
    )
}

/// Where the copies of a project's configuration go: the app's own folder, never the
/// project's, so a copy holding a password cannot end up in the project's repository
/// (T039.01).
/// A private copy of a project's configuration file before the app changes it (T040), in
/// the app's own folder.
pub(super) fn keep_private_copy(file: &Path, contents: &[u8]) -> Result<PathBuf, String> {
    keep_private_copy_in(&env_copies_directory(), file, contents)
}

/// [`keep_private_copy`] in `directory`: tests keep their copies out of the app's folder.
pub(super) fn keep_private_copy_in(
    directory: &Path,
    file: &Path,
    contents: &[u8],
) -> Result<PathBuf, String> {
    let moment = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let project = file
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "projeto".into());
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".into());
    write_private_copy(directory, &format!("{project}-{name}-{moment}"), contents)
}

/// Why a copy did not go back.
pub(super) enum RestoreRefusal {
    /// The file changed after the app wrote it: the person's edit stays.
    Changed,
    Failed(String),
}

/// Puts `backup` back over `file` only if `file` is still exactly what the app wrote.
pub(super) fn restore_if_unchanged(
    file: &Path,
    backup: &Path,
    written: &str,
) -> Result<(), RestoreRefusal> {
    let current = fs::read(file).map_err(|error| {
        RestoreRefusal::Failed(format!("não foi possível ler a configuração: {error}"))
    })?;
    if sha256_hex(&current) != written {
        return Err(RestoreRefusal::Changed);
    }
    let original = fs::read(backup).map_err(|error| {
        RestoreRefusal::Failed(format!("não foi possível ler a cópia: {error}"))
    })?;
    fs::write(file, &original).map_err(|error| {
        RestoreRefusal::Failed(format!(
            "não foi possível restaurar a configuração: {error}"
        ))
    })
}

fn env_copies_directory() -> PathBuf {
    crate::config::config_directory()
        .unwrap_or_else(std::env::temp_dir)
        .join("copias")
}

/// Writes a copy that only the person can read. On macOS and Linux the folder is created
/// 0700 and the file 0600 from the start, so the copy is never readable by others, and a
/// folder that cannot be made private stops the copy. On Windows the app folder is already
/// in the person's profile.
fn write_private_copy(directory: &Path, name: &str, contents: &[u8]) -> Result<PathBuf, String> {
    use std::io::Write;
    let refused = |error: std::io::Error| format!("não foi possível guardar a cópia: {error}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(refused)?;
        // A folder that already existed keeps its mode: make it private or give up.
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(refused)?;
    }
    #[cfg(not(unix))]
    fs::create_dir_all(directory).map_err(refused)?;
    let path = directory.join(name);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(refused)?;
    file.write_all(contents).map_err(refused)?;
    Ok(path)
}

fn change_env_port(env: &Path, from: u16, to: u16, copies: &Path) -> Result<PortChange, String> {
    let original = fs::read(env)
        .map_err(|error| format!("não foi possível ler {}: {error}", display_path(env)))?;
    // Nanoseconds: two copies in the same second never collide (the file is created new).
    let moment = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let name = env
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| ".env".into());
    // The project's folder name tells copies of different projects apart.
    let project = env
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "projeto".into());
    let backup = write_private_copy(copies, &format!("{project}-{name}-{moment}"), &original)?;
    let changed = with_port(&String::from_utf8_lossy(&original), to);
    fs::write(env, changed.as_bytes())
        .map_err(|error| format!("não foi possível alterar {}: {error}", display_path(env)))?;
    Ok(PortChange {
        env: env.to_path_buf(),
        backup,
        written: sha256_hex(changed.as_bytes()),
        from,
        to,
    })
}

/// Puts the original `.env` back, only if the file is still exactly what the app wrote: a
/// later edit by the person is never overwritten.
fn restore_env(change: &PortChange) -> Result<(), String> {
    let current = fs::read(&change.env)
        .map_err(|error| format!("não foi possível ler a configuração: {error}"))?;
    if sha256_hex(&current) != change.written {
        return Err("A configuração foi alterada depois da troca de porta; o LocalCodePilot não a sobrescreveu.".into());
    }
    let original = fs::read(&change.backup)
        .map_err(|error| format!("não foi possível ler a cópia: {error}"))?;
    fs::write(&change.env, &original)
        .map_err(|error| format!("não foi possível restaurar a configuração: {error}"))?;
    let restored = fs::read(&change.env)
        .map_err(|error| format!("não foi possível conferir a configuração: {error}"))?;
    if restored == original {
        Ok(())
    } else {
        Err("a configuração restaurada não confere com a cópia".into())
    }
}

/// The project's login, which decides whether it can start.
fn project_login(requirement: &DatabaseRequirement) -> Option<ConnectionTest> {
    test_connection(
        requirement,
        &read_credentials(requirement),
        DATABASE_LOGIN_TIMEOUT,
    )
}

/// The project's login on a SQL Server container that has just started: the server lets the
/// administrator in before it finishes recovering the databases, so the first login of the
/// project may fail for a few seconds. A login that keeps failing is reported as it is.
fn sql_project_login(requirement: &DatabaseRequirement) -> Option<ConnectionTest> {
    let started = std::time::Instant::now();
    loop {
        let test = project_login(requirement);
        let connected = test
            .as_ref()
            .is_some_and(|test| test.outcome == ConnectionOutcome::Connected);
        if connected || started.elapsed() >= Duration::from_secs(15) {
            return test;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn login_failure(
    requirement: &DatabaseRequirement,
    test: Option<ConnectionTest>,
    server_id: Option<String>,
) -> JobResult {
    let outcome = test.as_ref().map(|test| test.outcome.clone());
    let status = DatabaseStatus {
        requirement: requirement.clone(),
        available: Some(true),
        connection: test,
        managed: None,
    };
    JobResult::Failed(JobFailure {
        message: status
            .rejection()
            .unwrap_or_else(|| status.card_state(None)),
        outcome,
        server_id,
        damaged: false,
        recovery: None,
        details: vec![],
    })
}

fn registered(root: &Path, id: &str) -> Option<ManagedServer> {
    database_servers::load_registry(root)
        .into_iter()
        .find(|server| server.id == id)
}

/// The end of a cancelled start (T056): the server this attempt started is stopped; nothing
/// the app prepared is deleted, and "Detalhes técnicos" says what stays.
fn cancelled_start(
    root: &Path,
    started: Option<&mut ManagedServer>,
    engine: &str,
    mut kept: Vec<String>,
) -> JobResult {
    let mut outcome = CancelOutcome::default();
    if let Some(server) = started {
        match database_servers::stop(server, root, &SystemVault) {
            Ok(()) => outcome.kept.push(format!(
                "O LocalCodePilot manteve o servidor {engine} preparado e parado para a próxima tentativa ({}).",
                display_path(&server.data_folder())
            )),
            Err(error) => {
                outcome.left.push(format!(
                    "O servidor {engine} iniciado nesta tentativa continua rodando na porta {}: {error}",
                    server.port
                ));
                outcome.server_id = Some(server.id.clone());
            }
        }
    }
    outcome.kept.append(&mut kept);
    JobResult::Cancelled(outcome)
}

/// Prepare or start: package, server, the project's database and user, and the project's
/// own login, which decides. "Cancelar o preparo" is read during the download and after each
/// step (T056).
fn run_start_job(
    request: &DatabaseRequest,
    sender: &Sender<JobEvent>,
    cancel: &Cancel,
) -> JobResult {
    let Some(root) = database_root() else {
        return JobResult::Failed(JobFailure::text(
            "a pasta de dados do aplicativo não foi encontrada",
        ));
    };
    let package = request.package;
    let engine = request.engine_label();
    if !package.is_prepared(&root) {
        let archive = match package.download_cancellable(
            &root,
            |received, total| {
                // The last bytes are followed by the SHA-256 check of the whole file.
                let step = if total > 0 && received >= total {
                    DatabaseStep::Verifying
                } else {
                    DatabaseStep::Downloading { received, total }
                };
                let _ = sender.send(JobEvent::Step(step));
            },
            || cancel.requested(),
        ) {
            Ok(archive) => archive,
            Err(database_packages::PackageError::Cancelled) => {
                return cancelled_start(
                    &root,
                    None,
                    engine,
                    vec![format!(
                        "download do {engine} interrompido; o arquivo parcial foi apagado"
                    )],
                );
            }
            Err(error) => return JobResult::Failed(JobFailure::text(error.to_string())),
        };
        if cancel.requested() {
            return cancelled_start(
                &root,
                None,
                engine,
                vec![format!(
                    "pacote do {engine} baixado e conferido, guardado para a próxima tentativa ({})",
                    display_path(&archive)
                )],
            );
        }
        let _ = sender.send(JobEvent::Step(DatabaseStep::Preparing));
        if let Err(error) = package.prepare(&archive, &root) {
            return JobResult::Failed(JobFailure::text(error.to_string()));
        }
        // The extracted package is what is kept; the zip is not needed any more.
        let _ = fs::remove_file(&archive);
        let missing = localcodepilot_platform::vc_runtime::missing_runtime(
            &package.folder(&root).join(&package.server_program),
            runtime_dlls(&package.engine),
        );
        if !missing.is_empty() {
            return JobResult::Failed(JobFailure::text(format!(
                "Para preparar {}, este computador precisa do Microsoft Visual C++ Redistributable. Instale-o pelo site oficial e depois escolha Tentar de novo.",
                request.engine_label()
            )));
        }
        if cancel.requested() {
            return cancelled_start(
                &root,
                None,
                engine,
                vec![format!(
                    "pacote do {engine} preparado, guardado para a próxima tentativa ({})",
                    display_path(&package.folder(&root))
                )],
            );
        }
    }
    let vault = SystemVault;
    // A server that was already running is never stopped by a cancellation (T056).
    let mut started_here = false;
    let mut server = match database_servers::find_server(&root, &package.engine, request.port) {
        Some(mut server) => {
            match database_servers::recognize(&server) {
                Recognition::Managed => {}
                Recognition::NotRunning => {
                    let _ = sender.send(JobEvent::Step(DatabaseStep::StartingServer));
                    started_here = true;
                    if let Err(error) = database_servers::start(&mut server, &root) {
                        let damaged = matches!(&error, ServerError::StartFailed { log, .. }
                            if database_servers::log_shows_damage(&server.engine, log));
                        return JobResult::Failed(JobFailure {
                            message: error.to_string(),
                            outcome: None,
                            server_id: Some(server.id.clone()),
                            damaged,
                            recovery: None,
                            details: vec![],
                        });
                    }
                }
                Recognition::Existing { reason } => {
                    return JobResult::Failed(JobFailure::text(
                        ServerError::NotManaged(reason).to_string(),
                    ));
                }
            }
            server
        }
        None => {
            let _ = sender.send(JobEvent::Step(DatabaseStep::Preparing));
            started_here = true;
            match database_servers::prepare(package, &root, request.port, &vault) {
                Ok(server) => server,
                Err(error) => return JobResult::Failed(JobFailure::text(error.to_string())),
            }
        }
    };
    if cancel.requested() {
        return cancelled_start(&root, started_here.then_some(&mut server), engine, vec![]);
    }
    let _ = sender.send(JobEvent::Step(DatabaseStep::PreparingProject));
    let mut actions = match database_servers::ensure_project_database(
        &server,
        &vault,
        &request.database,
        &request.user,
        &request.password,
    ) {
        Ok(actions) => actions,
        Err(error) => {
            let mut failure = JobFailure::text(error.to_string());
            failure.server_id = Some(server.id.clone());
            return JobResult::Failed(failure);
        }
    };
    // A password the app created (T048): a user that already existed, with no password, gets
    // the same one as the file.
    if request.generate_in.is_some() {
        if let Err(error) = database_servers::set_project_password(
            &server,
            &vault,
            &request.user,
            &request.password,
        ) {
            let mut failure = JobFailure::text(error.to_string());
            failure.server_id = Some(server.id.clone());
            return JobResult::Failed(failure);
        }
        actions.push(format!(
            "senha criada para o usuário {} e gravada em {}",
            request.user,
            display_path(&request.requirement.source)
        ));
    }
    if cancel.requested() {
        return cancelled_start(&root, started_here.then_some(&mut server), engine, actions);
    }
    let _ = sender.send(JobEvent::Step(DatabaseStep::TestingLogin));
    let test = project_login(&request.requirement);
    // Asked during the test: the project does not start.
    if cancel.requested() {
        return cancelled_start(&root, started_here.then_some(&mut server), engine, actions);
    }
    match test.as_ref().map(|test| &test.outcome) {
        Some(ConnectionOutcome::Connected) => JobResult::Ready {
            server_id: server.id,
            actions,
            new_data: None,
            note: None,
        },
        _ => login_failure(&request.requirement, test, Some(server.id)),
    }
}

/// "Corrigir conexão": the user's password on the app's server becomes the project's.
fn run_fix_password_job(
    server_id: &str,
    requirement: &DatabaseRequirement,
    user: &str,
) -> JobResult {
    let Some(root) = database_root() else {
        return JobResult::Failed(JobFailure::text(
            "a pasta de dados do aplicativo não foi encontrada",
        ));
    };
    let password = read_credentials(requirement).password_for_setup();
    if let Some(id) = sql_id(server_id) {
        let Some(server) = sql_server_container::load_registry(&root)
            .into_iter()
            .find(|server| server.id == id)
        else {
            return JobResult::Failed(JobFailure::text("o servidor não está mais registrado"));
        };
        if let Err(error) =
            sql_server_container::set_project_password(&server, &SystemVault, user, &password)
        {
            return JobResult::Failed(JobFailure::sql(
                server.kind,
                error,
                Some(server_id.to_owned()),
            ));
        }
        let test = project_login(requirement);
        return match test.as_ref().map(|test| &test.outcome) {
            Some(ConnectionOutcome::Connected) => JobResult::Ready {
                server_id: server_id.to_owned(),
                actions: vec![format!(
                    "senha do login {user} atualizada no SQL Server do LocalCodePilot"
                )],
                new_data: None,
                note: None,
            },
            _ => login_failure(requirement, test, Some(server_id.to_owned())),
        };
    }
    let Some(server) = registered(&root, server_id) else {
        return JobResult::Failed(JobFailure::text("o servidor não está mais registrado"));
    };
    if let Err(error) =
        database_servers::set_project_password(&server, &SystemVault, user, &password)
    {
        return JobResult::Failed(JobFailure::text(error.to_string()));
    }
    let test = project_login(requirement);
    match test.as_ref().map(|test| &test.outcome) {
        Some(ConnectionOutcome::Connected) => JobResult::Ready {
            server_id: server.id,
            actions: vec![format!(
                "senha do usuário {user} atualizada no servidor do LocalCodePilot"
            )],
            new_data: None,
            note: None,
        },
        _ => login_failure(requirement, test, Some(server.id)),
    }
}

/// "Criar banco novo": keeps the damaged folder, creates the server again, then the
/// project's database and user, and tests the login.
fn run_new_data_job(
    server_id: &str,
    requirement: &DatabaseRequirement,
    sender: &Sender<JobEvent>,
) -> JobResult {
    let Some(root) = database_root() else {
        return JobResult::Failed(JobFailure::text(
            "a pasta de dados do aplicativo não foi encontrada",
        ));
    };
    let Some(mut server) = registered(&root, server_id) else {
        return JobResult::Failed(JobFailure::text("o servidor não está mais registrado"));
    };
    let _ = sender.send(JobEvent::Step(DatabaseStep::Preparing));
    let vault = SystemVault;
    let kept = match database_servers::recreate_with_new_data(&mut server, &root, &vault) {
        Ok(kept) => kept,
        Err(error) => return JobResult::Failed(JobFailure::text(error.to_string())),
    };
    let credentials = read_credentials(requirement);
    let (Some(database), Some(user)) = (credentials.database.clone(), credentials.user.clone())
    else {
        return login_failure(requirement, project_login(requirement), Some(server.id));
    };
    let mut actions = match database_servers::ensure_project_database(
        &server,
        &vault,
        &database,
        &user,
        &credentials.password_for_setup(),
    ) {
        Ok(actions) => actions,
        Err(error) => return JobResult::Failed(JobFailure::text(error.to_string())),
    };
    let test = project_login(requirement);
    match test.as_ref().map(|test| &test.outcome) {
        Some(ConnectionOutcome::Connected) => {
            actions.insert(0, "pasta de dados nova criada".into());
            JobResult::Ready {
                server_id: server.id,
                actions,
                new_data: Some(kept),
                note: None,
            }
        }
        _ => login_failure(requirement, test, Some(server.id)),
    }
}

/// The end of a cancelled start on the app's container (T056): stopped when this attempt
/// started it; never removed, its volume keeps the data.
fn cancelled_container(
    server: &SqlServerContainer,
    path: Option<&std::ffi::OsStr>,
    started_here: bool,
    mut kept: Vec<String>,
) -> JobResult {
    let name = kind_name(server.kind);
    let mut outcome = CancelOutcome::default();
    if started_here {
        match sql_server_container::stop(server, path) {
            Ok(()) => outcome.kept.push(format!(
                "O LocalCodePilot manteve o container {} do {name} parado para a próxima tentativa; os dados ficam no volume {}.",
                server.container(),
                server.volume()
            )),
            Err(error) => {
                outcome.left.push(format!(
                    "O container {} iniciado nesta tentativa continua rodando: {error}",
                    server.container()
                ));
                outcome.server_id = Some(format!("{SQL_PREFIX}{}", server.id));
            }
        }
    }
    outcome.kept.append(&mut kept);
    JobResult::Cancelled(outcome)
}

/// How a container job reads "Cancelar o preparo" (T056).
struct ContainerCancel<'a> {
    cancel: &'a Cancel,
    path: Option<&'a std::ffi::OsStr>,
    /// The container was started (or created) by this attempt.
    started_here: bool,
}

/// The project's database and login on the app's container, then the project's own login.
#[allow(clippy::too_many_arguments)]
fn sql_project_ready(
    sender: &Sender<JobEvent>,
    server: &SqlServerContainer,
    requirement: &DatabaseRequirement,
    database: &str,
    user: &str,
    password: &str,
    // What was done before ("criado ...") and the note for the card.
    (mut actions, note): (Vec<String>, Option<String>),
    cancel: ContainerCancel,
) -> JobResult {
    let server_id = format!("{SQL_PREFIX}{}", server.id);
    let cancelled = |actions: Vec<String>| {
        cancelled_container(server, cancel.path, cancel.started_here, actions)
    };
    if cancel.cancel.requested() {
        return cancelled(actions);
    }
    let _ = sender.send(JobEvent::Step(DatabaseStep::PreparingProject));
    if let Err(error) = sql_server_container::ensure_project_database(
        server,
        &SystemVault,
        database,
        user,
        password,
    ) {
        return JobResult::Failed(JobFailure::sql(server.kind, error, Some(server_id)));
    }
    // After this step, a cancellation also says the database and login are there.
    let with_project = |mut actions: Vec<String>| {
        actions.push(format!(
            "banco {database} e login {user} conferidos no {}",
            kind_name(server.kind)
        ));
        actions
    };
    if cancel.cancel.requested() {
        return cancelled(with_project(actions));
    }
    let _ = sender.send(JobEvent::Step(DatabaseStep::TestingLogin));
    let test = sql_project_login(requirement);
    if cancel.cancel.requested() {
        return cancelled(with_project(actions));
    }
    match test.as_ref().map(|test| &test.outcome) {
        Some(ConnectionOutcome::Connected) => {
            actions.push(format!(
                "banco {database} e login {user} conferidos no {}; o login do projeto tem acesso só ao banco {database}",
                kind_name(server.kind)
            ));
            JobResult::Ready {
                server_id,
                actions,
                new_data: None,
                note,
            }
        }
        _ => login_failure(requirement, test, Some(server_id)),
    }
}

/// "Iniciar" with the app's SQL Server container already created.
#[allow(clippy::too_many_arguments)]
fn run_sql_start_job(
    server: &SqlServerContainer,
    requirement: &DatabaseRequirement,
    database: &str,
    user: &str,
    password: &str,
    path: Option<&std::ffi::OsStr>,
    sender: &Sender<JobEvent>,
    cancel: &Cancel,
) -> JobResult {
    let _ = sender.send(JobEvent::Step(DatabaseStep::StartingServer));
    // A container that was already running is never stopped by a cancellation (T056).
    let started_here = !matches!(
        sql_server_container::state(server, path),
        Ok(ContainerState::Running)
    );
    if let Err(error) = sql_server_container::start(server, &SystemVault, path) {
        return JobResult::Failed(JobFailure::sql(
            server.kind,
            error,
            Some(format!("{SQL_PREFIX}{}", server.id)),
        ));
    }
    sql_project_ready(
        sender,
        server,
        requirement,
        database,
        user,
        password,
        (vec![], None),
        ContainerCancel {
            cancel,
            path,
            started_here,
        },
    )
}

/// After the terms were accepted: pull, create the container, change the initial password,
/// then the project's database and login. "Criar SQL Server novo" first stops the old
/// container (confirmed) and lets go of it; its volume keeps the data.
fn run_sql_prepare_job(
    request: &SqlServerRequest,
    sender: &Sender<JobEvent>,
    cancel: &Cancel,
) -> JobResult {
    let Some(root) = database_root() else {
        return JobResult::Failed(JobFailure::text(
            "a pasta de dados do aplicativo não foi encontrada",
        ));
    };
    if cancel.requested() {
        return JobResult::Cancelled(CancelOutcome::default());
    }
    let path = request.path.as_deref();
    let mut actions = vec![];
    let mut note = None;
    if let Some(old) = &request.replaces {
        if let Err(error) = sql_server_container::stop(old, path) {
            return JobResult::Failed(JobFailure::sql(request.kind, error, None));
        }
        if let Err(error) = sql_server_container::release(&root, &old.id) {
            return JobResult::Failed(JobFailure::text(error));
        }
        let name = kind_name(request.kind);
        actions.push(format!(
            "{name} novo criado; os dados anteriores continuam no volume {} do {}",
            old.volume(),
            old.engine
        ));
        note = Some(format!(
            "O projeto está conectado a um {name} novo. Os dados anteriores continuam no volume {}.",
            old.volume()
        ));
    }
    let _ = sender.send(JobEvent::Step(DatabaseStep::PullingImage));
    let server = match sql_server_container::prepare(
        &root,
        request.planned.clone(),
        &SystemVault,
        path,
        |step| {
            let step = match step {
                ContainerStep::Verifying => DatabaseStep::VerifyingImage,
                ContainerStep::Creating => DatabaseStep::CreatingContainer,
            };
            let _ = sender.send(JobEvent::Step(step));
        },
    ) {
        Ok(server) => server,
        Err(error) => {
            // A container that was created stays registered: "Tentar de novo" resumes it.
            let created = sql_server_container::find(&root, request.port)
                .map(|server| format!("{SQL_PREFIX}{}", server.id));
            return JobResult::Failed(JobFailure::sql(request.kind, error, created));
        }
    };
    actions.insert(
        0,
        format!(
            "container {} e volume {} criados no {}",
            server.container(),
            server.volume(),
            server.engine
        ),
    );
    sql_project_ready(
        sender,
        &server,
        &request.requirement,
        &request.database,
        &request.user,
        &request.password,
        (actions, note),
        ContainerCancel {
            cancel,
            path,
            started_here: true,
        },
    )
}

/// The card of a project whose user or database the app creates on its own server at Iniciar.
pub(super) const APP_CREATES_ACCESS: &str =
    "Pronto para iniciar. Iniciar cria o banco deste projeto no servidor do LocalCodePilot.";

/// A project's database, as the last check of the project saw it.
#[derive(Debug, Clone)]
pub(super) struct DatabaseStatus {
    pub requirement: DatabaseRequirement,
    /// SQLite: the file is fine. Servers: something answers on the configured local port.
    /// `None`: not checked (remote host, Compose service, unknown port).
    pub available: Option<bool>,
    /// The authenticated login with the project's own access data, when the app tests it.
    pub connection: Option<ConnectionTest>,
    /// The app's own server for this engine and port, when there is one.
    pub managed: Option<ManagedInfo>,
}

/// The app's server behind a project's database, as the last check saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ManagedInfo {
    pub id: String,
    /// Running and recognized as the app's (PID, start time, program, data, PID file).
    pub running: bool,
    /// For "Detalhes técnicos".
    pub summary: String,
}

impl DatabaseStatus {
    fn is_server(&self) -> bool {
        self.requirement.engine != DatabaseEngine::Sqlite
    }

    /// The server does not answer: before any start the project stays "Parado".
    pub(super) fn not_running(&self) -> bool {
        self.is_server()
            && (self.available == Some(false)
                || matches!(
                    self.connection.as_ref().map(|test| &test.outcome),
                    Some(ConnectionOutcome::NotResponding)
                ))
    }

    /// A server on this computer that is not a Compose service: the kind the app prepares.
    fn local_server(&self) -> bool {
        self.requirement.compose_service.is_none()
            && self
                .requirement
                .host
                .as_deref()
                .and_then(localcodepilot_runtime::database_connection::loopback_address)
                .is_some()
    }

    /// PostgreSQL on macOS and Linux, stopped, that "Iniciar" can prepare in a container (T030):
    /// the card says so in its own words.
    pub(super) fn container_start_note(&self) -> Option<String> {
        let kind = container_kind_here(self.requirement.engine)
            .filter(|kind| *kind != ContainerKind::SqlServer)?;
        (self.not_running() && self.local_server()).then(|| {
            format!(
                "O {} deste projeto não está rodando. Iniciar pode prepará-lo neste computador.",
                kind.name()
            )
        })
    }

    /// The app can prepare and start this database itself (a package for the engine on this
    /// system, a host on this computer, not a Compose service): "Iniciar" leads there.
    pub(super) fn app_can_prepare(&self) -> bool {
        self.local_server() && engine_preparable_here(self.requirement.engine)
    }

    /// A local server the app prepares elsewhere but not on this system (PostgreSQL on macOS
    /// and Linux, MariaDB on macOS...): the card names the engine and says so, with the reason
    /// in "Detalhes técnicos" (T029, CA-6). Never another engine in its place.
    pub(super) fn not_preparable_here(&self) -> Option<String> {
        let engine = self.requirement.engine;
        if !self.not_running()
            || !self.local_server()
            || engine == DatabaseEngine::SqlServer
            || engine_preparable_here(engine)
        {
            return None;
        }
        Some(format!(
            "O {} deste projeto não está rodando. O LocalCodePilot ainda não consegue prepará-lo neste sistema.",
            engine.label()
        ))
    }

    /// The app's own server does not have this project's user or database yet: Iniciar
    /// creates them (the second project on the same server), so it is not a problem.
    pub(super) fn app_creates_access(&self) -> bool {
        self.managed.is_some()
            && matches!(
                self.connection.as_ref().map(|test| &test.outcome),
                Some(ConnectionOutcome::AccessDenied | ConnectionOutcome::DatabaseMissing)
            )
    }

    /// The server answered but did not let the project in: "Com problema", with the reason.
    pub(super) fn rejection(&self) -> Option<String> {
        if self.app_creates_access() {
            return None;
        }
        let test = self.connection.as_ref()?;
        match &test.outcome {
            // What happened and what it means for the project (T039.01, CA-1).
            ConnectionOutcome::AccessDenied => Some(
                "O banco recusou o acesso deste projeto, que não consegue usar o banco com estes dados. Confira os dados de conexão em Detalhes."
                    .into(),
            ),
            ConnectionOutcome::DatabaseMissing => Some(format!(
                "O banco respondeu, mas o banco de dados {} não foi encontrado. Confira a configuração de conexão.",
                test.database.as_deref().unwrap_or_default()
            )),
            _ => None,
        }
    }

    /// What follows "Banco: {motor} · " on the card. Only an authenticated login says
    /// "Banco de dados conectado."; a port or a running container proves nothing.
    pub(super) fn card_state(&self, container_running: Option<bool>) -> String {
        if !self.is_server() {
            return match self.available {
                Some(true) => "arquivo íntegro",
                Some(false) => "arquivo será preparado ao iniciar",
                None => "arquivo não verificado",
            }
            .into();
        }
        if self.requirement.compose_service.is_some() || container_running.is_some() {
            return match container_running {
                Some(true) => "Container ativo; conexão não verificada.",
                Some(false) => "container do banco parado",
                None => "serviço do Compose; inicie os containers",
            }
            .into();
        }
        match self.connection.as_ref().map(|test| &test.outcome) {
            Some(ConnectionOutcome::Connected) => "Banco de dados conectado.".into(),
            _ if self.app_creates_access() => APP_CREATES_ACCESS.into(),
            Some(ConnectionOutcome::AccessDenied | ConnectionOutcome::DatabaseMissing) => {
                self.rejection().unwrap_or_default()
            }
            Some(ConnectionOutcome::NotResponding) => {
                "O banco de dados deste projeto não está rodando.".into()
            }
            Some(ConnectionOutcome::InsufficientData) => {
                // Login options of a DATABASE_URL: the data is there, the test just does not
                // log in the way the project does (T053).
                let options = self.connection.as_ref().and_then(|test| {
                    test.insufficient
                        .iter()
                        .find(|line| line.starts_with("a URL usa opções"))
                });
                // The option names go to "Detalhes técnicos" (the "não testado" line).
                match options {
                    Some(_) => "Não foi possível verificar a conexão do banco. A URL usa opções que este teste não aplica.".into(),
                    None => {
                        "Conexão não verificada: faltam dados de acesso que o aplicativo consiga ler."
                            .into()
                    }
                }
            }
            Some(ConnectionOutcome::TimedOut) => {
                "Conexão não verificada: o banco não respondeu a tempo.".into()
            }
            Some(ConnectionOutcome::Failed(_)) => {
                "Conexão não verificada: o teste falhou (veja Detalhes técnicos).".into()
            }
            None if self.available == Some(false) => {
                "O banco de dados deste projeto não está rodando.".into()
            }
            None => "conexão não verificada".into(),
        }
    }

    /// "Detalhes técnicos": configuration, address actually tested, result and when, never the
    /// password.
    pub(super) fn technical(&self) -> Vec<String> {
        let requirement = &self.requirement;
        let mut lines = vec![format!(
            "Conexão do banco {} · Origem da configuração: {} · Host: {} · Porta: {}",
            requirement.engine.label(),
            display_path(&requirement.source),
            requirement.host.as_deref().unwrap_or("?"),
            requirement
                .port
                .map_or_else(|| "?".to_owned(), |port| port.to_string()),
        )];
        if let Some(test) = &self.connection {
            let when = test_moment(test.at);
            let result = match &test.outcome {
                ConnectionOutcome::Connected => "conectado".to_owned(),
                ConnectionOutcome::AccessDenied => "acesso recusado pelo servidor".to_owned(),
                ConnectionOutcome::DatabaseMissing => "o banco de dados não existe".to_owned(),
                ConnectionOutcome::NotResponding => "nada respondeu no endereço".to_owned(),
                ConnectionOutcome::TimedOut => "tempo esgotado".to_owned(),
                ConnectionOutcome::InsufficientData => {
                    format!("não testado: {}", test.insufficient.join(", "))
                }
                ConnectionOutcome::Failed(message) => format!("falhou: {message}"),
            };
            lines.push(format!(
                "Último teste: {when} · Endereço: {} · Usuário: {} · Banco: {} · Resultado: {result}",
                test.target,
                test.user.as_deref().unwrap_or("?"),
                test.database.as_deref().unwrap_or("?"),
            ));
        } else {
            lines.push("Último teste: não testado".to_owned());
        }
        if self.not_preparable_here().is_some()
            && let Err(reason) = database_packages::availability(requirement.engine)
        {
            lines.push(format!("Preparo neste sistema: {reason}"));
        }
        lines
    }
}

/// The app's server for a local database, looked up during the project check.
pub(super) fn managed_info(requirement: &DatabaseRequirement) -> Option<ManagedInfo> {
    if let Some(kind) = container_kind_here(requirement.engine) {
        use localcodepilot_runtime::sql_server_container::{self, ContainerState};
        let root = database_ui::database_root()?;
        let server = sql_server_container::find(&root, requirement.port?)
            .filter(|server| server.kind == kind)?;
        let state = sql_server_container::state(&server, None);
        let running = state == Ok(ContainerState::Running);
        let state_text = match &state {
            Ok(ContainerState::Running) => "rodando".to_owned(),
            Ok(ContainerState::Stopped) => "parado".to_owned(),
            Ok(ContainerState::Missing) => "container não encontrado".to_owned(),
            Ok(ContainerState::NotOurs(reason)) => reason.clone(),
            Err(_) => "estado não confirmado".to_owned(),
        };
        return Some(ManagedInfo {
            summary: format!(
                "{} gerenciado pelo LocalCodePilot: {} em 127.0.0.1:{} ({state_text}); imagem {}; container {} e volume {} no {}",
                kind_name(kind),
                kind.version_label(),
                server.port,
                kind.image(),
                server.container(),
                server.volume(),
                server.engine
            ),
            id: format!("mssql:{}", server.id),
            running,
        });
    }
    let engine = match requirement.engine {
        DatabaseEngine::PostgreSql => "postgresql",
        DatabaseEngine::MySql => "mysql",
        DatabaseEngine::MariaDb => "mariadb",
        _ => return None,
    };
    let root = database_ui::database_root()?;
    let server =
        localcodepilot_runtime::database_servers::find_server(&root, engine, requirement.port?)?;
    let running = localcodepilot_runtime::database_servers::recognize(&server)
        == localcodepilot_runtime::database_servers::Recognition::Managed;
    Some(ManagedInfo {
        summary: format!(
            "Servidor gerenciado pelo LocalCodePilot: {} {} em 127.0.0.1:{} ({}); dados em {}",
            requirement.engine.label(),
            server.version,
            server.port,
            if running { "rodando" } else { "parado" },
            display_path(&server.folder)
        ),
        id: server.id,
        running,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(cancellable: bool) -> DatabaseJob {
        let (_sender, receiver) = std::sync::mpsc::channel();
        DatabaseJob {
            engine: "PostgreSQL",
            step: DatabaseStep::Downloading {
                received: 0,
                total: 0,
            },
            visible: true,
            cancellable,
            cancel: Cancel::default(),
            receiver,
        }
    }

    #[test]
    fn a_cancellation_is_acknowledged_before_the_job_stops() {
        // T056, CA-2: the step becomes "Cancelando o preparo…" at once; the button is off.
        let job = job(true);
        assert_eq!(job.cancel_state(), Some(false));
        assert_eq!(job.shown_step(), "Baixando PostgreSQL...");
        job.cancel.request();
        assert_eq!(job.cancel_state(), Some(true));
        assert_eq!(job.shown_step(), CANCELLING);
        // A job that does not read the request (a password fix) offers no cancellation.
        assert_eq!(super::tests::job(false).cancel_state(), None);
    }

    /// Renders the SQL Server confirmation without a screen and reads its accessibility tree:
    /// (choice, [(name, disabled)]).
    fn sql_confirmation_tree(request: &mut SqlServerRequest) -> (SqlChoice, Vec<(String, bool)>) {
        let (choice, nodes, _) = sql_confirmation_frames(request, &[]);
        (choice, nodes)
    }

    fn planned(kind: ContainerKind, engine: &str, port: u16) -> SqlServerContainer {
        SqlServerContainer {
            id: "a1b2c3d4e5f6".into(),
            kind,
            engine: engine.into(),
            port,
            stop_failed: false,
        }
    }

    /// Three frames of the SQL Server confirmation (a window settles its size in the first
    /// ones); `last_events` reach the last frame. Returns the accessible names, whether each
    /// is disabled, and the name of the focused widget.
    fn sql_confirmation_frames(
        request: &mut SqlServerRequest,
        last_events: &[egui::Event],
    ) -> (SqlChoice, Vec<(String, bool)>, Option<String>) {
        let (choice, nodes, focused, _) = confirmation_frames_at(request, last_events, 1280.0);
        (choice, nodes, focused)
    }

    /// (choice, [(name, disabled)], focused name, [(name, right edge)]).
    type Frames = (
        SqlChoice,
        Vec<(String, bool)>,
        Option<String>,
        Vec<(String, f64)>,
    );

    /// The same at a screen `width` wide, also returning each named node's right edge.
    fn confirmation_frames_at(
        request: &mut SqlServerRequest,
        last_events: &[egui::Event],
        width: f32,
    ) -> Frames {
        let mut edges = vec![];
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut choice = SqlChoice::Waiting;
        let mut nodes = vec![];
        let mut focused = None;
        for frame in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 900.0),
                    )),
                    events: if frame == 2 {
                        last_events.to_vec()
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
                |ui| choice = sql_server_confirmation_window(ui, request),
            );
            output.textures_delta.clear();
            if let Some(update) = output.platform_output.accesskit_update {
                focused = update
                    .nodes
                    .iter()
                    .find(|(id, _)| *id == update.focus)
                    .and_then(|(_, node)| node.label().map(str::to_owned));
                nodes = update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| {
                        node.label()
                            .or(node.value())
                            .map(|name| (name.to_owned(), node.is_disabled()))
                    })
                    .collect();
                edges = update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| Some((node.label()?.to_owned(), node.bounds()?.x1)))
                    .collect();
            }
            if choice != SqlChoice::Waiting {
                break;
            }
        }
        (choice, nodes, focused, edges)
    }

    #[test]
    fn a_database_confirmation_starts_on_the_safe_choice_and_escape_cancels_it() {
        let mut request = SqlServerRequest {
            kind: ContainerKind::SqlServer,
            planned: planned(ContainerKind::SqlServer, "podman", 14339),
            project: PathBuf::from("loja"),
            requirement: DatabaseRequirement {
                source: PathBuf::from("loja").join(".env"),
                engine: DatabaseEngine::SqlServer,
                host: Some("127.0.0.1".into()),
                port: Some(14339),
                compose_service: None,
            },
            engine: "podman",
            port: 14339,
            database: "loja".into(),
            user: "app_loja".into(),
            password: "x".into(),
            replaces: None,
            accepted: true,
            path: None,
            generate_in: None,
        };
        let (choice, _, focused) = sql_confirmation_frames(&mut request, &[]);
        assert_eq!(choice, SqlChoice::Waiting);
        assert_eq!(focused.as_deref(), Some("Agora não"));
        // Even with the terms accepted, Escape gives up instead of preparing.
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let (choice, _, _) = sql_confirmation_frames(&mut request, &[escape]);
        assert_eq!(choice, SqlChoice::Cancel);
    }

    fn postgres_request() -> SqlServerRequest {
        SqlServerRequest {
            kind: ContainerKind::PostgreSql,
            planned: planned(ContainerKind::PostgreSql, "docker", 5432),
            project: PathBuf::from("loja"),
            requirement: DatabaseRequirement {
                source: PathBuf::from("loja").join(".env"),
                engine: DatabaseEngine::PostgreSql,
                host: Some("127.0.0.1".into()),
                port: Some(5432),
                compose_service: None,
            },
            engine: "docker",
            port: 5432,
            database: "loja".into(),
            user: "app_loja".into(),
            password: "x".into(),
            replaces: None,
            accepted: false,
            path: None,
            generate_in: None,
        }
    }

    #[test]
    fn the_postgres_confirmation_says_what_happens_and_needs_no_terms() {
        let mut request = postgres_request();
        let (choice, nodes, focused) = sql_confirmation_frames(&mut request, &[]);
        assert_eq!(choice, SqlChoice::Waiting);
        assert_eq!(focused.as_deref(), Some("Agora não"));
        let names: Vec<&str> = nodes.iter().map(|(name, _)| name.as_str()).collect();
        let text = names.join(" | ");
        assert!(
            text.contains("Preparar PostgreSQL para este projeto?"),
            "{text}"
        );
        assert!(text.contains("O LocalCodePilot vai baixar a imagem oficial do PostgreSQL e criar um container com o Docker. Os dados ficarão num volume do Docker e permanecerão após fechar o aplicativo. O banco aceitará conexões deste computador, em 127.0.0.1. Ao fechar o aplicativo, o LocalCodePilot tentará parar o container."), "{text}");
        assert!(text.contains("Download estimado: cerca de 160 MB. Espaço em disco depois do preparo: cerca de 550 MB. Banco loja e usuário app_loja, com acesso só a esse banco."), "{text}");
        // No license terms for PostgreSQL, and "Preparar e iniciar" is enabled.
        assert!(!text.contains("termos de licença"), "{text}");
        assert!(
            nodes
                .iter()
                .any(|(name, disabled)| name == "Preparar e iniciar" && !disabled)
        );
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let (choice, _, _) = sql_confirmation_frames(&mut request, &[escape]);
        assert_eq!(choice, SqlChoice::Cancel);
    }

    #[test]
    fn an_empty_postgres_password_is_announced_before_anything_changes() {
        // T048, CA-1 and CA-7 on macOS and Linux: the paragraph names the file and the setting,
        // the focus stays on "Agora não", and nothing is written by showing the window.
        let mut request = postgres_request();
        request.password = String::new();
        request.generate_in = Some(PathBuf::from("loja").join(".env"));
        let (choice, nodes, focused) = sql_confirmation_frames(&mut request, &[]);
        assert_eq!(choice, SqlChoice::Waiting);
        assert_eq!(focused.as_deref(), Some("Agora não"));
        let text = nodes
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(text.contains("A senha do banco neste projeto está vazia. O LocalCodePilot vai criar uma senha e gravá-la em DB_PASSWORD no arquivo .env. Guardaremos uma cópia da configuração atual fora do projeto. A senha não será exibida."), "{text}");
        assert!(request.password.is_empty());
        // Without an empty password, the window has no such paragraph (CA-6).
        let mut plain = postgres_request();
        let (_, nodes, _) = sql_confirmation_frames(&mut plain, &[]);
        assert!(
            !nodes
                .iter()
                .any(|(name, _)| name.contains("senha do banco"))
        );
    }

    #[test]
    fn the_postgres_confirmation_names_the_real_container_and_fits_a_narrow_window() {
        let mut request = postgres_request();
        let (_, nodes, focused, edges) = confirmation_frames_at(&mut request, &[], 360.0);
        let text = nodes
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        assert_eq!(focused.as_deref(), Some("Agora não"));
        // The whole sentence is there (wrapped, not cut), and both buttons fit on screen.
        assert!(
            text.contains("Ao fechar o aplicativo, o LocalCodePilot tentará parar o container."),
            "{text}"
        );
        for button in ["Agora não", "Preparar e iniciar"] {
            let edge = edges
                .iter()
                .find(|(name, _)| name == button)
                .map(|(_, edge)| *edge)
                .unwrap_or_else(|| panic!("falta {button}: {text}"));
            assert!(edge <= 360.0, "{button} termina em {edge}");
        }
        // Technical details show the names the container and the volume will have.
        let (_, _, _, _) = confirmation_frames_at(&mut request, &[], 1280.0);
        assert_eq!(
            request.planned.container(),
            "localcodepilot-pg-a1b2c3d4e5f6"
        );
        assert_eq!(request.planned.volume(), "localcodepilot-pg-a1b2c3d4e5f6");
    }

    #[test]
    fn mysql_and_mariadb_use_a_container_only_where_there_is_no_native_package() {
        for (engine, kind) in [
            (DatabaseEngine::MySql, ContainerKind::MySql),
            (DatabaseEngine::MariaDb, ContainerKind::MariaDb),
        ] {
            let native = database_packages::package_for_this_system(engine).is_some();
            let expected = (!cfg!(windows) && !native).then_some(kind);
            assert_eq!(container_kind_here(engine), expected);
            // Prepared either way: the package, or the container where there is none.
            assert_eq!(
                engine_preparable_here(engine),
                cfg!(windows) || native || expected.is_some()
            );
            // Never the other engine.
            assert_ne!(
                container_kind_here(engine),
                Some(if kind == ContainerKind::MySql {
                    ContainerKind::MariaDb
                } else {
                    ContainerKind::MySql
                })
            );
        }
        assert_eq!(
            no_container_engine(ContainerKind::MariaDb),
            "O MariaDB deste projeto não está rodando. Para prepará-lo, instale o Docker ou o Podman e ligue-o em Ambiente."
        );
        assert_eq!(
            DatabaseFix::NewContainer(ContainerKind::MySql).label(),
            "Criar MySQL novo"
        );
    }

    #[test]
    fn the_mariadb_confirmation_names_its_engine_image_and_measured_sizes() {
        let mut request = postgres_request();
        request.kind = ContainerKind::MariaDb;
        request.planned = planned(ContainerKind::MariaDb, "podman", 3306);
        request.engine = "podman";
        let (choice, nodes, focused) = sql_confirmation_frames(&mut request, &[]);
        assert_eq!(choice, SqlChoice::Waiting);
        assert_eq!(focused.as_deref(), Some("Agora não"));
        let text = nodes
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("Preparar MariaDB para este projeto?"),
            "{text}"
        );
        assert!(text.contains("O LocalCodePilot vai baixar a imagem oficial do MariaDB e criar um container com o Podman."), "{text}");
        assert!(
            text.contains(&format!(
                "Download estimado: {}. Espaço em disco depois do preparo: {}.",
                sql_server_container::MARIADB_APPROXIMATE_DOWNLOAD,
                sql_server_container::MARIADB_APPROXIMATE_SPACE
            )),
            "{text}"
        );
        assert!(!text.contains("termos de licença"), "{text}");
        assert_eq!(
            request.planned.container(),
            "localcodepilot-mariadb-a1b2c3d4e5f6"
        );
    }

    #[test]
    fn postgres_runs_in_a_container_only_outside_windows() {
        assert_eq!(
            container_kind_here(DatabaseEngine::SqlServer),
            Some(ContainerKind::SqlServer)
        );
        let postgres = container_kind_here(DatabaseEngine::PostgreSql);
        assert_eq!(postgres.is_some(), !cfg!(windows));
        assert_eq!(container_kind_here(DatabaseEngine::MySql), None);
        assert!(engine_preparable_here(DatabaseEngine::PostgreSql));
        assert_eq!(
            no_container_engine(ContainerKind::PostgreSql),
            "O PostgreSQL deste projeto não está rodando. Para prepará-lo, instale o Docker ou o Podman e ligue-o em Ambiente."
        );
        for (step, text) in [
            (
                DatabaseStep::PullingImage,
                "Baixando a imagem do PostgreSQL…",
            ),
            (
                DatabaseStep::VerifyingImage,
                "Conferindo a imagem do PostgreSQL…",
            ),
            (
                DatabaseStep::CreatingContainer,
                "Criando o container do PostgreSQL…",
            ),
            (
                DatabaseStep::PreparingProject,
                "Preparando o banco e o usuário…",
            ),
            (DatabaseStep::TestingLogin, "Testando a conexão do projeto…"),
        ] {
            assert_eq!(step.text("PostgreSQL"), text);
        }
        let failure = JobFailure::sql(
            ContainerKind::PostgreSql,
            format!(
                "{} (o PostgreSQL não ficou pronto: tempo esgotado)",
                sql_server_container::POSTGRES_PREPARATION_FAILED
            ),
            Some("mssql:abc".into()),
        );
        assert_eq!(
            failure.message,
            sql_server_container::POSTGRES_PREPARATION_FAILED
        );
        let failure = JobFailure::sql(
            ContainerKind::PostgreSql,
            format!(
                "{} (tempo esgotado)",
                sql_server_container::POSTGRES_STOP_NOT_CONFIRMED
            ),
            None,
        );
        assert_eq!(failure.recovery, Some(DatabaseFix::OpenContainers));
        assert_eq!(
            failure.message,
            sql_server_container::POSTGRES_STOP_NOT_CONFIRMED
        );
    }

    #[test]
    fn an_interrupted_job_becomes_a_failure_without_retry() {
        let payload: Box<dyn std::any::Any + Send> = Box::new("no process-level CryptoProvider");
        let failure = JobFailure::interrupted(panic_text(payload.as_ref()));
        assert_eq!(failure.message, JOB_INTERRUPTED);
        assert_eq!(
            failure.details,
            vec!["A tarefa do banco de dados foi interrompida: no process-level CryptoProvider"]
        );
        // No server known to be safe to resume: no "Tentar de novo", Iniciar checks again.
        assert_eq!(failure.server_id, None);
        let payload: Box<dyn std::any::Any + Send> = Box::new(String::from("outro"));
        assert_eq!(panic_text(payload.as_ref()), "outro");
        let payload: Box<dyn std::any::Any + Send> = Box::new(7);
        assert_eq!(panic_text(payload.as_ref()), "erro interno sem mensagem");
    }

    #[test]
    fn the_sql_server_terms_are_never_accepted_for_the_person() {
        let mut request = SqlServerRequest {
            kind: ContainerKind::SqlServer,
            planned: planned(ContainerKind::SqlServer, "podman", 14339),
            project: PathBuf::from("loja"),
            requirement: DatabaseRequirement {
                source: PathBuf::from("loja").join(".env"),
                engine: DatabaseEngine::SqlServer,
                host: Some("127.0.0.1".into()),
                port: Some(14339),
                compose_service: None,
            },
            engine: "docker",
            port: 14339,
            database: "loja".into(),
            user: "app_loja".into(),
            password: "x".into(),
            replaces: None,
            accepted: false,
            path: None,
            generate_in: None,
        };
        let (choice, nodes) = sql_confirmation_tree(&mut request);
        let find = |nodes: &[(String, bool)], name: &str| {
            nodes
                .iter()
                .find(|(label, _)| label.contains(name))
                .cloned()
                .unwrap_or_else(|| panic!("{name} não está na janela: {nodes:?}"))
        };
        assert_eq!(choice, SqlChoice::Waiting);
        // What is downloaded and where the data stays, before any choice.
        find(
            &nodes,
            "baixar a imagem oficial do SQL Server (cerca de 500 MB)",
        );
        find(&nodes, "Os dados ficarão num volume do Docker");
        find(
            &nodes,
            "Banco loja e usuário app_loja, com acesso só a esse banco.",
        );
        find(&nodes, "Ler os termos de licença");
        // The box starts unchecked and "Preparar e iniciar" is disabled until it is checked.
        assert!(!request.accepted);
        find(
            &nodes,
            "Li e aceito os termos de licença do Microsoft SQL Server",
        );
        assert!(
            find(&nodes, "Preparar e iniciar").1,
            "deve estar desabilitado"
        );
        assert!(!find(&nodes, "Agora não").1);
        request.accepted = true;
        let (choice, nodes) = sql_confirmation_tree(&mut request);
        assert_eq!(choice, SqlChoice::Waiting, "marcar não inicia nada sozinho");
        assert!(
            !find(&nodes, "Preparar e iniciar").1,
            "habilitado depois do aceite"
        );
        // "Criar SQL Server novo" says the project starts empty and where the old data is.
        request.replaces = Some(SqlServerContainer {
            kind: Default::default(),
            id: "abc123".into(),
            engine: "docker".into(),
            port: 14339,
            stop_failed: false,
        });
        let (_, nodes) = sql_confirmation_tree(&mut request);
        find(
            &nodes,
            "Os dados anteriores continuam no volume localcodepilot-mssql-abc123.",
        );
    }

    #[test]
    fn sql_server_failures_offer_only_the_recovery_that_helps() {
        // The preparation failed after the container was created: the agreed sentence on the
        // card, the cause in "Detalhes técnicos", "Tentar de novo" resumes it.
        let failure = JobFailure::sql(
            ContainerKind::SqlServer,
            format!(
                "{} (o SQL Server não ficou pronto: tempo esgotado)",
                sql_server_container::PREPARATION_FAILED
            ),
            Some("mssql:abc".into()),
        );
        assert_eq!(failure.message, sql_server_container::PREPARATION_FAILED);
        assert_eq!(
            failure.details,
            vec!["o SQL Server não ficou pronto: tempo esgotado"]
        );
        assert_eq!(failure.recovery, None);
        // The stop was not confirmed: "Abrir Ambiente", never "Tentar de novo".
        let failure = JobFailure::sql(
            ContainerKind::SqlServer,
            format!(
                "{} (tempo esgotado)",
                sql_server_container::STOP_NOT_CONFIRMED
            ),
            None,
        );
        assert_eq!(failure.message, sql_server_container::STOP_NOT_CONFIRMED);
        assert_eq!(failure.recovery, Some(DatabaseFix::OpenContainers));
        // No kept password logs in: "Criar SQL Server novo" in "Detalhes técnicos".
        let failure = JobFailure::sql(
            ContainerKind::SqlServer,
            "Nenhuma senha de administração guardada pelo LocalCodePilot entra neste SQL Server."
                .into(),
            Some("mssql:abc".into()),
        );
        assert_eq!(failure.recovery, Some(DatabaseFix::NewSqlServer));
    }

    fn stopped_server(engine: DatabaseEngine, host: &str, compose: Option<&str>) -> DatabaseStatus {
        DatabaseStatus {
            requirement: DatabaseRequirement {
                source: PathBuf::from(".env"),
                engine,
                host: Some(host.into()),
                port: Some(5432),
                compose_service: compose.map(str::to_owned),
            },
            available: Some(false),
            connection: None,
            managed: None,
        }
    }

    #[test]
    fn a_local_engine_without_a_package_here_is_named_and_never_offered() {
        for engine in [
            DatabaseEngine::PostgreSql,
            DatabaseEngine::MySql,
            DatabaseEngine::MariaDb,
        ] {
            let status = stopped_server(engine, "127.0.0.1", None);
            // A package for this system, or (PostgreSQL on macOS and Linux) a container.
            let here = engine_preparable_here(engine);
            assert_eq!(status.app_can_prepare(), here);
            match status.not_preparable_here() {
                None => assert!(here),
                Some(reason) => {
                    assert!(!here);
                    assert_eq!(
                        reason,
                        format!(
                            "O {} deste projeto não está rodando. O LocalCodePilot ainda não consegue prepará-lo neste sistema.",
                            engine.label()
                        )
                    );
                    assert!(
                        status
                            .technical()
                            .iter()
                            .any(|line| line.starts_with("Preparo neste sistema: "))
                    );
                }
            }
        }
        // Remote hosts and Compose services are not the app's to prepare anywhere.
        for status in [
            stopped_server(DatabaseEngine::PostgreSql, "db.empresa.example", None),
            stopped_server(DatabaseEngine::PostgreSql, "db", Some("db")),
        ] {
            assert!(!status.app_can_prepare());
            assert_eq!(status.not_preparable_here(), None);
        }
        // PostgreSQL is prepared everywhere: the package on Windows, a container elsewhere
        // (T030), where the card says Iniciar can prepare it.
        let postgres = stopped_server(DatabaseEngine::PostgreSql, "localhost", None);
        assert_eq!(postgres.not_preparable_here(), None);
        assert_eq!(postgres.container_start_note().is_some(), !cfg!(windows));
    }

    #[test]
    fn a_server_left_running_is_told_in_plain_words() {
        assert_eq!(
            left_running_notice(true, None),
            "O banco de dados não parou quando o aplicativo foi fechado e ainda está rodando."
        );
        assert_eq!(
            left_running_notice(true, Some(ContainerKind::PostgreSql)),
            "O PostgreSQL não parou quando o aplicativo foi fechado e ainda está rodando."
        );
        let unflagged = "Um banco de dados do LocalCodePilot continuou rodando após o fechamento anterior. Ao fechar o aplicativo, tentaremos pará-lo normalmente; seus dados permanecerão guardados.";
        assert_eq!(left_running_notice(false, None), unflagged);
        assert_eq!(
            left_running_notice(false, Some(ContainerKind::SqlServer)),
            unflagged
        );
    }

    #[test]
    fn sizes_read_like_the_confirmation_says_them() {
        assert_eq!(size_label(68_546_993), "65 MB");
        assert_eq!(size_label(1_650_000_000), "1,5 GB");
    }

    #[test]
    fn progress_shows_percentage_only_with_a_total() {
        assert_eq!(
            DatabaseStep::Downloading {
                received: 120 * 1024 * 1024,
                total: 290 * 1024 * 1024
            }
            .text("MySQL"),
            "Baixando MySQL: 41% (120 de 290 MB)"
        );
        assert_eq!(
            DatabaseStep::Downloading {
                received: 5,
                total: 0
            }
            .text("MySQL"),
            "Baixando MySQL..."
        );
        assert_eq!(
            DatabaseStep::Verifying.text("MariaDB"),
            "Verificando o pacote de MariaDB…"
        );
        assert_eq!(
            DatabaseStep::Preparing.text("MySQL"),
            "Preparando o banco de dados…"
        );
        assert_eq!(
            DatabaseStep::StartingServer.text("MySQL"),
            "Iniciando o banco de dados…"
        );
    }

    #[test]
    fn only_db_port_changes_and_line_endings_stay() {
        assert_eq!(
            with_port("APP=x\r\nDB_PORT=3306\r\nDB_USERNAME=app\r\n", 3307),
            "APP=x\r\nDB_PORT=3307\r\nDB_USERNAME=app\r\n"
        );
        assert_eq!(
            with_port("DB_HOST=127.0.0.1\n", 3307),
            "DB_HOST=127.0.0.1\nDB_PORT=3307\n"
        );
        assert_eq!(
            with_port("DB_HOST=127.0.0.1", 3307),
            "DB_HOST=127.0.0.1\nDB_PORT=3307"
        );
    }

    #[test]
    fn the_env_goes_back_only_if_it_is_still_what_the_app_wrote() {
        let folder = std::env::temp_dir().join(format!("lcp-env-port-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let env = folder.join(".env");
        let copies = folder.join("copias-do-app");
        fs::write(&env, "DB_PORT=3306\nDB_PASSWORD=x\n").unwrap();
        let change = change_env_port(&env, 3306, 3307, &copies).unwrap();
        // The copy holds the password: it stays out of the project's folder (T039.01).
        assert!(change.backup.starts_with(&copies));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
        // Only the person can read it, from the start (macOS and Linux).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&copies), 0o700);
            assert_eq!(mode(&change.backup), 0o600);
        }
        assert_eq!(
            fs::read_to_string(&env).unwrap(),
            "DB_PORT=3307\nDB_PASSWORD=x\n"
        );
        assert_eq!(
            fs::read_to_string(&change.backup).unwrap(),
            "DB_PORT=3306\nDB_PASSWORD=x\n"
        );
        restore_env(&change).unwrap();
        assert_eq!(
            fs::read_to_string(&env).unwrap(),
            "DB_PORT=3306\nDB_PASSWORD=x\n"
        );
        // An edit after the change is never overwritten; the copy stays.
        let change = change_env_port(&env, 3306, 3307, &copies).unwrap();
        fs::write(&env, "DB_PORT=3307\nDB_PASSWORD=nova\n").unwrap();
        assert!(restore_env(&change).is_err());
        assert_eq!(
            fs::read_to_string(&env).unwrap(),
            "DB_PORT=3307\nDB_PASSWORD=nova\n"
        );
        assert!(change.backup.is_file());
        let _ = fs::remove_dir_all(&folder);
    }
}
