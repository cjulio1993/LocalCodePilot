//! Opt-in usage statistics, phase 1 (T043).
//!
//! Nothing here runs unless two things hold: the build has a collection endpoint
//! (`LOCALCODEPILOT_TELEMETRY_ENDPOINT` at compile time; release builds have none) and the
//! person turned the option on. Without an endpoint the option is not even shown, and no
//! event is created. With both, a small fixed set of events (no project names, paths,
//! commands, logs or error messages) waits in a bounded in-memory queue and is sent in a
//! batch at most every few minutes, on a short-lived thread, with a timeout and a bounded
//! number of attempts. Turning it off clears the queue at once.
//!
//! The installation is identified by a random UUID created only when the option is turned
//! on (never derived from hardware or personal data). A second random secret, kept in the
//! app's credential store, will let this installation ask the collection service to delete
//! its own data (phase 2) without any administrative credential in the app.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ring::rand::SecureRandom;
use serde::{Deserialize, Serialize};

/// Version of the event contract shared with the collection service.
pub const SCHEMA_VERSION: u32 = 1;
const SETTINGS_FILE: &str = "telemetria.json";
/// Credential store entry of the deletion secret.
const SECRET_TARGET: &str = "LocalCodePilot/telemetria";
/// Events kept while waiting to be sent; the oldest are dropped first.
const MAX_QUEUE: usize = 100;
/// Events per request, and the request body limit.
const MAX_BATCH: usize = 50;
const MAX_BATCH_BYTES: usize = 16 * 1024;
/// The first batch waits a little after the app opens, then at most one per interval.
const FIRST_SEND_DELAY: Duration = Duration::from_secs(30);
const SEND_INTERVAL: Duration = Duration::from_secs(5 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Attempts per batch; after the last failure the batch is dropped.
const MAX_ATTEMPTS: u32 = 3;

/// The collection endpoint this build was made with, if any.
pub fn build_endpoint() -> Option<String> {
    option_env!("LOCALCODEPILOT_TELEMETRY_ENDPOINT")
        .map(str::trim)
        .filter(|endpoint| !endpoint.is_empty())
        .map(str::to_owned)
}

/// What a project action ended with. No other value is ever sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failure,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
        }
    }
}

/// Category of an update failure, from a closed list; never the error message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateFailureCategory {
    NoConnection,
    InvalidResponse,
    Download,
    Verification,
    Local,
    Installer,
}

impl UpdateFailureCategory {
    fn as_str(self) -> &'static str {
        match self {
            Self::NoConnection => "no_connection",
            Self::InvalidResponse => "invalid_response",
            Self::Download => "download",
            Self::Verification => "verification",
            Self::Local => "local",
            Self::Installer => "installer",
        }
    }
}

/// The events of phase 1 (catalogue approved by the founder on 2026-12-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    AppStarted,
    AppUpdated,
    UpdateFailed(UpdateFailureCategory),
    ProjectStarted(Outcome),
    ProjectStopped,
}

impl Event {
    fn name(self) -> &'static str {
        match self {
            Self::AppStarted => "app_started",
            Self::AppUpdated => "app_updated",
            Self::UpdateFailed(_) => "update_failed",
            Self::ProjectStarted(_) => "project_started",
            Self::ProjectStopped => "project_stopped",
        }
    }
}

/// One event as the collection service receives it (contract v1). Every field is either
/// generated here or comes from a closed list: there is no free text.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Record {
    pub schema_version: u32,
    pub event_id: String,
    pub installation_id: String,
    pub event: &'static str,
    pub app_version: &'static str,
    pub os: &'static str,
    /// Seconds since the Unix epoch, by this computer's clock (the service also keeps the
    /// time it received the event).
    pub timestamp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<&'static str>,
}

/// The request body: a batch of records.
#[derive(Debug, Serialize)]
struct Batch<'a> {
    schema_version: u32,
    events: &'a [Record],
}

