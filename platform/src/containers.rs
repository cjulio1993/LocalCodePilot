use crate::engine_start::gather_start_facts;
use crate::installations::{configure_background_command, find_executable};
use localcodepilot_core::compose_safety::{
    BlockedAction, ComposeEnvironment, ComposeName, ComposeVolume, classify_environment,
    guard_environment_action, normalize_compose_name,
};
use localcodepilot_core::container_setup::{ContainerHostFacts, HostOs, PodmanMachine};
use localcodepilot_core::containers::{
    ContainerAction, ContainerCommand, ContainerEngine, ContainerProject, EngineDiagnosis,
    EngineState, RuntimeContainer,
};
use localcodepilot_core::engine_start::{InfoFailure, classify_info_failure, plan_start};
use localcodepilot_core::paths::plain_path;
use localcodepilot_core::ports::strip_terminal_sequences;
use std::{
    ffi::OsStr,
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

const LIST_TIMEOUT: Duration = Duration::from_secs(6);

/// Queries real containers without starting or changing them. Each engine is isolated so an
/// unavailable daemon cannot hide containers from the other engine.
pub fn list_runtime_containers(path: Option<&OsStr>) -> Vec<RuntimeContainer> {
    [ContainerEngine::Docker, ContainerEngine::Podman]
        .into_iter()
        .flat_map(|engine| list_engine_containers(engine, path).unwrap_or_default())
        .collect()
}

fn list_engine_containers(
    engine: ContainerEngine,
    path: Option<&OsStr>,
) -> Result<Vec<RuntimeContainer>, String> {
    let output = read_command_output(
        engine.program(),
        &["ps", "--all", "--format", "{{json .}}"],
        path,
    )?;
    Ok(parse_container_rows(engine, &output))
}

/// Read-only facts used to guide the user through preparing an engine. Nothing is installed,
/// started or created here.
pub fn inspect_container_host(path: Option<&OsStr>) -> ContainerHostFacts {
    let os = HostOs::current();
    let wsl_ready = (os == HostOs::Windows).then(|| probe("wsl", &["--status"], path));
    let podman_machine = (os != HostOs::Linux)
        .then(|| read_command_output("podman", &["machine", "list", "--format", "json"], path).ok())
        .flatten()
        .and_then(|output| parse_podman_machines(&output));
    // Podman runs an external provider and says which one: Docker Compose prints
    // "Docker Compose version", podman-compose its own name.
    let podman_uses_docker_compose = read_command_output("podman", &["compose", "version"], path)
        .ok()
        .map(|output| output.contains("Docker Compose"));
    ContainerHostFacts {
        os,
        wsl_ready: match wsl_ready {
            Some(ProbeResult::Success) => Some(true),
            Some(ProbeResult::Missing | ProbeResult::Failed(_)) => Some(false),
            Some(ProbeResult::TimedOut) | None => None,
        },
        podman_machine,
        podman_uses_docker_compose,
    }
}

fn parse_podman_machines(output: &str) -> Option<PodmanMachine> {
    let machines = serde_json::from_str::<Vec<serde_json::Value>>(output).ok()?;
    Some(if machines.is_empty() {
        PodmanMachine::NotCreated
    } else if machines.iter().any(|machine| {
        machine
            .get("Running")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }) {
        PodmanMachine::Running
    } else {
        PodmanMachine::Stopped
    })
}

/// Runs a read-only query and returns its standard output, capped at 1 MiB and stopped after
/// `LIST_TIMEOUT`.
fn read_command_output(
    program: &str,
    args: &[&str],
    path: Option<&OsStr>,
) -> Result<String, String> {
    read_command_output_in(program, args, None, path)
}

fn read_command_output_in(
    program: &str,
    args: &[&str],
    directory: Option<&Path>,
    path: Option<&OsStr>,
) -> Result<String, String> {
    let executable = find_executable(program, path).ok_or("CLI indisponível")?;
    let mut command = Command::new(executable);
    if let Some(directory) = directory {
        command.current_dir(plain_path(directory));
    }
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    configure_background_command(&mut command);
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child.stdout.take().ok_or("Saída indisponível")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout
            .take(1_048_576)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < LIST_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                terminate_container_process(&mut child);
                let _ = reader.join();
                return Err("Consulta excedeu o tempo limite".into());
            }
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| "Leitura interrompida")?
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err("Motor indisponível".into());
    }
    String::from_utf8(bytes).map_err(|error| error.to_string())
}

fn parse_container_rows(engine: ContainerEngine, output: &str) -> Vec<RuntimeContainer> {
    output
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|row| {
            let field = |name| row.get(name).and_then(serde_json::Value::as_str);
            let id = field("ID").or_else(|| field("Id"))?.to_owned();
            // Docker prints `Names` as text; Podman returns an array.
            let name = field("Names")
                .or_else(|| field("Name"))
                .or_else(|| {
                    row.get("Names")?
                        .as_array()?
                        .iter()
                        .find_map(serde_json::Value::as_str)
                })
                .unwrap_or(&id)
                .to_owned();
            let label = |name: &str| {
                row.get("Labels")
                    .and_then(|labels| labels.get(name))
                    .and_then(serde_json::Value::as_str)
                    .or_else(|| {
                        field("Labels")?
                            .split(',')
                            .find_map(|label| label.trim().strip_prefix(name)?.strip_prefix('='))
                    })
                    .map(str::to_owned)
            };
            Some(RuntimeContainer {
                engine,
                id,
                name,
                image: field("Image").unwrap_or_default().to_owned(),
                state: field("State").unwrap_or_default().to_owned(),
                status: field("Status").unwrap_or_default().to_owned(),
                ports: field("Ports").map_or_else(
                    || {
                        row.get("Ports")
                            .and_then(serde_json::Value::as_array)
                            .map(|ports| podman_ports(ports))
                            .unwrap_or_default()
                    },
                    str::to_owned,
                ),
                service: label("com.docker.compose.service")
                    .or_else(|| label("io.podman.compose.service")),
                project_directory: label("com.docker.compose.project.working_dir")
                    .or_else(|| label("io.podman.compose.project.working_dir"))
                    .map(Into::into),
                running_for: field("RunningFor").map(str::to_owned),
                compose_project: label("com.docker.compose.project")
                    .or_else(|| label("io.podman.compose.project")),
            })
        })
        .collect()
}

