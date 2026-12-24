//! "Ambientes de projetos" (T069, LCP-ENV-001): projects the person groups and starts in the
//! order they chose. This module is the sequence alone, without egui: what each step waits
//! for, when the next one starts, and which projects this run started (the only ones its
//! "Parar" stops). Each project still starts through the card's own action, so every
//! protection of a single start (command confirmation, database, migrations, Compose
//! conflicts) applies unchanged.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// A project that runs this long without stopping counts as started (a worker without a
/// port has nothing else to show).
pub(super) const STEADY: Duration = Duration::from_secs(5);
/// Stopped, with nothing waiting for the person, for this long after the start was asked:
/// the start did not happen (a confirmation was cancelled, or nothing could start).
pub(super) const IDLE: Duration = Duration::from_secs(6);
/// The longest one project may take, above the 10 minutes of a first compilation (T073).
pub(super) const LIMIT: Duration = Duration::from_secs(15 * 60);

/// What the card of a project says right now, read by the run on each frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Observation {
    pub found: bool,
    pub state: Observed,
    /// The site of the project answered.
    pub responding: bool,
    /// The project shows an address (a port it listens on).
    pub has_address: bool,
    /// A confirmation, a preparation or an installation of the app is open or running: the
    /// person or the app is still working on a start.
    pub busy: bool,
    /// "Iniciar" can start it (it is not missing a command or a language).
    pub startable: bool,
    /// Runs through containers ("Iniciar" of a Compose project).
    pub containers: bool,
    /// The card's sentence, used when the step fails.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Observed {
    Running,
    Starting,
    Stopped,
    Problem,
}

/// How a project was seen started, shown in "Detalhes".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Signal {
    Responding,
    Port,
    /// "Processo em execução; prontidão do serviço não verificada." (CA-5)
    ProcessOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    Waiting,
    Starting {
        asked: Instant,
        /// Last moment something was still in progress (busy or Iniciando).
        active: Instant,
        running_since: Option<Instant>,
    },
    Started(Signal),
    /// Running before this run reached it: never stopped by the environment (CA-7).
    AlreadyRunning,
    Failed(String),
    /// Went back to stopped without a problem: a confirmation was cancelled or refused, or
    /// the process ended without an error. It also stops the sequence (CA-6).
    NotStarted,
    /// Not reached: an earlier project failed.
    Skipped,
}

/// What the run asks the app to do this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Command {
    Start(PathBuf),
    StartContainers(PathBuf),
}

#[derive(Debug, Clone)]
pub(super) struct GroupRun {
    pub steps: Vec<(PathBuf, Step)>,
    /// Projects this run took from stopped to started: what "Parar" may stop.
    pub started: HashSet<PathBuf>,
}

impl GroupRun {
    pub fn new(projects: &[PathBuf]) -> Self {
        Self {
            steps: projects
                .iter()
                .map(|path| (path.clone(), Step::Waiting))
                .collect(),
            started: HashSet::new(),
        }
    }

    /// The step in progress or the next one; `None` when the run is over.
    pub fn current(&self) -> Option<usize> {
        if self.interrupted().is_some() {
            return None;
        }
        self.steps
            .iter()
            .position(|(_, step)| matches!(step, Step::Waiting | Step::Starting { .. }))
    }

    pub fn finished(&self) -> bool {
        self.current().is_none()
    }

    /// The project that stopped the sequence and why.
    pub fn failed(&self) -> Option<(&Path, &str)> {
        self.steps.iter().find_map(|(path, step)| match step {
            Step::Failed(reason) => Some((path.as_path(), reason.as_str())),
            _ => None,
        })
    }

    /// The project that did not start without a problem (see [`Step::NotStarted`]).
    pub fn not_started(&self) -> Option<&Path> {
        self.steps
            .iter()
            .find_map(|(path, step)| matches!(step, Step::NotStarted).then_some(path.as_path()))
    }

    /// The project that stopped the sequence, failed or not started.
    pub fn interrupted(&self) -> Option<&Path> {
        self.failed().map(|(path, _)| path).or(self.not_started())
    }