fn current_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// A random version 4 UUID from the operating system's secure random source.
pub fn random_uuid(random: &dyn SecureRandom) -> Result<String, String> {
    let mut bytes = [0u8; 16];
    random
        .fill(&mut bytes)
        .map_err(|_| "o gerador aleatório do sistema falhou".to_owned())?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

fn random_secret(random: &dyn SecureRandom) -> Result<String, String> {
    let mut bytes = [0u8; 32];
    random
        .fill(&mut bytes)
        .map_err(|_| "o gerador aleatório do sistema falhou".to_owned())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Where the deletion secret lives. The app uses its credential store; tests use memory.
pub trait SecretStore {
    fn replace(&mut self, secret: &str) -> Result<(), String>;
}

/// The app's credential store (Windows Credential Manager; a user-only file elsewhere).
pub struct CredentialStore;

impl SecretStore for CredentialStore {
    fn replace(&mut self, secret: &str) -> Result<(), String> {
        localcodepilot_platform::credentials::delete(SECRET_TARGET)?;
        localcodepilot_platform::credentials::save_new(SECRET_TARGET, "telemetria", secret)
    }
}

/// What is saved in `telemetria.json`. A missing file means "off": the option is never on
/// by default, after an update or for an older configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub schema_version: u32,
    pub enabled: bool,
    pub installation_id: Option<String>,
    /// The app version last reported, to tell an update apart from a new start.
    pub last_reported_version: Option<String>,
}

fn settings_path(config_directory: &Path) -> PathBuf {
    config_directory.join(SETTINGS_FILE)
}

fn load_settings(config_directory: &Path) -> Settings {
    std::fs::read(settings_path(config_directory))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_settings(config_directory: &Path, settings: &Settings) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(|error| error.to_string())?;
    crate::storage::write(&settings_path(config_directory), &bytes, |current| {
        serde_json::from_slice::<serde_json::Value>(current).is_ok()
    })
    .map_err(|error| error.to_string())
}

/// Result of one request, tagged with the generation it was made in.
struct InFlight {
    generation: u64,
    batch: Vec<Record>,
    receiver: Receiver<Result<(), String>>,
}

/// The state of usage statistics for this run of the app.
pub struct Telemetry {
    endpoint: Option<String>,
    config_directory: Option<PathBuf>,
    settings: Settings,
    secrets: Box<dyn SecretStore>,
    queue: VecDeque<Record>,
    /// Bumped when the option is turned off or the identifier is reset: results of
    /// requests made before are ignored and their events never come back.
    generation: u64,
    in_flight: Option<InFlight>,
    attempts: u32,
    next_send: Instant,
    timeout: Duration,
    interval: Duration,
}

impl Telemetry {
    /// Telemetry of the app: the build endpoint, the configuration folder and the
    /// credential store.
    pub fn for_app(config_directory: Option<PathBuf>) -> Self {
        Self::new(
            build_endpoint(),
            config_directory,
            Box::new(CredentialStore),
            Instant::now(),
        )
    }

    pub fn new(
        endpoint: Option<String>,
        config_directory: Option<PathBuf>,
        secrets: Box<dyn SecretStore>,
        now: Instant,
    ) -> Self {
        let settings = config_directory
            .as_deref()
            .map(load_settings)
            .unwrap_or_default();
        Self {
            endpoint,
            config_directory,
            settings,
            secrets,
            queue: VecDeque::new(),
            generation: 0,
            in_flight: None,
            attempts: 0,
            next_send: now + FIRST_SEND_DELAY,
            timeout: REQUEST_TIMEOUT,
            interval: SEND_INTERVAL,
        }
    }

    /// Shorter timeouts and intervals for tests.
    #[cfg(test)]
    fn with_timing(mut self, timeout: Duration, interval: Duration, now: Instant) -> Self {
        self.timeout = timeout;
        self.interval = interval;
        self.next_send = now;
        self
    }

    /// Whether the option can be offered at all: only with a collection endpoint.
    pub fn available(&self) -> bool {
        self.endpoint.is_some()
    }

    /// Whether events are being recorded.
    pub fn enabled(&self) -> bool {
        self.available() && self.settings.enabled && self.settings.installation_id.is_some()
    }

    pub fn installation_id(&self) -> Option<&str> {
        self.settings.installation_id.as_deref()
    }

    #[cfg(test)]
    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    /// Turns the option on: creates the identifier and the deletion secret the first time.
    pub fn enable(&mut self, random: &dyn SecureRandom) -> Result<(), String> {
        if !self.available() {
            return Err("esta versão não tem um serviço de coleta".into());
        }
        let mut settings = self.settings.clone();
        if settings.installation_id.is_none() {
            let id = random_uuid(random)?;
            self.secrets.replace(&random_secret(random)?)?;
            settings.installation_id = Some(id);
        }
        settings.schema_version = SCHEMA_VERSION;
        settings.enabled = true;
        settings.last_reported_version = Some(env!("CARGO_PKG_VERSION").to_owned());
        self.persist(settings)
    }

    /// Turns the option off at once: no new events, the queue is dropped, and a request
    /// already on its way is ignored when it returns.
    pub fn disable(&mut self) -> Result<(), String> {
        self.queue.clear();
        self.generation += 1;
        self.attempts = 0;
        let mut settings = self.settings.clone();
        settings.enabled = false;
        self.persist(settings)
    }

    /// A new identifier and secret for this installation; events of the old one are dropped.
    pub fn reset_identifier(&mut self, random: &dyn SecureRandom) -> Result<(), String> {
        self.queue.clear();
        self.generation += 1;
        self.attempts = 0;
        let mut settings = self.settings.clone();
        settings.installation_id = Some(random_uuid(random)?);
        self.secrets.replace(&random_secret(random)?)?;
        self.persist(settings)
    }

    fn persist(&mut self, settings: Settings) -> Result<(), String> {
        if let Some(directory) = &self.config_directory {
            save_settings(directory, &settings)?;
        }
        self.settings = settings;
        Ok(())
    }

    /// Records the start of the app, and an update when the version changed since the last
    /// report. Call once per run.
    pub fn record_start(&mut self, random: &dyn SecureRandom) {
        if !self.enabled() {
            return;
        }
        let version = env!("CARGO_PKG_VERSION");
        if let Some(previous) = self.settings.last_reported_version.clone()
            && previous != version
        {
            self.record(Event::AppUpdated, random);
        }
        if self.settings.last_reported_version.as_deref() != Some(version) {
            let mut settings = self.settings.clone();
            settings.last_reported_version = Some(version.to_owned());
            let _ = self.persist(settings);
        }
        self.record(Event::AppStarted, random);
    }

    /// Queues an event when the option is on; otherwise does nothing.
    pub fn record(&mut self, event: Event, random: &dyn SecureRandom) {
        if !self.enabled() {
            return;
        }
        let (Some(installation_id), Ok(event_id)) =
            (self.settings.installation_id.clone(), random_uuid(random))
        else {
            return;
        };
        // A clock that cannot give a plausible time makes no event, instead of a wrong one.
        let Some(timestamp) = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|elapsed| elapsed.as_secs())
            .filter(|seconds| *seconds >= EARLIEST_TIMESTAMP)
        else {
            return;
        };
        let (result, category) = match event {
            Event::ProjectStarted(outcome) => (Some(outcome.as_str()), None),
            Event::UpdateFailed(category) => (None, Some(category.as_str())),
            _ => (None, None),
        };
        if self.queue.len() >= MAX_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(Record {
            schema_version: SCHEMA_VERSION,
            event_id,
            installation_id,
            event: event.name(),
            app_version: env!("CARGO_PKG_VERSION"),
            os: current_os(),
            timestamp,
            result,
            category,
        });
    }

    /// Called from the app's frame loop: collects a finished request and, when it is time,
    /// starts the next one. Never blocks.
    pub fn tick(&mut self, now: Instant) {
        if let Some(in_flight) = &self.in_flight {
            match in_flight.receiver.try_recv() {
                Err(TryRecvError::Empty) => return,
                result => {
                    let in_flight = self.in_flight.take().expect("checked above");
                    let ok = matches!(result, Ok(Ok(())));
                    if in_flight.generation == self.generation && !ok {
                        self.attempts += 1;
                        if self.attempts < MAX_ATTEMPTS {
                            for record in in_flight.batch.into_iter().rev() {
                                self.queue.push_front(record);
                            }
                            while self.queue.len() > MAX_QUEUE {
                                self.queue.pop_back();
                            }
                            self.next_send = now + self.interval * 2u32.pow(self.attempts);
                            return;
                        }
                    }
                    self.attempts = 0;
                    self.next_send = now + self.interval;
                }
            }
        }
        if !self.enabled() || self.queue.is_empty() || now < self.next_send {
            return;
        }
        let Some(endpoint) = self.endpoint.clone() else {
            return;
        };
        let batch = self.take_batch();
        let Ok(body) = serde_json::to_vec(&Batch {
            schema_version: SCHEMA_VERSION,
            events: &batch,
        }) else {
            return;
        };
        // Defense in depth: what leaves the computer must pass the contract check; a batch
        // that does not is dropped, never sent.
        let now_seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        if validate_batch(&body, now_seconds).is_err() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let timeout = self.timeout;
        thread::spawn(move || {
            let _ = sender.send(send(&endpoint, &body, timeout));
        });
        self.in_flight = Some(InFlight {
            generation: self.generation,
            batch,
            receiver,
        });
    }

    /// The oldest events that fit in one request.
    fn take_batch(&mut self) -> Vec<Record> {
        let mut batch = Vec::new();
        let mut size = 64;
        while let Some(record) = self.queue.front() {
            let record_size =
                serde_json::to_vec(record).map_or(MAX_BATCH_BYTES, |bytes| bytes.len());
            if batch.len() == MAX_BATCH
                || (!batch.is_empty() && size + record_size > MAX_BATCH_BYTES)
            {
                break;
            }
            size += record_size + 1;
            batch.push(self.queue.pop_front().expect("front exists"));
        }
        batch
    }
}