/// Rewrites Podman's port objects in the `docker ps` text form the rest of the app reads,
/// e.g. `0.0.0.0:8080->80/tcp`. Podman 4+ uses snake_case keys; Podman 3 used camelCase.
fn podman_ports(ports: &[serde_json::Value]) -> String {
    const MAX_RANGE: u64 = 100;
    let mut mappings = Vec::new();
    for port in ports {
        let number = |keys: [&str; 2]| keys.iter().find_map(|key| port.get(key)?.as_u64());
        let text = |keys: [&str; 2]| keys.iter().find_map(|key| port.get(key)?.as_str());
        let (Some(host_port), Some(container_port)) = (
            number(["host_port", "hostPort"]).filter(|port| *port > 0),
            number(["container_port", "containerPort"]),
        ) else {
            continue;
        };
        let host = match text(["host_ip", "hostIP"]).unwrap_or_default() {
            "" => "0.0.0.0".to_owned(),
            ip if ip.contains(':') => format!("[{ip}]"),
            ip => ip.to_owned(),
        };
        let range = port
            .get("range")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1)
            .clamp(1, MAX_RANGE);
        let protocols = port
            .get("protocol")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("tcp");
        for protocol in protocols.split(',').map(str::trim) {
            for offset in 0..range {
                let (Ok(published), Ok(target)) = (
                    u16::try_from(host_port + offset),
                    u16::try_from(container_port + offset),
                ) else {
                    break;
                };
                mappings.push(format!("{host}:{published}->{target}/{protocol}"));
            }
        }
    }
    mappings.join(", ")
}

/// Containers of one engine, keeping a failed query apart from an empty list so callers can
/// fail closed.
pub fn query_engine_containers(
    engine: ContainerEngine,
    path: Option<&OsStr>,
) -> Result<Vec<RuntimeContainer>, String> {
    list_engine_containers(engine, path)
}

/// Volumes labelled by Compose on one engine, with their creation time. `volume ls` does not
/// report the creation time on Docker, so the labelled volumes are inspected as well. A
/// failure in either step fails the whole query, which callers treat as unverifiable.
pub fn list_compose_volumes(
    engine: ContainerEngine,
    path: Option<&OsStr>,
) -> Result<Vec<ComposeVolume>, String> {
    let names = read_command_output(
        engine.program(),
        &[
            "volume",
            "ls",
            "--quiet",
            "--filter",
            "label=com.docker.compose.project",
        ],
        path,
    )?;
    let names = names
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec!["volume", "inspect", "--format", "{{json .}}"];
    args.extend(names);
    let output = read_command_output(engine.program(), &args, path)?;
    Ok(parse_compose_volumes(&output))
}

fn parse_compose_volumes(output: &str) -> Vec<ComposeVolume> {
    output
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|row| {
            let name = row.get("Name")?.as_str()?.to_owned();
            let labels = row.get("Labels")?;
            // Docker prints labels as `key=value,...`; Podman returns an object.
            let project = labels
                .get("com.docker.compose.project")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    labels.as_str()?.split(',').find_map(|label| {
                        label
                            .trim()
                            .strip_prefix("com.docker.compose.project=")
                            .map(str::to_owned)
                    })
                })?;
            let created_at = row
                .get("CreatedAt")
                .and_then(serde_json::Value::as_str)
                .filter(|created_at| !created_at.is_empty())
                .map(str::to_owned);
            Some(ComposeVolume {
                name,
                project,
                created_at,
            })
        })
        .collect()
}

/// Project name the Compose provider resolves for `project`, with the same `--file` list,
/// folder and environment as `up` (`name:`, `COMPOSE_PROJECT_NAME`, `.env`, folder name).
/// The configuration printed by the provider can hold secrets; only `name` is kept.
pub fn resolve_compose_name(
    engine: ContainerEngine,
    project: &ContainerProject,
    path: Option<&OsStr>,
) -> Result<String, String> {
    let files = project.compose_file_arguments();
    // With `COMPOSE_FILE` in the folder's .env, Compose picks the files itself (T067).
    if files.is_empty() && !project.compose_files_from_env {
        return Err("Sem arquivo Compose".into());
    }
    let mut args = vec!["compose"];
    args.extend(files.iter().map(String::as_str));
    let mut json = args.clone();
    json.extend(["config", "--format", "json"]);
    if let Ok(output) =
        read_command_output_in(engine.program(), &json, Some(&project.directory), path)
        && let Some(name) = serde_json::from_str::<serde_json::Value>(&output)
            .ok()
            .and_then(|config| config.get("name")?.as_str().map(str::to_owned))
    {
        return Ok(name);
    }
    // podman-compose prints YAML only, and omits the project name unless `name:` is set.
    args.push("config");
    let output = read_command_output_in(engine.program(), &args, Some(&project.directory), path)?;
    let config = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&output)
        .map_err(|_| "O provedor Compose não informou o nome do ambiente".to_owned())?;
    match config.get("name").and_then(serde_yaml_ng::Value::as_str) {
        Some(name) if !name.is_empty() => Ok(name.to_owned()),
        // The provider accepted these files and merged them without a `name:`, so its
        // documented rule applies: COMPOSE_PROJECT_NAME, then the folder name.
        _ => Ok(estimate_compose_name(project)),
    }
}

/// Project name for the catalog: asked to the provider of the first engine whose CLI is
/// installed, or a local estimate that only serves to *find* conflicts.
pub fn compose_name(
    engines: &[EngineDiagnosis],
    project: &ContainerProject,
    path: Option<&OsStr>,
) -> ComposeName {
    engines
        .iter()
        .filter(|engine| engine.state != EngineState::Missing)
        .find_map(|engine| resolve_compose_name(engine.engine, project, path).ok())
        .map_or_else(
            || ComposeName::Estimated(estimate_compose_name(project)),
            ComposeName::Resolved,
        )
}