    /// Advances the current step with what its card says now.
    pub fn advance(&mut self, now: Instant, seen: &Observation) -> Option<Command> {
        let index = self.current()?;
        let path = self.steps[index].0.clone();
        let step = &mut self.steps[index].1;
        let mut command = None;
        let next = match step.clone() {
            Step::Waiting if !seen.found => Some(Step::Failed(
                "O projeto não está mais nas pastas de busca.".to_owned(),
            )),
            Step::Waiting if seen.state == Observed::Running => Some(Step::AlreadyRunning),
            Step::Waiting if !seen.startable => {
                Some(Step::Failed(seen.reason.clone().unwrap_or_else(|| {
                    "Este projeto não pode ser iniciado.".to_owned()
                })))
            }
            Step::Waiting => {
                command = Some(if seen.containers {
                    Command::StartContainers(path.clone())
                } else {
                    Command::Start(path.clone())
                });
                Some(Step::Starting {
                    asked: now,
                    active: now,
                    running_since: None,
                })
            }
            Step::Starting {
                asked,
                mut active,
                mut running_since,
            } => {
                if seen.busy || seen.state == Observed::Starting {
                    active = now;
                }
                match seen.state {
                    Observed::Problem => {
                        Some(Step::Failed(seen.reason.clone().unwrap_or_else(|| {
                            "O projeto ficou com problema ao iniciar.".to_owned()
                        })))
                    }
                    Observed::Running => {
                        let since = *running_since.get_or_insert(now);
                        let signal = if seen.responding {
                            Signal::Responding
                        } else if seen.has_address {
                            Signal::Port
                        } else {
                            Signal::ProcessOnly
                        };
                        if seen.responding || now.duration_since(since) >= STEADY {
                            self.started.insert(path.clone());
                            Some(Step::Started(signal))
                        } else {
                            Some(Step::Starting {
                                asked,
                                active,
                                running_since,
                            })
                        }
                    }
                    Observed::Starting | Observed::Stopped => {
                        running_since = None;
                        if now.duration_since(asked) >= LIMIT {
                            Some(Step::Failed(
                                "O projeto demorou demais para iniciar.".to_owned(),
                            ))
                        } else if seen.state == Observed::Stopped
                            && !seen.busy
                            && now.duration_since(active) >= IDLE
                        {
                            Some(Step::NotStarted)
                        } else {
                            Some(Step::Starting {
                                asked,
                                active,
                                running_since,
                            })
                        }
                    }
                }
            }
            _ => None,
        };
        if let Some(next) = next {
            *step = next;
        }
        if self.interrupted().is_some() {
            for (_, step) in &mut self.steps {
                if matches!(step, Step::Waiting) {
                    *step = Step::Skipped;
                }
            }
        }
        command
    }

    /// The text of the environment's card while it starts: "Iniciando loja (2 de 3)."
    pub fn progress(&self, name_of: impl Fn(&Path) -> String) -> Option<String> {
        let index = self.current()?;
        Some(format!(
            "Iniciando {} ({} de {}).",
            name_of(&self.steps[index].0),
            index + 1,
            self.steps.len()
        ))
    }
}

/// The overall state of an environment that is not starting, from its projects' states.
pub(super) fn overall(states: &[Observed]) -> Observed {
    if states.contains(&Observed::Problem) {
        Observed::Problem
    } else if states.contains(&Observed::Starting) {
        Observed::Starting
    } else if states.contains(&Observed::Running) {
        // Some running counts as Rodando; the card says how many ("2 de 3 projetos rodando.").
        Observed::Running
    } else {
        Observed::Stopped
    }
}