/// Earliest plausible event time (2026-01-01T00:00:00Z); anything before is a wrong clock.
const EARLIEST_TIMESTAMP: u64 = 1_767_225_600;
/// Latest plausible event time, relative to now: a clock ahead by more than a day is wrong.
const MAX_CLOCK_AHEAD: u64 = 24 * 60 * 60;
const EVENTS: [&str; 5] = [
    "app_started",
    "app_updated",
    "update_failed",
    "project_started",
    "project_stopped",
];
const RECORD_FIELDS: [&str; 9] = [
    "schema_version",
    "event_id",
    "installation_id",
    "event",
    "app_version",
    "os",
    "timestamp",
    "result",
    "category",
];

fn is_uuid_v4(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.len() == 36
        && [8, 13, 18, 23].iter().all(|&index| bytes[index] == b'-')
        && value.chars().enumerate().all(|(index, character)| {
            [8, 13, 18, 23].contains(&index)
                || character.is_ascii_hexdigit() && !character.is_ascii_uppercase()
        })
        && bytes[14] == b'4'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

/// The contract check of a request body (v1): only the known fields, events and values,
/// identifiers in UUID form, a plausible time and the size limits. The collection service
/// applies the same rules (phase 2); the app checks before sending.
pub fn validate_batch(body: &[u8], now_seconds: u64) -> Result<(), String> {
    if body.len() > MAX_BATCH_BYTES {
        return Err("lote maior que o limite".into());
    }
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "o lote não é JSON".to_owned())?;
    let object = value.as_object().ok_or("o lote não é um objeto")?;
    if object
        .keys()
        .any(|key| key != "schema_version" && key != "events")
    {
        return Err("campo desconhecido no lote".into());
    }
    if object
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(u64::from(SCHEMA_VERSION))
    {
        return Err("versão do contrato diferente".into());
    }
    let events = object
        .get("events")
        .and_then(serde_json::Value::as_array)
        .ok_or("o lote não tem eventos")?;
    if events.is_empty() || events.len() > MAX_BATCH {
        return Err("quantidade de eventos fora do limite".into());
    }
    for event in events {
        let record = event.as_object().ok_or("evento não é um objeto")?;
        if let Some(key) = record
            .keys()
            .find(|key| !RECORD_FIELDS.contains(&key.as_str()))
        {
            return Err(format!("campo não permitido: {key}"));
        }
        let text = |name: &str| record.get(name).and_then(serde_json::Value::as_str);
        if record
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
            != Some(u64::from(SCHEMA_VERSION))
        {
            return Err("versão do contrato diferente no evento".into());
        }
        if !text("event_id").is_some_and(is_uuid_v4)
            || !text("installation_id").is_some_and(is_uuid_v4)
        {
            return Err("identificador fora do formato UUID".into());
        }
        let name = text("event").ok_or("evento sem nome")?;
        if !EVENTS.contains(&name) {
            return Err(format!("evento desconhecido: {name}"));
        }
        if !text("os").is_some_and(|os| matches!(os, "windows" | "macos" | "linux")) {
            return Err("sistema operacional fora da lista".into());
        }
        let version = text("app_version").ok_or("evento sem versão")?;
        if version.is_empty() || version.len() > 32 || semver::Version::parse(version).is_err() {
            return Err("versão do app inválida".into());
        }
        let timestamp = record
            .get("timestamp")
            .and_then(serde_json::Value::as_u64)
            .ok_or("evento sem horário")?;
        if timestamp < EARLIEST_TIMESTAMP || timestamp > now_seconds.saturating_add(MAX_CLOCK_AHEAD)
        {
            return Err("horário implausível".into());
        }
        let result = text("result");
        let category = text("category");
        match name {
            "project_started"
                if !result.is_some_and(|value| matches!(value, "success" | "failure")) =>
            {
                return Err("project_started precisa de result success ou failure".into());
            }
            "update_failed"
                if !category.is_some_and(|value| {
                    matches!(
                        value,
                        "no_connection"
                            | "invalid_response"
                            | "download"
                            | "verification"
                            | "local"
                            | "installer"
                    )
                }) =>
            {
                return Err("update_failed precisa de uma categoria da lista".into());
            }
            _ => {}
        }
        if (result.is_some() && name != "project_started")
            || (category.is_some() && name != "update_failed")
        {
            return Err("propriedade não permitida para este evento".into());
        }
    }
    Ok(())
}

