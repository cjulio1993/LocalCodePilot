//! Support for running processes: their commands, output decoding and readers, stopping,
//! HTTP health checks, listening ports, port conflicts and the state labels.

use super::*;

/// What to do after a process failed, read from its logs. `changes_port`: the app can start
/// this command on another port (a known server with a port option, `PortOverride`); without
/// it, trying again only repeats a port already in use (#234).
pub(super) const PORT_IN_USE_FIXED: &str = "A porta está em uso. O LocalCodePilot não consegue trocar a porta deste comando. Pare o programa que ocupa a porta ou altere a porta usada pelo projeto, por exemplo na variável PORT, se ele a utilizar, ou no comando de início. Depois, tente de novo.";

/// The suggestion when the port is held by a project the app started (T092).
pub(super) fn port_held_suggestion(project: &str) -> String {
    format!(
        "Pare o projeto {project} ou altere a porta usada por este projeto, por exemplo na variável PORT, se ele a utilizar, ou no comando de início. Depois, tente de novo."
    )
}

/// Windows cannot start a program inside a folder whose path passes its old limit unless
/// long paths are enabled: `CreateProcess` fails with error 267 ("O nome do diretório é
/// inválido") or 206 (name too long), and so does a terminal.
pub(super) const PATH_TOO_LONG: &str = "O Windows não conseguiu executar o projeto porque o caminho da pasta é longo demais nesta configuração. Mova o projeto para uma pasta com caminho mais curto, como C:\\projetos, e tente de novo.";

/// The longest working folder Windows accepts without long paths: MAX_PATH (260) minus the
/// room it keeps for a file name.
const LONGEST_WORKING_FOLDER: usize = 247;

/// What the log says when a program could not start in `folder`. Errors 267 and 206 also
/// have other causes; only with a folder past the limit do they name its length, which is
/// what `is_path_too_long` recognizes.
pub(super) fn spawn_error(error: &std::io::Error, folder: &Path) -> String {
    let length = plain_path(folder).to_string_lossy().chars().count();
    if matches!(error.raw_os_error(), Some(206 | 267)) && length > LONGEST_WORKING_FOLDER {
        format!("{error} (caminho da pasta com {length} caracteres)")
    } else {
        error.to_string()
    }
}

/// Whether an error (lowercased) is Windows refusing a folder too long to start a program in.
pub(super) fn is_path_too_long(details: &str) -> bool {
    details.contains("(caminho da pasta com ")
}

