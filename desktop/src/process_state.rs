//! The managed processes and their ports (T025): what runs, the ports the app assigned or
//! found, port conflicts, failures, the pending request to end a port's owner and the process
//! shown in the terminal. Only processes the app started are kept here; closing the app or
//! "Parar" ends only these and their children.

use super::*;

#[derive(Default)]
pub(super) struct ManagedProcesses {
    pub processes: Vec<ProjectProcess>,
    pub running: HashMap<String, RunningProcess>,
    pub assigned_ports: HashMap<String, Port>,
    pub port_conflicts: HashMap<String, PortConflict>,
    pub failures: HashMap<String, ProcessFailure>,
    /// For a failure on a taken port: the owner's PID and the process the app started for
    /// another project that it was confirmed to belong to, checked once (T070).
    pub port_holders: HashMap<String, (u32, Option<String>)>,
    pub port_termination: Option<PortTerminationRequest>,
    /// The process whose output the terminal panel shows.
    pub terminal: Option<String>,
    /// Steps running before a process starts (compile before run, T028.02).
    pub builds: HashMap<String, super::build_steps::BuildJob>,
    /// Output of the last steps of a process whose program did not start.
    pub build_logs: HashMap<String, VecDeque<String>>,
    /// Steps finished for the start in progress: the next pass starts the program.
    pub built: HashSet<String>,
}

impl ManagedProcesses {
    /// Managed processes that would end if the app closed now.
    pub(super) fn active_runs(&self) -> Vec<ActiveRun> {
        self.processes
            .iter()
            .filter(|process| {
                matches!(
                    process.state,
                    ProcessState::Starting | ProcessState::Running
                )
            })
            .map(|process| ActiveRun {
                id: process.id.clone(),
                pid: process.process_id,
            })
            .collect()
    }

    /// The process the app started for another project that the system names as the
    /// owner of the port, directly or through a child (`cmd /C npm run dev`). Reads the
    /// process table: called once per failure, never per frame (T070).
    pub(super) fn confirmed_port_holder(
        &self,
        owner: Option<&PortOwner>,
        project_path: &Path,
    ) -> Option<&ProjectProcess> {
        let owner = owner?;
        self.processes.iter().find(|process| {
            process.project_path != project_path
                && matches!(
                    process.state,
                    ProcessState::Running | ProcessState::Starting
                )
                && process
                    .process_id
                    .is_some_and(|started| process_descends_from(owner.process_id, started))
        })
    }

    /// The project that holds the port of a failed process, as confirmed by
    /// `confirm_port_holders`, while that project still runs.
    pub(super) fn port_holder(&self, failed: &str) -> Option<&ProjectProcess> {
        let (_, holder) = self.port_holders.get(failed)?;
        let holder = holder.as_deref()?;
        self.processes.iter().find(|process| {
            process.id == holder
                && matches!(
                    process.state,
                    ProcessState::Running | ProcessState::Starting
                )
        })
    }

    /// Confirms, once per failure, which other project holds a taken port (T070).
    pub(super) fn confirm_port_holders(&mut self) {
        let pending: Vec<(String, PortOwner, PathBuf)> = self
            .failures
            .iter()
            .filter_map(|(id, failure)| match failure {
                ProcessFailure::PortTaken {
                    owner: Some(owner), ..
                } if self.port_holders.get(id).map(|(pid, _)| *pid) != Some(owner.process_id) => {
                    let process = self.processes.iter().find(|process| &process.id == id)?;
                    Some((id.clone(), owner.clone(), process.project_path.clone()))
                }
                _ => None,
            })
            .collect();
        let failures = &self.failures;
        self.port_holders.retain(|id, _| {
            matches!(
                failures.get(id),
                Some(ProcessFailure::PortTaken { owner: Some(_), .. })
            )
        });
        for (id, owner, project_path) in pending {
            let holder = self
                .confirmed_port_holder(Some(&owner), &project_path)
                .map(|holder| holder.id.clone());
            self.port_holders.insert(id, (owner.process_id, holder));
        }
    }

    pub(super) fn port_is_available(&self, port: Port) -> bool {
        !self
            .assigned_ports
            .values()
            .any(|assigned| *assigned == port)
            && matches!(inspect_tcp_port(port), PortAvailability::Available)
    }

    /// Processes a new search must not touch: running, starting, or compiling (T075).
    pub(super) fn active_ids(&self) -> HashSet<String> {
        self.running
            .iter()
            .filter(|(_, running)| !running.finished)
            .map(|(id, _)| id.clone())
            .chain(self.builds.keys().cloned())
            .collect()
    }

    /// Takes the processes of a new search without losing the active ones (T075): an active
    /// process keeps its entry (state, PID, port) and stays even when the search no longer
    /// finds it; the others come from the search, with their ports and failures forgotten.
    pub(super) fn merge_rescan(&mut self, found: Vec<ProjectProcess>) {
        let active = self.active_ids();
        let merged = merge_processes(std::mem::take(&mut self.processes), found, &active);
        self.processes = merged;
        self.assigned_ports.retain(|id, _| active.contains(id));
        self.port_conflicts.retain(|id, _| active.contains(id));
        self.failures.retain(|id, _| active.contains(id));
    }