/// One POST of a batch. Any answer other than 2xx, a timeout or no connection is a failure.
fn send(endpoint: &str, body: &[u8], timeout: Duration) -> Result<(), String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(true)
        .build();
    let agent: ureq::Agent = config.into();
    agent
        .post(endpoint)
        .header("Content-Type", "application/json")
        .send(body)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use std::{
        cell::RefCell,
        io::{Read, Write},
        net::TcpListener,
        rc::Rc,
        sync::{Arc, Mutex},
    };

    #[derive(Clone, Default)]
    struct MemorySecrets(Rc<RefCell<Option<String>>>);

    impl SecretStore for MemorySecrets {
        fn replace(&mut self, secret: &str) -> Result<(), String> {
            *self.0.borrow_mut() = Some(secret.to_owned());
            Ok(())
        }
    }

    fn folder(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "lcp-telemetry-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn telemetry(endpoint: Option<&str>, folder: &Path, secrets: &MemorySecrets) -> Telemetry {
        let now = Instant::now();
        Telemetry::new(
            endpoint.map(str::to_owned),
            Some(folder.to_owned()),
            Box::new(secrets.clone()),
            now,
        )
        .with_timing(Duration::from_millis(400), Duration::from_millis(50), now)
    }

    /// A local receiver: counts requests and keeps their bodies. `status` 0 never answers.
    fn receiver(status: u16) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/eventos", listener.local_addr().unwrap());
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let seen = bodies.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                // Reads the headers, then the body announced by Content-Length.
                let mut request = Vec::new();
                let mut chunk = [0u8; 8192];
                while let Ok(read) = stream.read(&mut chunk) {
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text[..end]
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        if request.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&request).into_owned());
                if status == 0 {
                    thread::sleep(Duration::from_secs(2));
                    continue;
                }
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                );
            }
        });
        (address, bodies)
    }

    /// Runs the frame loop until no request is in flight (or a limit).
    fn settle(telemetry: &mut Telemetry) {
        for _ in 0..200 {
            telemetry.tick(Instant::now());
            if telemetry.in_flight.is_none()
                && (telemetry.queue.is_empty() || telemetry.attempts > 0)
            {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn it_is_off_by_default_and_nothing_exists_before_consent() {
        let dir = folder("default");
        let secrets = MemorySecrets::default();
        let (endpoint, bodies) = receiver(204);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        let random = SystemRandom::new();

        telemetry.record_start(&random);
        telemetry.record(Event::ProjectStarted(Outcome::Success), &random);
        settle(&mut telemetry);

        assert!(!telemetry.enabled());
        assert!(telemetry.installation_id().is_none());
        assert_eq!(telemetry.pending(), 0);
        assert!(secrets.0.borrow().is_none());
        assert!(!dir.join(SETTINGS_FILE).exists());
        assert!(bodies.lock().unwrap().is_empty());
    }

    #[test]
    fn without_an_endpoint_it_cannot_be_offered_or_turned_on() {
        let dir = folder("no-endpoint");
        let secrets = MemorySecrets::default();
        let mut telemetry = telemetry(None, &dir, &secrets);
        let random = SystemRandom::new();
        assert!(!telemetry.available());
        assert!(telemetry.enable(&random).is_err());
        telemetry.record_start(&random);
        assert_eq!(telemetry.pending(), 0);
        assert!(telemetry.installation_id().is_none());
    }

    #[test]
    fn turning_it_on_creates_a_random_identifier_that_survives_a_restart() {
        let dir = folder("enable");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, _) = receiver(204);
        let mut first = telemetry(Some(&endpoint), &dir, &secrets);
        first.enable(&random).unwrap();
        let id = first.installation_id().unwrap().to_owned();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4", "version 4 UUID");
        assert!(
            matches!(&id[19..20], "8" | "9" | "a" | "b"),
            "RFC 4122 variant"
        );
        assert_eq!(secrets.0.borrow().as_ref().map(String::len), Some(64));

        let again = telemetry(Some(&endpoint), &dir, &secrets);
        assert!(again.enabled());
        assert_eq!(again.installation_id(), Some(id.as_str()));

        let other = telemetry(
            Some(&endpoint),
            &folder("enable-other"),
            &MemorySecrets::default(),
        );
        assert!(other.installation_id().is_none());
        let mut other = other;
        other.enable(&random).unwrap();
        assert_ne!(other.installation_id(), Some(id.as_str()));
    }

    #[test]
    fn events_carry_only_the_contract_fields() {
        let dir = folder("contract");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, bodies) = receiver(204);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        telemetry.enable(&random).unwrap();
        telemetry.record_start(&random);
        telemetry.record(Event::ProjectStarted(Outcome::Failure), &random);
        telemetry.record(
            Event::UpdateFailed(UpdateFailureCategory::Verification),
            &random,
        );
        telemetry.record(Event::ProjectStopped, &random);
        settle(&mut telemetry);

        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 1, "one batch");
        let body = bodies[0].split("\r\n\r\n").nth(1).unwrap();
        let batch: serde_json::Value = serde_json::from_str(body).unwrap();
        let events = batch["events"].as_array().unwrap();
        assert_eq!(
            events
                .iter()
                .map(|event| event["event"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "app_started",
                "project_started",
                "update_failed",
                "project_stopped"
            ]
        );
        let allowed = [
            "schema_version",
            "event_id",
            "installation_id",
            "event",
            "app_version",
            "os",
            "timestamp",
            "result",
            "category",
        ];
        for event in events {
            for key in event.as_object().unwrap().keys() {
                assert!(allowed.contains(&key.as_str()), "unexpected field {key}");
            }
        }
        assert_eq!(events[1]["result"], "failure");
        assert_eq!(events[2]["category"], "verification");
        assert_ne!(events[0]["event_id"], events[1]["event_id"]);
        let user = std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_default();
        let dir_text = dir.to_string_lossy().replace('\\', "\\\\");
        assert!(!body.contains(&*dir_text));
        if user.len() > 2 {
            assert!(
                !body.contains(&user),
                "the user name never leaves the computer"
            );
        }
    }

    #[test]
    fn the_contract_check_accepts_what_the_app_makes_and_rejects_everything_else() {
        let dir = folder("contract-check");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, _) = receiver(204);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        telemetry.enable(&random).unwrap();
        telemetry.record(Event::AppStarted, &random);
        telemetry.record(Event::ProjectStarted(Outcome::Success), &random);
        telemetry.record(
            Event::UpdateFailed(UpdateFailureCategory::Download),
            &random,
        );
        let batch = telemetry.take_batch();
        let body = serde_json::to_vec(&Batch {
            schema_version: SCHEMA_VERSION,
            events: &batch,
        })
        .unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(validate_batch(&body, now), Ok(()));

        let valid: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let broken = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut value = valid.clone();
            change(&mut value);
            validate_batch(&serde_json::to_vec(&value).unwrap(), now)
        };
        type Change = Box<dyn Fn(&mut serde_json::Value)>;
        let cases: Vec<(&str, Change)> = vec![
            (
                "unknown field (a path)",
                Box::new(|v| v["events"][0]["path"] = "C:\\projetos\\loja".into()),
            ),
            (
                "unknown top-level field",
                Box::new(|v| v["user"] = "ana".into()),
            ),
            (
                "unknown event",
                Box::new(|v| v["events"][0]["event"] = "file_opened".into()),
            ),
            (
                "os outside the list",
                Box::new(|v| v["events"][0]["os"] = "DESKTOP-ANA".into()),
            ),
            (
                "installation id not a UUID",
                Box::new(|v| v["events"][0]["installation_id"] = "ana@example.com".into()),
            ),
            (
                "event id not a UUID",
                Box::new(|v| v["events"][0]["event_id"] = "1".into()),
            ),
            (
                "timestamp zero",
                Box::new(|v| v["events"][0]["timestamp"] = 0.into()),
            ),
            (
                "timestamp far ahead",
                Box::new(move |v| v["events"][0]["timestamp"] = (now + 3 * 86_400).into()),
            ),
            (
                "free-text result",
                Box::new(|v| v["events"][1]["result"] = "erro: senha inválida".into()),
            ),
            (
                "result on another event",
                Box::new(|v| v["events"][0]["result"] = "success".into()),
            ),
            (
                "category outside the list",
                Box::new(|v| v["events"][2]["category"] = "panic at main.rs:10".into()),
            ),
            (
                "bad app version",
                Box::new(|v| v["events"][0]["app_version"] = "versão da Ana".into()),
            ),
            (
                "other contract version",
                Box::new(|v| v["schema_version"] = 2.into()),
            ),
            (
                "too many events",
                Box::new(|v| {
                    let first = v["events"][0].clone();
                    v["events"] = serde_json::Value::Array(vec![first; MAX_BATCH + 1]);
                }),
            ),
        ];
        for (name, change) in &cases {
            assert!(broken(change.as_ref()).is_err(), "accepted: {name}");
        }
        assert!(
            validate_batch(&vec![b' '; MAX_BATCH_BYTES + 1], now).is_err(),
            "oversized body"
        );
        assert!(validate_batch(b"not json", now).is_err());
    }

    #[test]
    fn turning_it_off_drops_pending_events_and_ignores_a_request_in_flight() {
        let dir = folder("disable");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, bodies) = receiver(0);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        telemetry.enable(&random).unwrap();
        for _ in 0..60 {
            telemetry.record(Event::ProjectStopped, &random);
        }
        telemetry.tick(Instant::now()); // first batch (50) goes out and hangs
        assert!(telemetry.in_flight.is_some());
        assert_eq!(telemetry.pending(), 10);

        telemetry.disable().unwrap();
        assert_eq!(telemetry.pending(), 0);
        telemetry.record(Event::ProjectStopped, &random);
        assert_eq!(telemetry.pending(), 0, "no new events while off");
        settle(&mut telemetry);
        assert_eq!(telemetry.pending(), 0, "the hanging batch never comes back");
        assert_eq!(bodies.lock().unwrap().len(), 1);
        assert!(
            !telemetry_reloaded(&dir, &secrets, &endpoint).enabled(),
            "stays off after restart"
        );
    }

    fn telemetry_reloaded(dir: &Path, secrets: &MemorySecrets, endpoint: &str) -> Telemetry {
        telemetry(Some(endpoint), dir, secrets)
    }

    #[test]
    fn resetting_the_identifier_replaces_it_and_drops_old_events() {
        let dir = folder("reset");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, _) = receiver(204);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        telemetry.enable(&random).unwrap();
        let (old_id, old_secret) = (
            telemetry.installation_id().unwrap().to_owned(),
            secrets.0.borrow().clone(),
        );
        telemetry.record(Event::AppStarted, &random);
        telemetry.reset_identifier(&random).unwrap();
        assert_eq!(telemetry.pending(), 0);
        assert_ne!(telemetry.installation_id(), Some(old_id.as_str()));
        assert_ne!(*secrets.0.borrow(), old_secret);
        assert_eq!(
            telemetry_reloaded(&dir, &secrets, &endpoint).installation_id(),
            telemetry.installation_id()
        );
    }

    #[test]
    fn a_failing_service_gets_a_bounded_number_of_attempts_then_the_batch_is_dropped() {
        let dir = folder("retries");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, bodies) = receiver(500);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        telemetry.enable(&random).unwrap();
        telemetry.record(Event::AppStarted, &random);
        for _ in 0..MAX_ATTEMPTS {
            telemetry.next_send = Instant::now();
            settle(&mut telemetry);
        }
        telemetry.next_send = Instant::now();
        settle(&mut telemetry);
        assert_eq!(bodies.lock().unwrap().len(), MAX_ATTEMPTS as usize);
        assert_eq!(telemetry.pending(), 0, "dropped after the last attempt");
    }

    #[test]
    fn an_unreachable_or_slow_service_never_blocks_the_frame_loop() {
        let dir = folder("slow");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, _) = receiver(0);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        telemetry.enable(&random).unwrap();
        telemetry.record(Event::AppStarted, &random);
        let started = Instant::now();
        for _ in 0..10 {
            telemetry.tick(Instant::now());
        }
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "tick returned in {:?}",
            started.elapsed()
        );

        let mut closed = telemetry_reloaded(&dir, &secrets, "http://127.0.0.1:9/eventos");
        closed.record(Event::AppStarted, &random);
        let started = Instant::now();
        closed.tick(Instant::now());
        assert!(started.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn the_queue_and_the_batch_are_bounded() {
        let dir = folder("bounds");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, _) = receiver(204);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        telemetry.enable(&random).unwrap();
        for _ in 0..(MAX_QUEUE + 25) {
            telemetry.record(Event::ProjectStopped, &random);
        }
        assert_eq!(telemetry.pending(), MAX_QUEUE);
        let batch = telemetry.take_batch();
        assert_eq!(batch.len(), MAX_BATCH);
        let body = serde_json::to_vec(&Batch {
            schema_version: SCHEMA_VERSION,
            events: &batch,
        })
        .unwrap();
        assert!(body.len() <= MAX_BATCH_BYTES, "{} bytes", body.len());
    }

    #[test]
    fn an_update_is_reported_once_when_the_version_changes() {
        let dir = folder("updated");
        let secrets = MemorySecrets::default();
        let random = SystemRandom::new();
        let (endpoint, _) = receiver(204);
        let mut telemetry = telemetry(Some(&endpoint), &dir, &secrets);
        telemetry.enable(&random).unwrap();
        let mut settings = telemetry.settings.clone();
        settings.last_reported_version = Some("0.0.1".into());
        telemetry.persist(settings).unwrap();

        telemetry.record_start(&random);
        let names: Vec<_> = telemetry.queue.iter().map(|record| record.event).collect();
        assert_eq!(names, ["app_updated", "app_started"]);
        let mut next_run = telemetry_reloaded(&dir, &secrets, &endpoint);
        next_run.record_start(&random);
        let names: Vec<_> = next_run.queue.iter().map(|record| record.event).collect();
        assert_eq!(names, ["app_started"]);
    }
}