pub(super) fn process_error_suggestion(logs: &[String], changes_port: bool) -> Option<String> {
    if logs.is_empty() {
        return None;
    }
    let details = logs.join("\n").to_ascii_lowercase();
    let suggestion = if details.contains("r_tempdir") {
        "O R não conseguiu usar uma pasta temporária sem espaços. Verifique se o LocalCodePilot pode criar arquivos nesta máquina e tente Iniciar novamente."
    } else if details.contains("não ficou disponível")
        || details.contains("did not become available")
    {
        "Confira nos logs se o servidor aceitou a porta informada e se terminou de carregar. Depois, tente iniciar novamente."
    } else if details.contains("deixou de responder") {
        "O processo continuou aberto, mas parou de escutar a porta. Verifique o erro imediatamente anterior nos logs e reinicie o serviço."
    } else if details.contains("eaddrinuse")
        || details.contains("address already in use")
        || details.contains("endereço já está em uso")
    {
        if changes_port {
            "Outra aplicação ocupou a porta durante a inicialização. Tente novamente para o LocalCodePilot selecionar uma nova porta."
        } else {
            PORT_IN_USE_FIXED
        }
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

pub(super) fn process_command(process: &ProjectProcess) -> Command {
    process_command_on_port(process, None, None)
}

pub(super) fn process_command_on_port(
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
pub(super) fn decode_output(bytes: &[u8]) -> String {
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
pub(super) fn decode_oem(bytes: &[u8]) -> Option<String> {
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

pub(super) fn spawn_output_reader(
    reader: impl Read + Send + 'static,
    sender: mpsc::Sender<String>,
) {
    std::thread::spawn(move || read_output(reader, &sender, |_| {}));
}

/// Like [`spawn_output_reader`], and also wakes the interface: new lines are shown within
/// [`OUTPUT_REPAINT_DELAY`] and the end of the output (the process closed it, usually by
/// exiting) is handled right away. The interface then does not need to redraw on a fixed
/// short interval while a project runs.
pub(super) fn spawn_output_reader_waking(
    reader: impl Read + Send + 'static,
    sender: mpsc::Sender<String>,
    repaint: egui::Context,
) {
    std::thread::spawn(move || {
        let mut last_request: Option<Instant> = None;
        read_output(reader, &sender, |event| match event {
            OutputEvent::Line => {
                // A burst of lines asks once: the first request already schedules the frame
                // that reads every line sent before it.
                let now = Instant::now();
                if last_request
                    .is_none_or(|last| now.duration_since(last) >= OUTPUT_REPAINT_THROTTLE)
                {
                    last_request = Some(now);
                    repaint.request_repaint_after(OUTPUT_REPAINT_DELAY);
                }
            }
            OutputEvent::Closed => repaint.request_repaint(),
        });
    });
}

/// How soon a new output line reaches the screen.
pub(super) const OUTPUT_REPAINT_DELAY: Duration = Duration::from_millis(100);
/// Lines read within this interval of a repaint request ride on that request. Shorter than
/// [`OUTPUT_REPAINT_DELAY`], so each of them is already in the channel when that frame runs.
const OUTPUT_REPAINT_THROTTLE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OutputEvent {
    Line,
    Closed,
}

fn read_output(
    reader: impl Read,
    sender: &mpsc::Sender<String>,
    mut on_event: impl FnMut(OutputEvent),
) {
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
            return;
        }
        on_event(OutputEvent::Line);
    }
    on_event(OutputEvent::Closed);
}

//
/// A project that is starting is checked at its start interval; otherwise once a second is
/// enough for the 2, 3 and 10 second checks. Output, exits and the answers of background checks
/// wake the interface by themselves.
pub(super) fn process_poll_delay(starting: bool) -> Duration {
    if starting {
        PROCESS_START_CHECK_INTERVAL
    } else {
        RUNNING_POLL_INTERVAL
    }
}

pub(super) fn terminate_process(child: &mut Child) {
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

pub(super) fn schedule_http_health_check(
    running: &mut RunningProcess,
    url: String,
    now: Instant,
    repaint: &egui::Context,
) {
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
    let repaint = repaint.clone();
    std::thread::spawn(move || {
        let _ = sender.send(probe_http_health(url));
        // The badge shows the answer as soon as it arrives.
        repaint.request_repaint();
    });
}

pub(super) fn probe_http_health(url: String) -> HttpHealthCheckResult {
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

pub(super) fn classify_http_health(status_code: u16, response_time_ms: u128) -> HttpHealthStatus {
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

pub(super) fn http_health_display(status: &HttpHealthStatus) -> (String, Color32) {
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

pub(super) fn project_process_ids(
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

pub(super) fn process_matches_search(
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
pub(super) fn probe_listening_port(
    running: &mut RunningProcess,
    now: Instant,
    repaint: &egui::Context,
) -> Option<Port> {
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
    let repaint = repaint.clone();
    std::thread::spawn(move || {
        // Only ports that answer like a web server: tools such as the Gradle daemon listen
        // on ports of their own before the site is up.
        let ports = listening_ports(root)
            .into_iter()
            .filter(|port| answers_http(*port))
            .collect::<Vec<_>>();
        let _ = sender.send(ports);
        repaint.request_repaint();
    });
    None
}

/// Node (9229), Java (5005) and live-reload (35729) debug ports are not the site.
pub(super) fn choose_listening_port(ports: &[Port], printed: &[LocalServerUrl]) -> Option<Port> {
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

pub(super) fn process_exposes_application_url(project: &Project, process: &ProjectProcess) -> bool {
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

pub(super) fn port_conflict_details(conflict: &PortConflict) -> String {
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

/// `holder`: the project the app started that holds the port, when there is one (T070).
pub(super) fn port_conflict_message(
    process_name: &str,
    conflict: &PortConflict,
    holder: Option<&str>,
) -> String {
    match holder {
        Some(project) => format!(
            "Não foi possível iniciar {process_name}: o projeto {project} já está usando a porta {}.",
            conflict.port.value()
        ),
        None => format!(
            "Não foi possível iniciar {process_name}: {}.",
            port_conflict_details(conflict).to_lowercase()
        ),
    }
}

pub(super) fn process_state_key(state: ProcessState) -> &'static str {
    match state {
        ProcessState::Stopped => "stopped",
        ProcessState::Completed => "completed",
        ProcessState::Starting => "starting",
        ProcessState::Running => "running",
        ProcessState::Failed => "failed",
    }
}

pub(super) fn service_history_status(status: &str) -> &'static str {
    match status {
        "starting" => "inicialização interrompida",
        "running" => "executado com sucesso",
        "failed" => "falhou",
        "completed" => "concluído com sucesso",
        _ => "finalizado",
    }
}

pub(super) fn process_state_display(state: ProcessState) -> (&'static str, Color32) {
    match state {
        // Only the four states of the fixed vocabulary (T041, D-01). A command that ended on its
        // own is Parado; one that failed is Com problema, with the reason under the row.
        ProcessState::Stopped | ProcessState::Completed => ("Parado", theme::MUTED),
        ProcessState::Starting => ("Iniciando", theme::PRIMARY),
        ProcessState::Running => ("Rodando", theme::SUCCESS),
        ProcessState::Failed => ("Com problema", theme::WARNING),
    }
}

/// Who listens on the port reserved for a running project.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum PortListener {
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
pub(super) struct VerifiedListener {
    pub(super) process_id: u32,
    pub(super) started_at: Option<u64>,
}

/// Whether `process_id` is still the confirmed listener: same PID and same start time. Without
/// a start time, the earlier confirmation is not reused.
pub(super) fn still_verified(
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

/// Who listens on a project's reserved port, as read by [`check_project_port`].
#[derive(Debug)]
pub(super) struct PortCheck {
    pub(super) port: Port,
    pub(super) listener: PortListener,
    /// The confirmed listener when `listener` is the project, with its start time; otherwise
    /// the one the check started from.
    pub(super) verified: Option<VerifiedListener>,
    /// The project and another program listen on the port at the same time (Windows lets a
    /// server on `::` or 0.0.0.0 share it with one on 127.0.0.1): a sure conflict, with
    /// nothing left to wait for.
    pub(super) shared: bool,
}

/// Reads the port table and the process tree: slow enough (the whole process table is read)
/// to stay off the interface thread. Only values go in, so it runs on any thread.
pub(super) fn check_project_port(
    port: Port,
    verified: Option<VerifiedListener>,
    project_process: u32,
) -> PortCheck {
    // The port only counts when this process (or a child) listens on it; otherwise the app
    // would mark the project as running and check another program's site.
    let listeners = listener_process_ids(port);
    // One read of the process table answers every question below (start times, names,
    // ancestry); none is needed when nobody listens.
    let snapshot = (!listeners.is_empty()).then(ProcessSnapshot::take);
    // A process born after the snapshot (a server that just started) is read directly, as
    // before, so it is not taken for another program.
    let known = |process_id: u32| {
        snapshot
            .as_ref()
            .filter(|snapshot| snapshot.contains(process_id))
    };
    let started_at = |process_id: u32| match known(process_id) {
        Some(snapshot) => snapshot.started_at(process_id),
        None => process_started_at(process_id),
    };
    let descends_from = |process_id: u32, ancestor: u32| match known(process_id) {
        Some(snapshot) => snapshot.descends_from(process_id, ancestor),
        None => process_descends_from(process_id, ancestor),
    };
    let belongs = |process_id: &u32| {
        still_verified(verified, *process_id, started_at)
            || descends_from(*process_id, project_process)
    };
    let own_listener = listeners
        .iter()
        .copied()
        .find(|process_id| belongs(process_id));
    // Windows lets a server on 0.0.0.0 share the port with another program on 127.0.0.1,
    // and the browser and the check then reach that other program: a port conflict, not
    // the project's site. Listeners of the project itself on IPv4 and IPv6 are not a
    // conflict.
    let foreign_listener = listeners
        .iter()
        .copied()
        .find(|process_id| !belongs(process_id));
    let shared = own_listener.is_some() && foreign_listener.is_some();
    let availability = match (own_listener, foreign_listener) {
        (Some(_), Some(process_id)) => PortAvailability::Occupied {
            owner: Some(PortOwner {
                process_id,
                process_name: match known(process_id) {
                    Some(snapshot) => snapshot.name(process_id),
                    None => process_name(process_id),
                },
            }),
        },
        (Some(process_id), None) => PortAvailability::Occupied {
            owner: Some(PortOwner {
                process_id,
                process_name: None,
            }),
        },
        // Nobody listening, or only listeners the table did not tie to the project: the
        // full inspection, as before.
        (None, _) => inspect_tcp_port(port),
    };
    let listener = port_listener(
        availability,
        verified,
        project_process,
        descends_from,
        started_at,
    );
    let verified = match &listener {
        PortListener::Project(process_id) => process_id.map(|process_id| VerifiedListener {
            process_id,
            started_at: started_at(process_id),
        }),
        _ => verified,
    };
    PortCheck {
        port,
        listener,
        verified,
        shared,
    }
}

/// Whether a process needs a new port check: never while one is running for it, then every
/// [`PROCESS_START_CHECK_INTERVAL`] while it starts and every [`PROCESS_HEALTH_CHECK_INTERVAL`]
/// once it runs.
pub(super) fn port_check_due(pending: bool, starting: bool, since_last_check: Duration) -> bool {
    let interval = if starting {
        PROCESS_START_CHECK_INTERVAL
    } else {
        PROCESS_HEALTH_CHECK_INTERVAL
    };
    !pending && since_last_check >= interval
}

/// Starts [`check_project_port`] in the background; the answer wakes the interface. A process
/// has at most one check running: the next one is scheduled after this answer is read.
pub(super) fn schedule_port_check(
    running: &mut RunningProcess,
    port: Port,
    now: Instant,
    starting: bool,
    repaint: &egui::Context,
) {
    running.last_health_check = now;
    let verified = running.verified_listener;
    let project_process = running.child.id();
    let (sender, receiver) = mpsc::channel();
    running.port_check = Some(receiver);
    let repaint = repaint.clone();
    std::thread::spawn(move || {
        let check = check_project_port(port, verified, project_process);
        let wake = port_check_wakes_interface(starting, &check.listener);
        let _ = sender.send(check);
        if wake {
            repaint.request_repaint();
        }
    });
}

/// Whether a finished port check redraws the interface at once. Only when the answer can change
/// what the card shows soon: a project that is starting, or a port that is no longer the
/// project's. A running project still on its port waits for the next regular poll (at most
/// [`RUNNING_POLL_INTERVAL`]), so ten healthy sites do not add a frame per check.
pub(super) fn port_check_wakes_interface(starting: bool, listener: &PortListener) -> bool {
    starting || !matches!(listener, PortListener::Project(_))
}

pub(super) fn port_listener(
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
pub(super) fn port_owner_detail(port: Port, owner: &PortOwner) -> String {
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

/// Whether a command compiles the project before it runs, so its first start may take minutes
/// with no line in the log: `go run`, `cargo run`, `dotnet run`, Maven, Gradle, sbt... (T073).
pub(super) fn compiles_before_running(program: &str, args: &[String]) -> bool {
    let program = Path::new(program)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let first = args.first().map(String::as_str).unwrap_or_default();
    match program.as_str() {
        "go" | "cargo" | "swift" | "cabal" | "stack" | "flutter" | "dart" => first == "run",
        "dotnet" => matches!(first, "run" | "watch"),
        "zig" => first == "build",
        "mvn" | "mvnw" | "gradle" | "gradlew" | "sbt" | "mix" | "lein" | "clojure" | "clj"
        | "julia" => true,
        "java" => first.to_ascii_lowercase().ends_with(".java"),
        _ => false,
    }
}

/// Whether the wait for a starting process's port is over: a foreign listener or a silent
/// process ends it after 30 s; a command that compiles, or one that keeps writing, may use the
/// whole ceiling, counted from the click on Iniciar (T073).
pub(super) fn start_wait_is_over(
    elapsed: Duration,
    silent: Duration,
    compiles: bool,
    foreign_listener: bool,
    shared_port: bool,
) -> bool {
    // The project already listens next to another program: waiting changes nothing.
    if elapsed >= PROCESS_START_CEILING || shared_port {
        return true;
    }
    if foreign_listener {
        return elapsed >= PROCESS_START_TIMEOUT;
    }
    !compiles && silent >= PROCESS_START_TIMEOUT
}