/// A name that is not empty and not used by another environment (case ignored).
pub(super) fn valid_name<'a>(
    name: &str,
    others: impl IntoIterator<Item = &'a str>,
) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Dê um nome ao ambiente.");
    }
    if others
        .into_iter()
        .any(|other| other.trim().eq_ignore_ascii_case(name))
    {
        return Err("Já existe um ambiente com este nome.");
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(state: Observed) -> Observation {
        Observation {
            found: true,
            state,
            responding: false,
            has_address: false,
            busy: false,
            startable: true,
            containers: false,
            reason: None,
        }
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn starts_in_order_and_waits_for_each_project() {
        let t0 = Instant::now();
        let mut run = GroupRun::new(&paths(&["api", "web"]));
        assert_eq!(
            run.advance(t0, &seen(Observed::Stopped)),
            Some(Command::Start("api".into()))
        );
        // Still confirming: nothing else starts.
        let busy = Observation {
            busy: true,
            ..seen(Observed::Stopped)
        };
        assert_eq!(run.advance(t0 + Duration::from_secs(30), &busy), None);
        assert_eq!(run.current(), Some(0));
        // Running with its site answering: the next one starts.
        let answering = Observation {
            responding: true,
            has_address: true,
            ..seen(Observed::Running)
        };
        assert_eq!(run.advance(t0 + Duration::from_secs(31), &answering), None);
        assert_eq!(run.steps[0].1, Step::Started(Signal::Responding));
        let compose = Observation {
            containers: true,
            ..seen(Observed::Stopped)
        };
        assert_eq!(
            run.advance(t0 + Duration::from_secs(32), &compose),
            Some(Command::StartContainers("web".into()))
        );
        assert!(run.started.contains(Path::new("api")));
        assert_eq!(
            run.progress(|path| path.display().to_string()).as_deref(),
            Some("Iniciando web (2 de 2).")
        );
    }

    #[test]
    fn a_worker_without_a_port_counts_after_running_steadily() {
        let t0 = Instant::now();
        let mut run = GroupRun::new(&paths(&["worker"]));
        run.advance(t0, &seen(Observed::Stopped));
        run.advance(t0 + Duration::from_secs(1), &seen(Observed::Running));
        assert_eq!(run.current(), Some(0));
        run.advance(t0 + Duration::from_secs(7), &seen(Observed::Running));
        assert_eq!(run.steps[0].1, Step::Started(Signal::ProcessOnly));
        assert!(run.finished());
        assert!(run.failed().is_none());
    }

    #[test]
    fn a_failure_stops_the_sequence_and_names_the_project() {
        let t0 = Instant::now();
        let mut run = GroupRun::new(&paths(&["api", "web", "admin"]));
        run.advance(t0, &seen(Observed::Stopped));
        let problem = Observation {
            reason: Some("A porta 8000 já está em uso.".into()),
            ..seen(Observed::Problem)
        };
        assert_eq!(run.advance(t0 + Duration::from_secs(2), &problem), None);
        assert_eq!(
            run.failed(),
            Some((Path::new("api"), "A porta 8000 já está em uso."))
        );
        assert_eq!(run.steps[1].1, Step::Skipped);
        assert_eq!(run.steps[2].1, Step::Skipped);
        assert!(run.finished());
        assert!(run.started.is_empty());
    }

    #[test]
    fn a_cancelled_confirmation_stops_the_sequence_after_a_quiet_moment() {
        let t0 = Instant::now();
        let mut run = GroupRun::new(&paths(&["api", "web"]));
        run.advance(t0, &seen(Observed::Stopped));
        let busy = Observation {
            busy: true,
            ..seen(Observed::Stopped)
        };
        run.advance(t0 + Duration::from_secs(20), &busy);
        // Cancelled at 20 s: quiet, but not for long enough yet.
        run.advance(t0 + Duration::from_secs(24), &seen(Observed::Stopped));
        assert_eq!(run.current(), Some(0));
        run.advance(t0 + Duration::from_secs(27), &seen(Observed::Stopped));
        // Not a failure: nothing went wrong, the person chose not to start it.
        assert!(run.failed().is_none());
        assert_eq!(run.not_started(), Some(Path::new("api")));
        assert_eq!(run.interrupted(), Some(Path::new("api")));
        assert!(run.finished());
        assert_eq!(run.steps[1].1, Step::Skipped);
    }

    #[test]
    fn a_project_already_running_is_kept_out_of_what_stop_stops() {
        let t0 = Instant::now();
        let mut run = GroupRun::new(&paths(&["db", "api"]));
        assert_eq!(run.advance(t0, &seen(Observed::Running)), None);
        assert_eq!(run.steps[0].1, Step::AlreadyRunning);
        assert_eq!(
            run.advance(t0, &seen(Observed::Stopped)),
            Some(Command::Start("api".into()))
        );
        run.advance(t0 + Duration::from_secs(6), &seen(Observed::Running));
        run.advance(t0 + Duration::from_secs(12), &seen(Observed::Running));
        assert!(run.finished());
        assert!(!run.started.contains(Path::new("db")));
        assert!(run.started.contains(Path::new("api")));
    }

    #[test]
    fn a_project_that_cannot_start_or_left_the_folders_fails_without_running() {
        let t0 = Instant::now();
        let mut run = GroupRun::new(&paths(&["sem-comando"]));
        let no_command = Observation {
            startable: false,
            reason: Some("Defina o comando de início.".into()),
            ..seen(Observed::Stopped)
        };
        assert_eq!(run.advance(t0, &no_command), None);
        assert_eq!(
            run.failed(),
            Some((Path::new("sem-comando"), "Defina o comando de início."))
        );
        let mut run = GroupRun::new(&paths(&["sumiu"]));
        let gone = Observation {
            found: false,
            ..seen(Observed::Stopped)
        };
        run.advance(t0, &gone);
        assert!(run.failed().is_some());
    }

    #[test]
    fn a_stuck_start_gives_up_after_the_limit() {
        let t0 = Instant::now();
        let mut run = GroupRun::new(&paths(&["lento"]));
        run.advance(t0, &seen(Observed::Stopped));
        run.advance(t0 + Duration::from_secs(60), &seen(Observed::Starting));
        assert!(run.failed().is_none());
        run.advance(t0 + LIMIT, &seen(Observed::Starting));
        assert_eq!(
            run.failed().map(|(_, reason)| reason),
            Some("O projeto demorou demais para iniciar.")
        );
    }

    #[test]
    fn the_overall_state_uses_the_four_words() {
        assert_eq!(overall(&[]), Observed::Stopped);
        assert_eq!(
            overall(&[Observed::Running, Observed::Running]),
            Observed::Running
        );
        assert_eq!(
            overall(&[Observed::Running, Observed::Stopped]),
            Observed::Running
        );
        assert_eq!(
            overall(&[Observed::Running, Observed::Problem]),
            Observed::Problem
        );
        assert_eq!(
            overall(&[Observed::Stopped, Observed::Starting]),
            Observed::Starting
        );
    }

    #[test]
    fn names_are_required_and_unique() {
        assert_eq!(valid_name("  Loja ", ["Blog"]), Ok("Loja".to_owned()));
        assert!(valid_name("   ", []).is_err());
        assert!(valid_name("loja", ["Loja"]).is_err());
    }
}