    pub(super) fn command_running(&self, id: &str) -> bool {
        self.processes.iter().any(|process| {
            process.id == id
                && matches!(
                    process.state,
                    ProcessState::Running | ProcessState::Starting
                )
        })
    }

    /// A process the app started for this project runs or is starting. It guards
    /// "Parar o banco de dados": the server of a project that runs is never offered to stop.
    pub(super) fn project_is_running(&self, project_path: &Path) -> bool {
        !project_process_ids(&self.processes, project_path, true).is_empty()
    }
}

pub(super) struct RunningProcess {
    pub(super) child: Child,
    pub(super) output: Receiver<String>,
    pub(super) logs: VecDeque<String>,
    pub(super) urls: Vec<LocalServerUrl>,
    pub(super) finished: bool,
    pub(super) started_at: Instant,
    /// Last line the process wrote; while it writes, the start wait goes on (T073).
    pub(super) last_output_at: Instant,
    /// Whether the command compiles before running, so its first start may be long (T073).
    pub(super) compiles: bool,
    pub(super) last_health_check: Instant,
    pub(super) port_unavailable_since: Option<Instant>,
    /// Listener confirmed to be this process or one of its children.
    pub(super) verified_listener: Option<VerifiedListener>,
    /// Another program listening on the port reserved for this process.
    pub(super) foreign_listener: Option<PortOwner>,
    /// The last port check found this process (or a child) listening, and nobody else: only
    /// then the card offers "Abrir site", so it never opens another program's site.
    pub(super) port_confirmed: bool,
    pub(super) http_health: Option<HttpHealthCheckResult>,
    pub(super) http_health_receiver: Option<Receiver<HttpHealthCheckResult>>,
    pub(super) last_http_health_check: Option<Instant>,
    /// Asks the system which ports this process (or a child) listens on, for servers that
    /// do not print their address or were not started on a known port.
    pub(super) listener_probe: Option<Receiver<Vec<Port>>>,
    pub(super) last_listener_probe: Option<Instant>,
    /// Who listens on the reserved port, read away from the interface (T047).
    pub(super) port_check: Option<Receiver<PortCheck>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HttpHealthCheckResult {
    pub(super) url: String,
    pub(super) status: HttpHealthStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum HttpHealthStatus {
    Healthy {
        status_code: u16,
        response_time_ms: u128,
    },
    Attention {
        status_code: u16,
        response_time_ms: u128,
    },
    Unreachable {
        error: String,
    },
}

#[derive(Debug, Clone)]
pub(super) struct PortConflict {
    pub(super) port: Port,
    pub(super) owner: Option<PortOwner>,
}

/// Why a process failed, kept so the project card still explains it after the notification
/// is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ProcessFailure {
    FolderMissing(PathBuf),
    ProgramMissing(String),
    /// Another program holds the port, found before starting or while waiting for it.
    PortTaken {
        port: Port,
        owner: Option<PortOwner>,
    },
    NoResponse {
        port: Port,
        waited: Duration,
    },
    ClosedBeforeReady,
    PortLost(Port),
    Exited,
    SpawnFailed(String),
    WaitFailed(String),
    /// A step before the program (configure, compile) failed (T028.02).
    BuildFailed(String),
}

/// "O projeto X já está usando a porta 3000." when the port is held by a project the app
/// started (T070).
pub(super) fn port_held_sentence(port: Port, project: &str) -> String {
    format!(
        "O projeto {project} já está usando a porta {}. Este projeto não iniciou.",
        port.value()
    )
}

/// The sentence under a process row: names the project that holds the port when the app
/// started it, like the card, instead of "Outro programa" (T092).
pub(super) fn failure_sentence(failure: &ProcessFailure, holder: Option<&str>) -> String {
    match (failure, holder) {
        (ProcessFailure::PortTaken { port, .. }, Some(project)) => {
            port_held_sentence(*port, project)
        }
        _ => failure.sentence(),
    }
}

impl ProcessFailure {
    /// One sentence for the card: no PID, command or path.
    pub(super) fn sentence(&self) -> String {
        match self {
            Self::FolderMissing(_) => "A pasta do projeto não existe mais.".into(),
            Self::ProgramMissing(program) => {
                format!("O programa {program} não foi encontrado neste computador.")
            }
            Self::PortTaken { port, .. } => format!(
                "Outro programa está usando a porta {}. Este projeto não iniciou.",
                port.value()
            ),
            Self::NoResponse { port, waited } if *waited >= Duration::from_secs(120) => format!(
                "O servidor não respondeu na porta {} após {} minutos. Veja os logs para investigar.",
                port.value(),
                waited.as_secs() / 60
            ),
            Self::NoResponse { port, .. } => format!(
                "O servidor não respondeu na porta {} a tempo. Veja os logs para investigar.",
                port.value()
            ),
            Self::ClosedBeforeReady => {
                "O servidor fechou antes de ficar pronto. Veja os logs para investigar.".into()
            }
            Self::PortLost(port) => {
                format!("O servidor parou de responder na porta {}.", port.value())
            }
            Self::Exited => "O processo fechou inesperadamente.".into(),
            Self::SpawnFailed(error) if is_path_too_long(&error.to_ascii_lowercase()) => {
                PATH_TOO_LONG.into()
            }
            Self::SpawnFailed(_) => "Não foi possível iniciar o processo.".into(),
            Self::WaitFailed(_) => "Não foi possível acompanhar o processo.".into(),
            Self::BuildFailed(_) => {
                "A compilação falhou. O projeto não foi iniciado. Use Ver logs para encontrar o erro."
                    .into()
            }
        }
    }