/// Local estimate of the Compose project name with Compose's precedence:
/// `COMPOSE_PROJECT_NAME` (environment, then `.env` next to the manifest), `name:` (an
/// override file wins over the main file, as in the merge), folder name.
pub fn estimate_compose_name(project: &ContainerProject) -> String {
    let from_dotenv = || {
        std::fs::read_to_string(project.directory.join(".env"))
            .ok()?
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
                let (key, value) = line.split_once('=')?;
                (key.trim() == "COMPOSE_PROJECT_NAME")
                    .then(|| value.trim().trim_matches(['"', '\'']).to_owned())
            })
            .rfind(|value| !value.is_empty())
    };
    let from_manifests = || {
        project
            .compose_overrides
            .iter()
            .rev()
            .chain(project.compose_file.iter())
            .find_map(|file| {
                let contents = std::fs::read_to_string(file).ok()?;
                let contents = contents.trim_start_matches('\u{feff}');
                serde_yaml_ng::from_str::<serde_yaml_ng::Value>(contents)
                    .ok()?
                    .get("name")?
                    .as_str()
                    .filter(|name| !name.is_empty() && !name.contains('$'))
                    .map(str::to_owned)
            })
    };
    let name = std::env::var("COMPOSE_PROJECT_NAME")
        .ok()
        .filter(|name| !name.is_empty())
        .or_else(from_dotenv)
        .or_else(from_manifests)
        .unwrap_or_else(|| {
            project
                .directory
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
    normalize_compose_name(&name)
}

/// Fresh check right before `up` or `stop`: resolves the name again and queries the engine,
/// so containers created from the terminal after the last refresh are taken into account.
pub fn verify_compose_action(
    action: ContainerAction,
    engine: ContainerEngine,
    project: &ContainerProject,
    catalog: &[ComposeEnvironment],
    confirmed_volumes: &[String],
    path: Option<&OsStr>,
) -> Result<(), BlockedAction> {
    let environment = ComposeEnvironment {
        directory: project.directory.clone(),
        name: resolve_compose_name(engine, project, path).map_or_else(
            |_| ComposeName::Estimated(String::new()),
            ComposeName::Resolved,
        ),
    };
    let containers = query_engine_containers(engine, path).ok();
    let volumes = list_compose_volumes(engine, path).ok();
    let safety = classify_environment(
        &environment,
        catalog,
        engine,
        containers.as_deref(),
        volumes.as_deref(),
        confirmed_volumes,
    );
    guard_environment_action(action, &safety, &project.directory)
}

/// Runs right before a container command starts; an error cancels the command.
pub type Precheck = Box<dyn FnOnce() -> Result<(), String> + Send>;

const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const EXECUTION_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerExecutionOutcome {
    Succeeded,
    Failed(String),
    Cancelled,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerExecutionEvent {
    Output(String),
    Finished(ContainerExecutionOutcome),
}

pub struct ContainerExecution {
    pub events: Receiver<ContainerExecutionEvent>,
    cancel: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl ContainerExecution {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn cancellation_requested(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

impl Drop for ContainerExecution {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProbeResult {
    Missing,
    Success,
    /// The error output, capped, for telling a stopped engine from other failures.
    Failed(String),
    TimedOut,
}

/// Read-only queries. No install, VM start, pull, build or container lifecycle action.
pub fn inspect_container_engines(path: Option<&OsStr>) -> Vec<EngineDiagnosis> {
    let os = HostOs::current();
    let mut facts = None;
    [ContainerEngine::Docker, ContainerEngine::Podman]
        .into_iter()
        .map(|engine| {
            let mut diagnosis = diagnose_engine(engine, |args| probe(engine.program(), args, path));
            if diagnosis.state == EngineState::Unavailable
                && let Some(stderr) = &diagnosis.failure
            {
                let failure = classify_info_failure(engine, os, stderr);
                if failure == InfoFailure::Stopped {
                    // Only read-only queries: nothing is started here.
                    let facts = facts.get_or_insert_with(|| gather_start_facts(path));
                    diagnosis.start = plan_start(engine, os, failure, facts);
                }
            }
            diagnosis
        })
        .collect()
}

pub fn execute_container_command(
    command: ContainerCommand,
    path: Option<&OsStr>,
) -> Result<ContainerExecution, String> {
    execute_container_command_with_timeout(command, path, EXECUTION_TIMEOUT, None)
}

/// Like [`execute_container_command`], but `precheck` runs on the worker thread first and
/// cancels the command when it fails.
pub fn execute_container_command_checked(
    command: ContainerCommand,
    path: Option<&OsStr>,
    precheck: Precheck,
) -> Result<ContainerExecution, String> {
    execute_container_command_with_timeout(command, path, EXECUTION_TIMEOUT, Some(precheck))
}

fn execute_container_command_with_timeout(
    command: ContainerCommand,
    path: Option<&OsStr>,
    timeout: Duration,
    precheck: Option<Precheck>,
) -> Result<ContainerExecution, String> {
    if !matches!(command.program, "docker" | "podman") {
        return Err("Comando de container não permitido".into());
    }
    if !command.working_directory.is_dir() {
        return Err(format!(
            "A pasta do projeto não existe: {}",
            command.working_directory.display()
        ));
    }
    let executable = find_executable(command.program, path)
        .ok_or_else(|| format!("{} não foi encontrado no PATH", command.program))?;
    let environment_path = path.map(ToOwned::to_owned);
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let (sender, events) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        if let Some(precheck) = precheck {
            let checked = precheck();
            // The precheck can take several engine queries; a cancel or app close during it
            // must keep the command from starting at all.
            if worker_cancel.load(Ordering::Relaxed) {
                let _ = sender.send(ContainerExecutionEvent::Finished(
                    ContainerExecutionOutcome::Cancelled,
                ));
                return;
            }
            if let Err(reason) = checked {
                let _ = sender.send(ContainerExecutionEvent::Finished(
                    ContainerExecutionOutcome::Failed(reason),
                ));
                return;
            }
        }
        let mut process = Command::new(executable);
        process
            .args(&command.args)
            .current_dir(plain_path(&command.working_directory))
            .stdin(Stdio::null())
            // Validating prints the resolved Compose configuration, secrets included
            // (T009, R1): its standard output never reaches the session or "Copiar logs".
            .stdout(if command.discards_output() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stderr(Stdio::piped());
        if let Some(path) = environment_path {
            process.env("PATH", path);
        }
        configure_background_command(&mut process);
        let mut child = match process.spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = sender.send(ContainerExecutionEvent::Finished(
                    ContainerExecutionOutcome::Failed(format!(
                        "Não foi possível iniciar {}: {error}",
                        command.display()
                    )),
                ));
                return;
            }
        };
        let stdout = child
            .stdout
            .take()
            .map(|stdout| spawn_execution_output_reader(stdout, sender.clone()));
        let stderr = child
            .stderr
            .take()
            .map(|stderr| spawn_execution_output_reader(stderr, sender.clone()));
        let started_at = Instant::now();
        let outcome = loop {
            if worker_cancel.load(Ordering::Relaxed) {
                terminate_container_process(&mut child);
                break ContainerExecutionOutcome::Cancelled;
            }
            if started_at.elapsed() >= timeout {
                terminate_container_process(&mut child);
                break ContainerExecutionOutcome::TimedOut;
            }
            match child.try_wait() {
                Ok(Some(status)) if status.success() => {
                    break ContainerExecutionOutcome::Succeeded;
                }
                Ok(Some(status)) => {
                    break ContainerExecutionOutcome::Failed(format!(
                        "{} encerrou com código {}",
                        command.label,
                        status
                            .code()
                            .map_or_else(|| "desconhecido".into(), |code| code.to_string())
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(error) => {
                    terminate_container_process(&mut child);
                    break ContainerExecutionOutcome::Failed(format!(
                        "Não foi possível acompanhar {}: {error}",
                        command.label
                    ));
                }
            }
        };
        if let Some(reader) = stdout {
            let _ = reader.join();
        }
        if let Some(reader) = stderr {
            let _ = reader.join();
        }
        let _ = sender.send(ContainerExecutionEvent::Finished(outcome));
    });
    Ok(ContainerExecution {
        events,
        cancel,
        worker: Some(worker),
    })
}

fn spawn_execution_output_reader(
    reader: impl Read + Send + 'static,
    sender: Sender<ContainerExecutionEvent>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            let _ = sender.send(ContainerExecutionEvent::Output(strip_terminal_sequences(
                &line,
            )));
        }
    })
}

fn terminate_container_process(child: &mut std::process::Child) {
    let _ = crate::ports::terminate_process_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

fn diagnose_engine(
    engine: ContainerEngine,
    mut run: impl FnMut(&[&str]) -> ProbeResult,
) -> EngineDiagnosis {
    let cli = run(&["--version"]);
    if cli != ProbeResult::Success {
        return EngineDiagnosis {
            engine,
            state: match cli {
                ProbeResult::Missing => EngineState::Missing,
                ProbeResult::TimedOut => EngineState::TimedOut,
                _ => EngineState::QueryFailed,
            },
            compose_available: false,
            start: None,
            failure: None,
        };
    }
    let (state, failure) = match run(&["info"]) {
        ProbeResult::Success => (EngineState::Ready, None),
        ProbeResult::TimedOut => (EngineState::TimedOut, None),
        ProbeResult::Failed(stderr) => (EngineState::Unavailable, Some(stderr)),
        ProbeResult::Missing => (EngineState::Unavailable, None),
    };
    let compose_available = run(&["compose", "version"]) == ProbeResult::Success;
    EngineDiagnosis {
        engine,
        state,
        compose_available,
        start: None,
        failure,
    }
}

/// The error output of a finished query, at most `PROBE_STDERR_LIMIT` bytes.
fn read_capped_stderr(child: &mut std::process::Child) -> String {
    let mut bytes = Vec::new();
    if let Some(stderr) = child.stderr.take() {
        let _ = stderr.take(PROBE_STDERR_LIMIT).read_to_end(&mut bytes);
    }
    strip_terminal_sequences(String::from_utf8_lossy(&bytes).trim())
}

const PROBE_STDERR_LIMIT: u64 = 4096;

fn probe(program: &str, args: &[&str], path: Option<&OsStr>) -> ProbeResult {
    let Some(executable) = find_executable(program, path) else {
        return ProbeResult::Missing;
    };
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    configure_background_command(&mut command);
    let Ok(mut child) = command.spawn() else {
        return ProbeResult::Failed(String::new());
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    ProbeResult::Success
                } else {
                    ProbeResult::Failed(read_capped_stderr(&mut child))
                };
            }
            Ok(None) if started.elapsed() < PROBE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50))
            }
            result => {
                let _ = crate::ports::terminate_process_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return if result.is_err() {
                    ProbeResult::Failed(String::new())
                } else {
                    ProbeResult::TimedOut
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use localcodepilot_core::compose_safety::ComposeSafety;

    #[test]
    fn reads_compose_volumes_from_docker_and_podman() {
        // Real `volume inspect --format "{{json .}}"` rows (Docker 29.9 and Podman 6.1), plus
        // a `volume ls` row in Docker's text-label form, which has no creation time.
        let output = concat!(
            r#"{"CreatedAt":"2026-10-31T21:35:40Z","Driver":"local","Labels":{"com.docker.compose.config-hash":"5a8d","com.docker.compose.project":"docker","com.docker.compose.volume":"dados"},"Mountpoint":"/var/lib/docker/volumes/docker_dados/_data","Name":"docker_dados","Scope":"local"}"#,
            "\n",
            r#"{"Driver":"local","Labels":"com.docker.volume.anonymous=","Name":"2bd5a26c7e71","Scope":"local"}"#,
            "\n",
            r#"{"Name":"lcpqa_dados","Driver":"local","CreatedAt":"2026-10-31T17:54:36.129741651-03:00","Labels":{"com.docker.compose.project":"lcpqa","com.docker.compose.volume":"dados"},"Scope":"local"}"#,
            "\n",
            r#"{"Driver":"local","Labels":"com.docker.compose.project=antigo","Name":"antigo_dados","Scope":"local"}"#,
        );
        let volumes = parse_compose_volumes(output);
        assert_eq!(
            volumes,
            [
                ComposeVolume {
                    name: "docker_dados".into(),
                    project: "docker".into(),
                    created_at: Some("2026-10-31T21:35:40Z".into()),
                },
                ComposeVolume {
                    name: "lcpqa_dados".into(),
                    project: "lcpqa".into(),
                    created_at: Some("2026-10-31T17:54:36.129741651-03:00".into()),
                },
                ComposeVolume {
                    name: "antigo_dados".into(),
                    project: "antigo".into(),
                    created_at: None,
                }
            ]
        );
        assert_eq!(
            volumes[0].identity().as_deref(),
            Some("docker_dados@2026-10-31T21:35:40Z")
        );
        assert_eq!(volumes[2].identity(), None);
    }

    #[test]
    fn estimates_the_compose_name_with_compose_precedence() {
        if std::env::var_os("COMPOSE_PROJECT_NAME").is_some() {
            return; // The variable would take precedence over every case below.
        }
        let root = std::env::temp_dir().join(format!(
            "lcp-compose-name-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let directory = root.join("Minha Loja").join("Docker");
        std::fs::create_dir_all(&directory).unwrap();
        let manifest = directory.join("compose.yaml");
        let override_file = directory.join("compose.override.yaml");
        std::fs::write(&manifest, "services:\n  web:\n    image: nginx\n").unwrap();
        let project = ContainerProject {
            directory: directory.clone(),
            dockerfile: None,
            compose_file: Some(manifest.clone()),
            compose_overrides: vec![override_file.clone()],
            base_images: vec![],
            services: vec![],
            warnings: vec![],
            error: None,
            ..Default::default()
        };
        assert_eq!(estimate_compose_name(&project), "docker");
        // A BOM does not hide `name:`.
        std::fs::write(&manifest, "\u{feff}name: Loja_Web\nservices: {}\n").unwrap();
        assert_eq!(estimate_compose_name(&project), "loja_web");
        // The override wins, as in Compose's merge.
        std::fs::write(&override_file, "name: loja-override\n").unwrap();
        assert_eq!(estimate_compose_name(&project), "loja-override");
        // `.env` wins over the files, also with `export` and spaces.
        std::fs::write(
            directory.join(".env"),
            "export COMPOSE_PROJECT_NAME = \"-Via-Env\"\n",
        )
        .unwrap();
        assert_eq!(estimate_compose_name(&project), "via-env");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reads_the_compose_project_label_of_containers() {
        let docker = r#"{"ID":"abc123def456","Names":"docker-db-1","State":"running","Labels":"com.docker.compose.project=docker,com.docker.compose.project.working_dir=C:\\loja\\docker,com.docker.compose.service=db"}"#;
        let rows = parse_container_rows(ContainerEngine::Docker, docker);
        assert_eq!(rows[0].compose_project.as_deref(), Some("docker"));
        let podman = r#"{"Id":"abcdef987654","Names":["docker-db-1"],"State":"running","Labels":{"com.docker.compose.project":"docker"}}"#;
        let rows = parse_container_rows(ContainerEngine::Podman, podman);
        assert_eq!(rows[0].compose_project.as_deref(), Some("docker"));
    }

    /// Manual check with real engines and disposable data only: two projects whose Compose
    /// files live in folders with the same name. Covers operations started from a terminal
    /// and through the app. Requires the engine running and `nginx:alpine` available:
    /// `LCP_QA_ENGINES=docker,podman cargo test -p localcodepilot-platform -- --ignored compose_name_collision`
    #[test]
    #[ignore = "requires Docker and/or Podman running"]
    fn compose_name_collision_never_lets_one_project_touch_the_other() {
        let engines = std::env::var("LCP_QA_ENGINES").unwrap_or_else(|_| "docker".into());
        for engine in engines.split(',').map(str::trim) {
            let engine = match engine {
                "podman" => ContainerEngine::Podman,
                _ => ContainerEngine::Docker,
            };
            collision_scenario(engine);
        }
    }

    fn collision_scenario(engine: ContainerEngine) {
        use localcodepilot_core::compose_safety::classify_environment;
        use std::fs;

        /// Removes only the disposable environments of this scenario, also when it fails.
        struct Cleanup(ContainerEngine, std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                for name in ["lcpqa-compose", "lcpqa-projeto-b"] {
                    let _ = Command::new(self.0.program())
                        .args([
                            "compose",
                            "-p",
                            name,
                            "down",
                            "--volumes",
                            "--remove-orphans",
                        ])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
                let _ = fs::remove_dir_all(&self.1);
            }
        }

        let root =
            std::env::temp_dir().join(format!("lcpqa-colisao-{engine}-{}", std::process::id()));
        drop(Cleanup(engine, root.clone()));
        let _cleanup = Cleanup(engine, root.clone());
        // Both folders resolve to the disposable Compose name "lcpqa-compose".
        let folder_a = root.join("projeto-a").join("lcpqa-compose");
        let folder_b = root.join("projeto-b").join("lcpqa-compose");
        let manifest = "services:\n  web:\n    image: docker.io/library/nginx:alpine\n    volumes:\n      - dados:/usr/share/nginx/html\nvolumes:\n  dados:\n";
        for folder in [&folder_a, &folder_b] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("compose.yaml"), manifest).unwrap();
        }
        let project = |folder: &std::path::Path| ContainerProject {
            directory: folder.to_path_buf(),
            dockerfile: None,
            compose_file: Some(folder.join("compose.yaml")),
            compose_overrides: vec![],
            base_images: vec![],
            services: vec![],
            warnings: vec![],
            error: None,
            ..Default::default()
        };
        let (a, b) = (project(&folder_a), project(&folder_b));
        let terminal = |folder: &std::path::Path, args: &[&str]| {
            let status = Command::new(engine.program())
                .arg("compose")
                .args(args)
                .current_dir(folder)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "{engine} compose {args:?}");
        };
        let environment = |project: &ContainerProject| ComposeEnvironment {
            directory: project.directory.clone(),
            name: ComposeName::Resolved(resolve_compose_name(engine, project, None).unwrap()),
        };
        let ids = || {
            query_engine_containers(engine, None)
                .unwrap()
                .into_iter()
                .filter(|container| container.compose_project.as_deref() == Some("lcpqa-compose"))
                .map(|container| (container.id, container.project_directory))
                .collect::<Vec<_>>()
        };

        // 1. The provider resolves the same name for both folders.
        assert_eq!(
            resolve_compose_name(engine, &a, None).unwrap(),
            "lcpqa-compose"
        );
        assert_eq!(
            resolve_compose_name(engine, &b, None).unwrap(),
            "lcpqa-compose"
        );
        let catalog = [environment(&a), environment(&b)];

        // 2. Terminal starts A; the app must refuse to start or stop B, and A is untouched.
        terminal(&folder_a, &["up", "--detach"]);
        let before = ids();
        assert_eq!(before.len(), 1);
        for action in [ContainerAction::Start, ContainerAction::Stop] {
            let blocked =
                verify_compose_action(action, engine, &b, &catalog, &[], None).unwrap_err();
            assert_eq!(blocked.title, "Nome de ambiente compartilhado");
        }
        let start_b = b.proposed_commands(engine)[1].clone();
        assert_eq!(start_b.action, ContainerAction::Start);
        let (catalog_check, project_b) = (catalog.to_vec(), b.clone());
        let execution = execute_container_command_checked(
            start_b,
            None,
            Box::new(move || {
                verify_compose_action(
                    ContainerAction::Start,
                    engine,
                    &project_b,
                    &catalog_check,
                    &[],
                    None,
                )
                .map_err(|blocked| blocked.title)
            }),
        )
        .unwrap();
        assert_eq!(
            finished(&execution.events),
            ContainerExecutionOutcome::Failed("Nome de ambiente compartilhado".into())
        );
        assert_eq!(ids(), before, "A must keep the same container");

        // 3. Giving B its own name resolves the conflict; the app starts B safely.
        fs::write(
            folder_b.join("compose.yaml"),
            format!("name: lcpqa-projeto-b\n{manifest}"),
        )
        .unwrap();
        let catalog = [environment(&a), environment(&b)];
        assert_eq!(
            catalog[1].name,
            ComposeName::Resolved("lcpqa-projeto-b".into())
        );
        let (catalog_check, project_b) = (catalog.to_vec(), b.clone());
        let execution = execute_container_command_checked(
            b.proposed_commands(engine)[1].clone(),
            None,
            Box::new(move || {
                verify_compose_action(
                    ContainerAction::Start,
                    engine,
                    &project_b,
                    &catalog_check,
                    &[],
                    None,
                )
                .map_err(|blocked| blocked.title)
            }),
        )
        .unwrap();
        assert_eq!(
            finished(&execution.events),
            ContainerExecutionOutcome::Succeeded
        );
        assert_eq!(ids(), before, "starting B must not recreate A");
        assert!(
            verify_compose_action(ContainerAction::Stop, engine, &a, &catalog, &[], None).is_ok()
        );

        // 4. App -> terminal: a third folder with the old name, started from the terminal,
        //    takes over A's container. The app now refuses to stop A.
        let folder_c = root.join("projeto-c").join("lcpqa-compose");
        fs::create_dir_all(&folder_c).unwrap();
        // A different configuration, as with two real projects: Compose recreates the
        // container (an identical one would be left untouched).
        fs::write(
            folder_c.join("compose.yaml"),
            manifest.replace(
                "    volumes:\n      - dados",
                "    environment:\n      ORIGEM: projeto-c\n    volumes:\n      - dados",
            ),
        )
        .unwrap();
        terminal(&folder_c, &["up", "--detach"]);
        let blocked = verify_compose_action(ContainerAction::Stop, engine, &a, &catalog, &[], None)
            .unwrap_err();
        assert_eq!(blocked.title, "Ambiente em uso por outra pasta");

        // 5. Data left without containers needs confirmation before A starts again.
        terminal(&folder_c, &["down"]);
        let volumes = list_compose_volumes(engine, None).unwrap();
        let unconfirmed = classify_environment(
            &catalog[0],
            &catalog,
            engine,
            Some(&query_engine_containers(engine, None).unwrap()),
            Some(&volumes),
            &[],
        );
        let ComposeSafety::UnconfirmedData { volumes, .. } = unconfirmed else {
            panic!("expected unconfirmed data, got {unconfirmed:?}");
        };
        let pending = volumes
            .iter()
            .map(|volume| {
                volume
                    .identity()
                    .expect("the engine reports creation times")
            })
            .collect::<Vec<_>>();
        assert!(
            verify_compose_action(ContainerAction::Start, engine, &a, &catalog, &[], None).is_err()
        );
        assert!(
            verify_compose_action(ContainerAction::Start, engine, &a, &catalog, &pending, None)
                .is_ok()
        );

        fn finished(events: &Receiver<ContainerExecutionEvent>) -> ContainerExecutionOutcome {
            loop {
                match events.recv_timeout(Duration::from_secs(300)).unwrap() {
                    ContainerExecutionEvent::Finished(outcome) => return outcome,
                    ContainerExecutionEvent::Output(_) => {}
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn cancelling_during_the_precheck_never_starts_the_command() {
        use localcodepilot_core::containers::ContainerAction;
        use std::{fs, path::Path};

        let directory = std::env::temp_dir().join(format!(
            "localcodepilot-precheck-cancel-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        fs::copy(
            Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/ping.exe"),
            directory.join("docker.exe"),
        )
        .unwrap();
        let command = ContainerCommand {
            action: ContainerAction::Start,
            label: "Iniciar ambiente",
            program: "docker",
            args: vec!["-n".into(), "30".into(), "127.0.0.1".into()],
            working_directory: directory.clone(),
        };
        let (started_tx, started_rx) = mpsc::channel();
        let execution = execute_container_command_with_timeout(
            command,
            Some(directory.as_os_str()),
            Duration::from_secs(60),
            // A slow but successful verification, cancelled while it runs.
            Some(Box::new(move || {
                let _ = started_tx.send(());
                std::thread::sleep(Duration::from_millis(500));
                Ok(())
            })),
        )
        .unwrap();
        started_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        execution.cancel();
        let outcome = match execution
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
            ContainerExecutionEvent::Finished(outcome) => outcome,
            ContainerExecutionEvent::Output(line) => panic!("command ran: {line}"),
        };
        assert_eq!(outcome, ContainerExecutionOutcome::Cancelled);
        drop(execution);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_precheck_cancels_the_command_before_it_starts() {
        use localcodepilot_core::containers::ContainerAction;
        use std::{fs, path::Path};

        let directory = std::env::temp_dir().join(format!(
            "localcodepilot-precheck-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        // Any run of the fake engine would create this file.
        let fake_docker = directory.join("docker.exe");
        fs::copy(
            Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/ping.exe"),
            &fake_docker,
        )
        .unwrap();
        let command = ContainerCommand {
            action: ContainerAction::Start,
            label: "Iniciar ambiente",
            program: "docker",
            args: vec!["-n".into(), "30".into(), "127.0.0.1".into()],
            working_directory: directory.clone(),
        };
        let started = Instant::now();
        let execution = execute_container_command_with_timeout(
            command,
            Some(directory.as_os_str()),
            Duration::from_secs(60),
            Some(Box::new(|| Err("Nome de ambiente compartilhado".into()))),
        )
        .unwrap();
        // The first event must be the cancellation: any output means the command ran.
        let outcome = match execution
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
            ContainerExecutionEvent::Finished(outcome) => outcome,
            ContainerExecutionEvent::Output(line) => panic!("command ran: {line}"),
        };
        assert_eq!(
            outcome,
            ContainerExecutionOutcome::Failed("Nome de ambiente compartilhado".into())
        );
        // ping -n 30 would take ~30 s if it had started.
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(execution);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reads_real_container_rows_and_compose_project_labels() {
        let output = r#"{"ID":"abc123","Names":"wordpress-web-1","Image":"wordpress:latest","State":"running","Status":"Up 2 minutes","Ports":"0.0.0.0:8080->80/tcp","Labels":"com.docker.compose.service=web,com.docker.compose.project.working_dir=/projects/wordpress"}"#;
        let rows = parse_container_rows(ContainerEngine::Docker, output);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].service.as_deref(), Some("web"));
        assert_eq!(
            rows[0].project_directory.as_deref(),
            Some(std::path::Path::new("/projects/wordpress"))
        );
        assert_eq!(rows[0].state, "running");
        let podman = r#"{"Id":"abcdef987654","Names":"db-1","Image":"mariadb","State":"exited","Labels":{"io.podman.compose.service":"db","io.podman.compose.project.working_dir":"/projects/wordpress"}}"#;
        let rows = parse_container_rows(ContainerEngine::Podman, podman);
        assert_eq!(rows[0].service.as_deref(), Some("db"));
        assert_eq!(rows[0].state, "exited");
    }

    #[test]
    fn reads_podman_rows_with_name_and_port_arrays() {
        // Shape of `podman ps --all --format "{{json .}}"` (Podman 4+, ListContainer).
        let output = concat!(
            r#"{"AutoRemove":false,"Command":["apache2-foreground"],"Created":1761900000,"Exited":false,"Id":"0f3c2b1a9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a","Image":"docker.io/library/wordpress:latest","Labels":{"com.docker.compose.project.working_dir":"C:\\Projetos\\Blog","com.docker.compose.service":"wordpress"},"Names":["blog-wordpress-1"],"Networks":["blog_default"],"Pod":"","Ports":[{"host_ip":"","container_port":80,"host_port":8080,"range":1,"protocol":"tcp"},{"host_ip":"127.0.0.1","container_port":8025,"host_port":8025,"range":2,"protocol":"tcp,udp"}],"State":"running","Status":"Up 3 minutes"}"#,
            "\n",
            r#"{"Id":"1a2b3c4d5e6f","Image":"docker.io/library/mariadb:11","Names":["blog-db-1"],"Ports":null,"State":"exited","Labels":{"com.docker.compose.service":"db"}}"#,
            "\n",
            r#"{"Id":"aabbccddeeff","Names":["legacy"],"Ports":[{"hostIP":"::","containerPort":3000,"hostPort":3000,"protocol":"tcp"},{"host_ip":"","container_port":80,"host_port":0,"protocol":"tcp"},{"host_ip":"","container_port":65535,"host_port":65535,"range":3,"protocol":"tcp"}],"State":"running"}"#,
        );
        let rows = parse_container_rows(ContainerEngine::Podman, output);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "blog-wordpress-1");
        assert_eq!(
            rows[0].ports,
            "0.0.0.0:8080->80/tcp, 127.0.0.1:8025->8025/tcp, 127.0.0.1:8026->8026/tcp, \
             127.0.0.1:8025->8025/udp, 127.0.0.1:8026->8026/udp"
        );
        assert_eq!(
            rows[0].browser_urls(),
            ["http://localhost:8080", "http://127.0.0.1:8025"]
        );
        assert_eq!(rows[0].service.as_deref(), Some("wordpress"));
        assert_eq!(rows[0].status, "Up 3 minutes");
        assert_eq!(rows[1].name, "blog-db-1");
        assert!(rows[1].ports.is_empty());
        assert_eq!(
            rows[2].ports,
            "[::]:3000->3000/tcp, 0.0.0.0:65535->65535/tcp"
        );
        assert_eq!(rows[2].browser_urls(), ["http://localhost:3000"]);
    }

    /// Manual check against real engines. Start a Compose project with a web service
    /// publishing port 80 and a `db` service on each engine, then run:
    /// `LCP_QA_PROJECT=<project folder> cargo test -p localcodepilot-platform -- --ignored real_engines`
    #[test]
    #[ignore = "requires Docker and Podman running a Compose fixture"]
    fn real_engines_list_fixture_containers_for_the_project() {
        let project = std::path::PathBuf::from(
            std::env::var_os("LCP_QA_PROJECT").expect("LCP_QA_PROJECT must name the fixture"),
        );
        let containers = list_runtime_containers(None);
        for engine in [ContainerEngine::Docker, ContainerEngine::Podman] {
            let rows = containers
                .iter()
                .filter(|container| container.engine == engine && container.belongs_to(&project))
                .collect::<Vec<_>>();
            for row in &rows {
                eprintln!(
                    "{engine} · {} · {} · {:?} · {:?}",
                    row.name,
                    row.state,
                    row.ports,
                    row.browser_urls()
                );
            }
            let web = rows
                .iter()
                .find(|container| !container.browser_urls().is_empty())
                .unwrap_or_else(|| panic!("{engine}: no web container with a URL"));
            assert_eq!(web.browser_urls().len(), 1, "{engine}: duplicated URLs");
            assert!(
                !web.name.starts_with(&web.id),
                "{engine}: name fell back to id"
            );
            assert!(
                rows.iter().any(
                    |container| container.answers_to_host("db") && container.state == "running"
                ),
                "{engine}: database container not associated"
            );
        }
    }

    #[test]
    fn reads_the_podman_machine_state_from_machine_list() {
        // Trimmed `podman machine list --format json` from Podman 6.1.4 on Windows.
        let stopped = r#"[{"Name":"podman-machine-default","Default":true,"Running":false,"Starting":false,"VMType":"wsl"}]"#;
        assert_eq!(parse_podman_machines(stopped), Some(PodmanMachine::Stopped));
        let running = r#"[{"Name":"other","Running":false},{"Name":"podman-machine-default","Running":true}]"#;
        assert_eq!(parse_podman_machines(running), Some(PodmanMachine::Running));
        assert_eq!(parse_podman_machines("[]"), Some(PodmanMachine::NotCreated));
        assert_eq!(parse_podman_machines("Error: cannot connect"), None);
    }

    #[test]
    fn host_inspection_with_empty_path_reports_missing_tools_without_changes() {
        let facts = inspect_container_host(Some(OsStr::new("")));
        assert_eq!(facts.os, HostOs::current());
        assert_eq!(facts.podman_machine, None);
        if facts.os == HostOs::Windows {
            assert_eq!(facts.wsl_ready, Some(false));
        } else {
            assert_eq!(facts.wsl_ready, None);
        }
    }

    #[test]
    fn missing_cli_never_queries_daemon_or_compose() {
        let mut calls = Vec::new();
        let result = diagnose_engine(ContainerEngine::Docker, |args| {
            calls.push(args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>());
            ProbeResult::Missing
        });
        assert_eq!(result.state, EngineState::Missing);
        assert_eq!(calls, vec![vec!["--version"]]);
        assert!(!result.compose_available);
    }

    #[test]
    fn distinguishes_engine_health_from_compose_provider() {
        for engine in [ContainerEngine::Docker, ContainerEngine::Podman] {
            let unavailable = diagnose_engine(engine, |args| {
                if args == ["info"] {
                    ProbeResult::Failed(String::new())
                } else {
                    ProbeResult::Success
                }
            });
            assert_eq!(unavailable.state, EngineState::Unavailable);
            assert!(unavailable.compose_available);
            let ready = diagnose_engine(engine, |args| {
                if args == ["compose", "version"] {
                    ProbeResult::Failed(String::new())
                } else {
                    ProbeResult::Success
                }
            });
            assert_eq!(ready.state, EngineState::Ready);
            assert!(!ready.compose_available);
            let timeout = diagnose_engine(engine, |args| {
                if args == ["info"] {
                    ProbeResult::TimedOut
                } else {
                    ProbeResult::Success
                }
            });
            assert_eq!(timeout.state, EngineState::TimedOut);
        }
    }

    #[test]
    fn inspection_with_empty_path_does_not_install_anything() {
        let diagnosis = inspect_container_engines(Some(OsStr::new("")));
        assert!(
            diagnosis
                .iter()
                .all(|engine| engine.state == EngineState::Missing)
        );
    }

    #[test]
    fn execution_rejects_unknown_programs_and_missing_directories() {
        let unknown = ContainerCommand {
            action: localcodepilot_core::containers::ContainerAction::Status,
            label: "Consultar estado",
            program: "shell",
            args: vec![],
            working_directory: std::env::temp_dir(),
        };
        assert!(execute_container_command(unknown, None).is_err());

        let missing = ContainerCommand {
            action: localcodepilot_core::containers::ContainerAction::Status,
            label: "Consultar estado",
            program: "docker",
            args: vec![],
            working_directory: std::env::temp_dir().join("localcodepilot-missing-container-dir"),
        };
        assert!(execute_container_command(missing, None).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn cancelled_and_timed_out_commands_stop_the_child_process() {
        use localcodepilot_core::containers::ContainerAction;
        use std::{fs, path::Path, sync::mpsc::RecvTimeoutError};

        let directory = std::env::temp_dir().join(format!(
            "localcodepilot-container-lifecycle-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        // A long-running Windows executable under the Docker name exercises the
        // exact runner without requiring a container engine in the test host.
        let fake_docker = directory.join("docker.exe");
        fs::copy(
            Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/ping.exe"),
            &fake_docker,
        )
        .unwrap();
        let command = ContainerCommand {
            action: ContainerAction::Status,
            label: "Consultar estado",
            program: "docker",
            args: vec!["-n".into(), "30".into(), "127.0.0.1".into()],
            working_directory: directory.clone(),
        };

        let cancelled = execute_container_command_with_timeout(
            command.clone(),
            Some(directory.as_os_str()),
            Duration::from_secs(10),
            None,
        )
        .unwrap();
        cancelled.cancel();
        assert_eq!(
            receive_outcome(&cancelled.events),
            ContainerExecutionOutcome::Cancelled
        );
        drop(cancelled);

        let timed_out = execute_container_command_with_timeout(
            command,
            Some(directory.as_os_str()),
            Duration::from_millis(250),
            None,
        )
        .unwrap();
        assert_eq!(
            receive_outcome(&timed_out.events),
            ContainerExecutionOutcome::TimedOut
        );
        drop(timed_out);

        let closing = execute_container_command_with_timeout(
            ContainerCommand {
                action: ContainerAction::Status,
                label: "Consultar estado",
                program: "docker",
                args: vec!["-n".into(), "30".into(), "127.0.0.1".into()],
                working_directory: directory.clone(),
            },
            Some(directory.as_os_str()),
            Duration::from_secs(10),
            None,
        )
        .unwrap();
        let close_started = Instant::now();
        drop(closing);
        assert!(close_started.elapsed() < Duration::from_secs(10));
        fs::remove_dir_all(directory).unwrap();

        fn receive_outcome(
            events: &Receiver<ContainerExecutionEvent>,
        ) -> ContainerExecutionOutcome {
            loop {
                match events.recv_timeout(Duration::from_secs(10)) {
                    Ok(ContainerExecutionEvent::Finished(outcome)) => return outcome,
                    Ok(ContainerExecutionEvent::Output(_)) => {}
                    Err(RecvTimeoutError::Timeout) => panic!("container command did not finish"),
                    Err(RecvTimeoutError::Disconnected) => panic!("container worker disconnected"),
                }
            }
        }
    }

    /// T009, R1: `compose config` prints the resolved configuration, secrets included. A
    /// fake `podman` prints a fictitious secret on stdout and a marker on stderr; when
    /// validating, only stderr and the exit code may reach the session.
    #[test]
    fn validating_never_forwards_the_printed_configuration() {
        use localcodepilot_core::containers::ContainerAction;
        use std::{fs, sync::mpsc::RecvTimeoutError};

        let directory = std::env::temp_dir().join(format!(
            "localcodepilot-validate-output-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        #[cfg(windows)]
        let args = |code: i32| -> Vec<String> {
            fs::copy(
                std::path::Path::new(&std::env::var_os("SystemRoot").unwrap())
                    .join("System32/cmd.exe"),
                directory.join("podman.exe"),
            )
            .unwrap();
            vec![
                "/C".into(),
                format!(
                    "echo PASSWORD: valor-ficticio-stdout& echo erro-ficticio-stderr 1>&2& exit /b {code}"
                ),
            ]
        };
        #[cfg(unix)]
        let args = |code: i32| -> Vec<String> {
            use std::os::unix::fs::PermissionsExt;
            let script = directory.join("podman");
            fs::write(
                &script,
                "#!/bin/sh\necho 'PASSWORD: valor-ficticio-stdout'\necho erro-ficticio-stderr >&2\nexit \"$1\"\n",
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            vec![code.to_string()]
        };
        let run = |action: ContainerAction, code: i32| {
            let execution = execute_container_command_with_timeout(
                ContainerCommand {
                    action,
                    label: "Validar configuração",
                    program: "podman",
                    args: args(code),
                    working_directory: directory.clone(),
                },
                Some(directory.as_os_str()),
                Duration::from_secs(20),
                None,
            )
            .unwrap();
            let mut lines = Vec::new();
            loop {
                match execution.events.recv_timeout(Duration::from_secs(20)) {
                    Ok(ContainerExecutionEvent::Output(line)) => lines.push(line),
                    Ok(ContainerExecutionEvent::Finished(outcome)) => return (lines, outcome),
                    Err(RecvTimeoutError::Timeout) => panic!("validation did not finish"),
                    Err(RecvTimeoutError::Disconnected) => panic!("worker disconnected"),
                }
            }
        };
        let leaked = |lines: &[String]| lines.iter().any(|line| line.contains("valor-ficticio"));
        let has_error = |lines: &[String]| lines.iter().any(|line| line.contains("erro-ficticio"));

        let (lines, outcome) = run(ContainerAction::Validate, 0);
        assert_eq!(outcome, ContainerExecutionOutcome::Succeeded);
        assert!(!leaked(&lines), "{lines:?}");
        assert!(has_error(&lines), "stderr is kept for diagnosis: {lines:?}");

        let (lines, outcome) = run(ContainerAction::Validate, 3);
        assert!(
            matches!(&outcome, ContainerExecutionOutcome::Failed(reason) if reason.contains('3')),
            "{outcome:?}"
        );
        assert!(!leaked(&lines), "{lines:?}");
        assert!(has_error(&lines), "{lines:?}");

        // Other actions keep their output: "Consultar estado" shows what the engine prints.
        let (lines, _) = run(ContainerAction::Status, 0);
        assert!(leaked(&lines), "{lines:?}");
        let _ = fs::remove_dir_all(directory);
    }

    /// The same check with a real Compose provider: `docker compose config` without
    /// `--quiet` (the arguments used for Podman), on a valid and an invalid disposable file.
    /// `config` starts nothing. Needs the Docker CLI: `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs the Docker CLI"]
    fn validating_a_real_compose_file_keeps_its_secrets_off_the_session() {
        use localcodepilot_core::containers::ContainerAction;
        use std::{fs, sync::mpsc::RecvTimeoutError};

        let root = std::env::temp_dir().join(format!(
            "localcodepilot-validate-real-{}",
            std::process::id()
        ));
        let validate = |name: &str, compose: &str| {
            let directory = root.join(name);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("compose.yaml"), compose).unwrap();
            fs::write(
                directory.join(".env"),
                "SENHA_FICTICIA=valor-ficticio-do-env\n",
            )
            .unwrap();
            let execution = execute_container_command_with_timeout(
                ContainerCommand {
                    action: ContainerAction::Validate,
                    label: "Validar configuração",
                    program: "docker",
                    args: vec!["compose".into(), "config".into()],
                    working_directory: directory,
                },
                std::env::var_os("PATH").as_deref(),
                Duration::from_secs(60),
                None,
            )
            .unwrap();
            let mut lines = Vec::new();
            loop {
                match execution.events.recv_timeout(Duration::from_secs(60)) {
                    Ok(ContainerExecutionEvent::Output(line)) => lines.push(line),
                    Ok(ContainerExecutionEvent::Finished(outcome)) => return (lines, outcome),
                    Err(RecvTimeoutError::Timeout) => panic!("validation did not finish"),
                    Err(RecvTimeoutError::Disconnected) => panic!("worker disconnected"),
                }
            }
        };

        let (lines, outcome) = validate(
            "valido",
            "name: lcp-validate-real\nservices:\n  web:\n    image: nginx:alpine\n    environment:\n      PASSWORD: ${SENHA_FICTICIA}\n      API_TOKEN: valor-ficticio-no-compose\n",
        );
        println!("válido: {outcome:?}, {} linha(s) na sessão", lines.len());
        assert_eq!(outcome, ContainerExecutionOutcome::Succeeded, "{lines:?}");
        assert!(
            !lines.iter().any(|line| line.contains("valor-ficticio")),
            "{lines:?}"
        );

        let (lines, outcome) = validate(
            "invalido",
            "name: lcp-validate-real\nservices:\n  web:\n    image: nginx:alpine\n    ports: [\"não-é-porta\"]\n    environment:\n      PASSWORD: ${SENHA_FICTICIA}\n",
        );
        println!("inválido: {outcome:?}, erro: {lines:?}");
        assert!(
            matches!(outcome, ContainerExecutionOutcome::Failed(_)),
            "{outcome:?}"
        );
        assert!(
            !lines.is_empty(),
            "the provider's error is kept for diagnosis"
        );
        assert!(
            !lines.iter().any(|line| line.contains("valor-ficticio")),
            "{lines:?}"
        );
        let _ = fs::remove_dir_all(root);
    }
}
