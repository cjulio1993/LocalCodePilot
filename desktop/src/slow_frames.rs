//! Registro de lentidão (T064): when the window takes half a second or more to answer, one
//! line goes to `lentidao.log`, in the app's settings folder, with how long each step took.
//!
//! Only step names, times and counts are written: never a path, project name or log line.
//! The file stays small: past 256 KB it is renamed to `lentidao.log.1`, replacing the older one.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

/// From this long, a frame (or the opening) is written down.
pub(crate) const THRESHOLD: Duration = Duration::from_millis(500);
/// Steps shorter than this are left out of the line.
const STEP_SHOWN_FROM: Duration = Duration::from_millis(20);
const FILE_NAME: &str = "lentidao.log";
const MAX_BYTES: u64 = 256 * 1024;

static LAUNCH: OnceLock<Instant> = OnceLock::new();

/// The moment the app was launched, for the time it takes to open.
pub(crate) fn mark_launch() {
    let _ = LAUNCH.set(Instant::now());
}

pub(crate) fn launch() -> Instant {
    *LAUNCH.get_or_init(Instant::now)
}

/// The time each step of one frame took, in order.
pub(crate) struct FrameClock {
    started: Instant,
    last: Instant,
    steps: Vec<(&'static str, Duration)>,
}

impl FrameClock {
    pub(crate) fn start() -> Self {
        Self::starting_at(Instant::now())
    }

    pub(crate) fn starting_at(started: Instant) -> Self {
        Self {
            started,
            last: started,
            steps: Vec::new(),
        }
    }

    /// Ends the step that started at the previous mark.
    pub(crate) fn mark(&mut self, step: &'static str) {
        let now = Instant::now();
        let took = now.saturating_duration_since(self.last);
        self.last = now;
        match self.steps.iter_mut().find(|(name, _)| *name == step) {
            Some((_, total)) => *total += took,
            None => self.steps.push((step, took)),
        }
    }

    pub(crate) fn total(&self) -> Duration {
        self.last.saturating_duration_since(self.started)
    }

    /// The line for the log, or `None` when the frame was quick.
    pub(crate) fn report(&self, what: &str) -> Option<String> {
        let total = self.total();
        if total < THRESHOLD {
            return None;
        }
        let mut steps = self
            .steps
            .iter()
            .filter(|(_, took)| *took >= STEP_SHOWN_FROM)
            .collect::<Vec<_>>();
        steps.sort_by_key(|(_, took)| std::cmp::Reverse(*took));
        let steps = steps
            .iter()
            .map(|(name, took)| format!("{name} {} ms", took.as_millis()))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "{} ms · {what} · {}",
            total.as_millis(),
            if steps.is_empty() {
                "nenhuma etapa acima de 20 ms".to_owned()
            } else {
                steps
            }
        ))
    }
}

pub(crate) fn log_path() -> Option<PathBuf> {
    crate::config::config_directory().map(|folder| folder.join(FILE_NAME))
}

/// Appends a line, with the moment, to the log. Failures are ignored: the log never gets in
/// the way of the app.
pub(crate) fn record(line: &str) {
    if let Some(path) = log_path() {
        let _ = append(&path, &format!("{} · {line}", moment(SystemTime::now())));
    }
}

fn append(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() >= MAX_BYTES) {
        let older = path.with_extension("log.1");
        let _ = fs::remove_file(&older);
        fs::rename(path, &older)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{line}")
}

/// `2026-12-23 16:40:12`, in the computer's time zone when it is known.
fn moment(at: SystemTime) -> String {
    let seconds = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(seconds as i64) else {
        return seconds.to_string();
    };
    let (moment, zone) = match time::UtcOffset::local_offset_at(utc) {
        Ok(offset) => (utc.to_offset(offset), ""),
        Err(_) => (utc, " UTC"),
    };
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}{zone}",
        moment.year(),
        u8::from(moment.month()),
        moment.day(),
        moment.hour(),
        moment.minute(),
        moment.second(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_frame_writes_nothing() {
        let started = Instant::now();
        let mut clock = FrameClock::starting_at(started);
        clock.mark("lista");
        assert!(clock.report("Projetos").is_none());
    }

    #[test]
    fn a_slow_frame_names_its_slowest_steps_first() {
        let started = Instant::now() - Duration::from_millis(900);
        let mut clock = FrameClock::starting_at(started);
        clock.last = started + Duration::from_millis(100);
        clock.steps.push(("busca", Duration::from_millis(100)));
        clock.last = started + Duration::from_millis(105);
        clock.steps.push(("containers", Duration::from_millis(5)));
        clock.mark("lista");
        let line = clock.report("página Projetos, 200 projetos").unwrap();
        assert!(line.contains("página Projetos, 200 projetos"), "{line}");
        let lista = line.find("lista").unwrap();
        let busca = line.find("busca").unwrap();
        assert!(lista < busca, "{line}");
        assert!(!line.contains("containers"), "{line}");
    }

    #[test]
    fn the_log_keeps_one_older_file_past_its_limit() {
        let folder = std::env::temp_dir().join(format!("lcp-t064-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = folder.join(FILE_NAME);
        fs::create_dir_all(&folder).unwrap();
        fs::write(&path, vec![b'x'; MAX_BYTES as usize]).unwrap();
        append(&path, "nova linha").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "nova linha\n");
        assert_eq!(
            fs::metadata(path.with_extension("log.1")).unwrap().len(),
            MAX_BYTES
        );
        let _ = fs::remove_dir_all(&folder);
    }
}