    /// Lines for "Detalhes técnicos".
    pub(super) fn details(&self) -> Vec<String> {
        match self {
            Self::FolderMissing(path) => vec![format!("Pasta procurada: {}", display_path(path))],
            Self::ProgramMissing(program) => vec![format!("Programa procurado no PATH: {program}")],
            Self::PortTaken {
                port,
                owner: Some(owner),
            } => vec![port_owner_detail(*port, owner)],
            Self::PortTaken { port, owner: None } => vec![format!(
                "A porta {} está em uso; o sistema não informou por qual programa.",
                port.value()
            )],
            Self::NoResponse { waited, .. } => vec![format!(
                "Tempo de espera pela porta: {} segundos",
                waited.as_secs()
            )],
            Self::PortLost(_) => vec![format!(
                "Sem resposta na porta por {} segundos; o processo foi encerrado.",
                PROCESS_PORT_LOSS_GRACE.as_secs()
            )],
            Self::ClosedBeforeReady | Self::Exited => vec![],
            Self::SpawnFailed(error) | Self::WaitFailed(error) | Self::BuildFailed(error) => {
                vec![error.clone()]
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct PortTerminationRequest {
    pub(super) process_id: String,
    pub(super) conflict: PortConflict,
}

/// The processes after a new search (T075): `found` in its order, an active one keeping its
/// previous entry, then the active ones the search no longer found, by id.
pub(super) fn merge_processes(
    previous: Vec<ProjectProcess>,
    found: Vec<ProjectProcess>,
    active: &HashSet<String>,
) -> Vec<ProjectProcess> {
    let mut previous = previous
        .into_iter()
        .filter(|process| active.contains(&process.id))
        .map(|process| (process.id.clone(), process))
        .collect::<HashMap<_, _>>();
    let mut merged = found
        .into_iter()
        .map(|process| previous.remove(&process.id).unwrap_or(process))
        .collect::<Vec<_>>();
    let mut left = previous.into_values().collect::<Vec<_>>();
    left.sort_by(|a, b| a.id.cmp(&b.id));
    merged.extend(left);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(project: &str, state: ProcessState) -> ProjectProcess {
        ProjectProcess {
            id: format!("{project}::start"),
            project_name: project.into(),
            project_path: PathBuf::from(project),
            working_directory: PathBuf::from(project),
            name: "start".into(),
            program: "node".into(),
            args: vec![],
            state,
            process_id: None,
            exit_code: None,
            expected_port: None,
            port_override: None,
            prepare: vec![],
        }
    }

    #[test]
    fn a_project_runs_while_one_of_its_processes_runs_or_starts() {
        let managed = ManagedProcesses {
            processes: vec![
                process("loja-a", ProcessState::Running),
                process("loja-b", ProcessState::Starting),
                process("loja-c", ProcessState::Stopped),
                process("loja-d", ProcessState::Failed),
            ],
            ..ManagedProcesses::default()
        };
        assert!(managed.project_is_running(Path::new("loja-a")));
        assert!(managed.project_is_running(Path::new("loja-b")));
        assert!(!managed.project_is_running(Path::new("loja-c")));
        assert!(!managed.project_is_running(Path::new("loja-d")));
        assert!(!managed.project_is_running(Path::new("outro")));
    }
    #[test]
    fn the_process_row_names_the_project_that_holds_the_port() {
        // T092: the row under O que roda said "Outro programa" while the card named the project.
        let port = Port::new(3000).unwrap();
        let taken = ProcessFailure::PortTaken { port, owner: None };
        assert_eq!(
            failure_sentence(&taken, Some("loja")),
            "O projeto loja já está usando a porta 3000. Este projeto não iniciou."
        );
        assert_eq!(failure_sentence(&taken, None), taken.sentence());
        assert_eq!(
            failure_sentence(&ProcessFailure::Exited, Some("loja")),
            ProcessFailure::Exited.sentence()
        );
    }
}
