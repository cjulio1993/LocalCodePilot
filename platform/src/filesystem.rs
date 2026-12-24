use localcodepilot_core::{discovery::ProjectSource, languages, runtimes::RuntimeKind};
use std::{
    collections::{HashSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
};

/// Markers besides the language manifests of `languages::LANGUAGES`.
const PROJECT_MARKERS: &[&str] = &[
    "Dockerfile",
    "Containerfile",
    "compose.yaml",
    "compose.yml",
    "docker-compose.yaml",
    "docker-compose.yml",
    "pubspec.yaml",
];
/// A page alone: a project below the folders the person added, but on one of those folders
/// it never hides the subfolders (T057).
const WEAK_MARKER: &str = "index.html";
const IGNORED_DIRECTORIES: &[&str] = &[
    ".git",
    ".idea",
    ".vscode",
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    ".venv",
    "venv",
    "sodium_compat",
    "PHPMailer-master",
    "_macosx",
    "__macosx",
    // Elixir: dependencies and build output of Mix.
    "deps",
    "_build",
];

#[derive(Debug, Clone)]
pub struct FilesystemProjectSource {
    roots: Vec<PathBuf>,
    /// Folders given that are not reachable now (a drive or a share away, T058): not
    /// searched, never forgotten.
    unavailable: Vec<PathBuf>,
    /// Folders of installed programs: the search never goes down into them, though a person
    /// may still add one as a folder of their own.
    excluded: Vec<PathBuf>,
    max_depth: usize,
    /// Folders the person added where the search also goes into the subfolders when the
    /// folder is a project itself ("Procurar também nas subpastas", T057), compared by key.
    deep: Vec<PathBuf>,
    /// Folders whose reading fails on purpose, to test a search that meets a broken folder.
    #[cfg(test)]
    failing: Vec<PathBuf>,
}

impl FilesystemProjectSource {
    pub fn new(roots: Vec<PathBuf>) -> Self {
        let (reachable, unavailable): (Vec<_>, Vec<_>) =
            roots.into_iter().partition(|path| path.is_dir());
        Self {
            roots: unique_existing(reachable),
            unavailable,
            excluded: comparable_all(installation_directories()),
            max_depth: 8,
            deep: Vec::new(),
            #[cfg(test)]
            failing: Vec::new(),
        }
    }

    /// The folders where the person asked to search the subfolders too (T057).
    pub fn with_deep_roots(mut self, roots: &[PathBuf]) -> Self {
        self.deep = comparable_all(roots.to_vec());
        self
    }

    /// The common folders of the person's profile. They never depend on the folder the app
    /// was started from: opened from the installer, that is the installation folder, and the
    /// one above it holds every other installed program (#98).
    pub fn common_locations() -> Self {
        Self::new(default_roots(home_directory().as_deref()))
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// The folders given that cannot be reached now (T058).
    pub fn unavailable(&self) -> &[PathBuf] {
        &self.unavailable
    }

    /// `canonical` is already canonical, so this runs once per folder without touching disk.
    fn is_excluded(&self, canonical: &Path) -> bool {
        let key = comparison_key(canonical);
        self.excluded.contains(&key)
    }
}

fn default_roots(home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = home {
        for relative in [
            "Projects",
            "Projetos",
            "repos",
            "dev",
            "code",
            "workspace",
            "Desktop",
            "Documents",
            "Documentos",
        ] {
            roots.push(home.join(relative));
        }
        let one_drive = home.join("OneDrive");
        for relative in ["Área de Trabalho", "Desktop", "Documents", "Documentos"] {
            roots.push(one_drive.join(relative));
        }
    }
    roots
}

/// Where programs are installed on this system, plus the folder of this executable.
fn installation_directories() -> Vec<PathBuf> {
    let variable = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut folders = Vec::new();
    if cfg!(windows) {
        for name in [
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "ProgramData",
            "WINDIR",
        ] {
            folders.extend(variable(name));
        }
        folders.extend(variable("LOCALAPPDATA").map(|local| local.join("Programs")));
    } else if cfg!(target_os = "macos") {
        folders.extend(["/Applications", "/System", "/Library"].map(PathBuf::from));
        folders.extend(home_directory().map(|home| home.join("Applications")));
    } else {
        folders.extend(["/usr", "/opt", "/snap"].map(PathBuf::from));
    }
    folders.extend(executable_directory());
    folders
}

fn executable_directory() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// The folder the Alpha 8 search added by mistake when opened from the installer: the one
/// above this app's installation folder, when it is a folder of installed programs. Older
/// versions saved it with the person's folders whenever they added or removed one (#98).
pub fn legacy_installation_root() -> Option<PathBuf> {
    let parent = executable_directory()?.parent()?.to_path_buf();
    comparable_all(installation_directories())
        .contains(&comparable(&parent))
        .then_some(parent)
}

/// Removes `legacy` from the saved folders. Returns the remaining folders and the entry
/// removed, or `None` when it was not there.
pub fn without_legacy_root(roots: &[PathBuf], legacy: &Path) -> Option<(Vec<PathBuf>, PathBuf)> {
    let legacy = comparable(legacy);
    let removed = roots
        .iter()
        .find(|root| comparable(root) == legacy)?
        .clone();
    let remaining = roots
        .iter()
        .filter(|root| comparable(root) != legacy)
        .cloned()
        .collect();
    Some((remaining, removed))
}

/// A form of the path for comparing: canonical when it exists and, on Windows, without
/// differences of case.
fn comparable(path: &Path) -> PathBuf {
    comparison_key(&path.canonicalize().unwrap_or_else(|_| path.to_path_buf()))
}

fn comparison_key(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_path_buf()
    }
}

fn comparable_all(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.iter().map(|path| comparable(path)).collect()
}

impl ProjectSource for FilesystemProjectSource {
    type Error = io::Error;

    fn candidate_paths(&self) -> Result<Vec<PathBuf>, Self::Error> {
        self.scan().map(|scan| scan.projects)
    }
}

/// What a search found: the project folders, and the folders the person added where the
/// search stopped because the folder is a project itself while its subfolders hold others
/// (T057), and the folders it could not read (#234), so a partial list never passes for a
/// whole one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    pub projects: Vec<PathBuf>,
    pub stopped: Vec<PathBuf>,
    pub unreadable: Vec<PathBuf>,
}

/// How a folder says it is a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signal {
    None,
    /// Loose files only: two source files of one language, or an `index.html`.
    Weak,
    /// Only a conventional entry file, such as `main.py` (T072): a project whose subfolders
    /// are still searched, for the exercises or services kept below it.
    Entry,
    /// A `.git` folder, a language manifest or a container file.
    Strong,
}

/// One folder read: its signal and the subfolders the search may go into.
struct Folder {
    signal: Signal,
    children: Vec<PathBuf>,
}

impl FilesystemProjectSource {
    /// Every project folder, and where the search stopped (T057). Below a folder the person
    /// added, a folder that is a project stops the search there, so the parts of a monorepo
    /// are not listed apart. A folder the person added stops it only with a strong signal,
    /// unless the person asked to search its subfolders too; with loose files only, it is
    /// listed and its subfolders are searched.
    pub fn scan(&self) -> io::Result<Scan> {
        let mut scan = Scan::default();
        let mut visited = HashSet::new();
        // The flag marks folders below an entry-file project: there, loose files alone do not
        // make a project (its `tests/` or `templates/`), but a manifest or an entry does.
        let mut queue: VecDeque<_> = self
            .roots
            .iter()
            .cloned()
            .map(|path| (path, 0, false))
            .collect();

        while let Some((path, depth, below_entry)) = queue.pop_front() {
            let canonical = path.canonicalize().unwrap_or(path.clone());
            // A folder the person added is searched even when it is an installation folder;
            // the search only refuses to go down into one.
            if depth > 0 && self.is_excluded(&canonical) {
                continue;
            }
            if !visited.insert(canonical.clone()) || !path.is_dir() {
                continue;
            }
            // One folder that cannot be read (a drive gone mid-search, a network error) never
            // costs the projects of the others: it is set aside and named.
            let folder = match self.read_folder(&path, depth) {
                Ok(Some(folder)) => folder,
                Ok(None) => continue,
                Err(_) => {
                    scan.unreadable.push(path);
                    continue;
                }
            };
            let below = |children: Vec<PathBuf>, entry: bool| {
                children
                    .into_iter()
                    .map(move |child| (child, depth + 1, entry))
            };
            let signal = match folder.signal {
                Signal::Weak if below_entry => Signal::None,
                signal => signal,
            };
            match (depth, signal) {
                (_, Signal::None) => queue.extend(below(folder.children, below_entry)),
                (_, Signal::Entry) => {
                    scan.projects.push(path);
                    queue.extend(below(folder.children, depth > 0 || below_entry));
                }
                (0, Signal::Weak) => {
                    scan.projects.push(path);
                    queue.extend(below(folder.children, false));
                }
                (0, Signal::Strong) if self.deep.contains(&comparison_key(&canonical)) => {
                    scan.projects.push(path);
                    queue.extend(below(folder.children, false));
                }
                (0, Signal::Strong) => {
                    if self.any_project_below(&folder.children) {
                        scan.stopped.push(path.clone());
                    }
                    scan.projects.push(path);
                }
                _ => scan.projects.push(path),
            }
        }
        Ok(scan)
    }

    fn open_folder(&self, path: &Path) -> io::Result<fs::ReadDir> {
        #[cfg(test)]
        if self.failing.iter().any(|failing| failing == path) {
            return Err(io::Error::other("unreadable for a test"));
        }
        // Debug builds only: a read error on demand, to see the app handle one. The folders
        // come as in PATH. Release builds have no such code.
        #[cfg(debug_assertions)]
        if let Some(list) = std::env::var_os("LCP_TESTE_PASTAS_ILEGIVEIS")
            && let Ok(path) = path.canonicalize()
            && std::env::split_paths(&list)
                .any(|failing| failing.canonicalize().is_ok_and(|failing| failing == path))
        {
            return Err(io::Error::other("LCP_TESTE_PASTAS_ILEGIVEIS"));
        }
        fs::read_dir(path)
    }

    /// Whether a project waits in these subfolders of a folder the person added, under the
    /// same limits as the search. A folder that cannot be read counts as none.
    fn any_project_below(&self, children: &[PathBuf]) -> bool {
        let mut visited = HashSet::new();
        let mut queue: VecDeque<_> = children.iter().cloned().map(|path| (path, 1)).collect();
        while let Some((path, depth)) = queue.pop_front() {
            let canonical = path.canonicalize().unwrap_or(path.clone());
            if self.is_excluded(&canonical) || !visited.insert(canonical) || !path.is_dir() {
                continue;
            }
            let Ok(Some(folder)) = self.read_folder(&path, depth) else {
                continue;
            };
            if folder.signal != Signal::None {
                return true;
            }
            queue.extend(folder.children.into_iter().map(|child| (child, depth + 1)));
        }
        false
    }

    /// Reads one folder. `None`: the search skips it without a word (no permission, as with
    /// the protected folders of the system, or ignored by a `.localcodepilot-ignore` file).
    fn read_folder(&self, path: &Path, depth: usize) -> io::Result<Option<Folder>> {
        let entries = match self.open_folder(path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut strong = false;
        let mut weak = false;
        let mut entry_file = false;
        let mut source_counts = [0_u8; RuntimeKind::ALL.len()];
        let mut children = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                if name == ".git" {
                    strong = true;
                } else if depth < self.max_depth
                    && !name.starts_with('.')
                    && !IGNORED_DIRECTORIES
                        .iter()
                        .any(|ignored| name.eq_ignore_ascii_case(ignored))
                {
                    children.push(entry.path());
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            if name == ".localcodepilot-ignore" {
                return Ok(None);
            }
            if name.eq_ignore_ascii_case(WEAK_MARKER) {
                weak = true;
            } else if PROJECT_MARKERS
                .iter()
                .any(|marker| name.eq_ignore_ascii_case(marker))
                || languages::from_manifest(&name).is_some()
            {
                strong = true;
            } else if languages::from_entry_file(&name).is_some() {
                entry_file = true;
            }
            let entry_path = entry.path();
            let Some(extension) = entry_path.extension().and_then(|value| value.to_str()) else {
                continue;
            };
            let Some(index) = RuntimeKind::from_source_extension(extension).map(RuntimeKind::index)
            else {
                continue;
            };
            source_counts[index] = source_counts[index].saturating_add(1);
            if source_counts[index] >= 2 {
                weak = true;
            }
        }
        let signal = if strong {
            Signal::Strong
        } else if weak {
            Signal::Weak
        } else if entry_file {
            Signal::Entry
        } else {
            Signal::None
        };
        Ok(Some(Folder { signal, children }))
    }
}

fn unique_existing(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|path| path.is_dir())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| {
                    !IGNORED_DIRECTORIES
                        .iter()
                        .any(|ignored| name.eq_ignore_ascii_case(ignored))
                })
        })
        .filter(|path| !path.join(".localcodepilot-ignore").is_file())
        .filter(|path| seen.insert(path.canonicalize().unwrap_or_else(|_| path.clone())))
        .collect()
}

fn home_directory() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "lcp-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn common_folders_come_only_from_the_profile() {
        let home = PathBuf::from("perfil");
        let roots = default_roots(Some(&home));
        assert!(!roots.is_empty());
        assert!(roots.iter().all(|root| root.starts_with(&home)));
        assert!(default_roots(None).is_empty());
    }

    #[test]
    fn search_skips_installed_programs_below_a_folder_but_not_a_folder_added_itself() {
        let root = scratch("install-exclusion");
        let programs = root.join("Programs");
        fs::create_dir_all(programs.join("Editor").join("resources").join("app")).unwrap();
        fs::write(
            programs
                .join("Editor")
                .join("resources")
                .join("app")
                .join("package.json"),
            "{}",
        )
        .unwrap();
        fs::create_dir_all(root.join("site")).unwrap();
        fs::write(root.join("site").join("package.json"), "{}").unwrap();

        let search = |roots: Vec<PathBuf>| {
            let mut source = FilesystemProjectSource::new(roots);
            source.excluded = comparable_all(vec![programs.clone()]);
            let mut found = source.candidate_paths().unwrap();
            found.sort();
            found
        };
        let below = search(vec![root.clone()]);
        assert_eq!(below.len(), 1, "{below:?}");
        assert!(below[0].ends_with("site"));
        let added = search(vec![programs.clone()]);
        assert_eq!(added.len(), 1, "{added:?}");
        assert!(added[0].ends_with("app"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removes_only_the_folder_saved_by_mistake() {
        let root = scratch("legacy-root");
        let programs = root.join("Programs");
        let projects = root.join("Projetos");
        fs::create_dir_all(&programs).unwrap();
        fs::create_dir_all(&projects).unwrap();
        let saved = vec![projects.clone(), programs.canonicalize().unwrap()];
        let legacy = if cfg!(windows) {
            PathBuf::from(programs.to_string_lossy().to_uppercase())
        } else {
            programs.clone()
        };
        let (remaining, removed) = without_legacy_root(&saved, &legacy).unwrap();
        assert_eq!(remaining, vec![projects.clone()]);
        assert_eq!(removed, saved[1]);
        assert!(without_legacy_root(&remaining, &legacy).is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn discovers_container_only_projects_without_native_manifests() {
        let root =
            std::env::temp_dir().join(format!("lcp-container-discovery-{}", std::process::id()));
        for (name, marker) in [
            ("image", "Dockerfile"),
            ("compose", "compose.yaml"),
            ("podman", "Containerfile"),
        ] {
            let directory = root.join(name);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(marker), "").unwrap();
        }
        let candidates = FilesystemProjectSource::new(vec![root.clone()])
            .candidate_paths()
            .unwrap();
        assert_eq!(candidates.len(), 3);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn discovers_java_projects_by_their_manifest_or_wrapper() {
        let root =
            std::env::temp_dir().join(format!("localcodepilot-java-scan-{}", std::process::id()));
        let markers = [
            "pom.xml",
            "build.gradle",
            "build.gradle.kts",
            "gradlew",
            "gradlew.bat",
        ];
        for (index, marker) in markers.iter().enumerate() {
            let project = root.join(format!("java-{index}"));
            fs::create_dir_all(&project).unwrap();
            fs::write(project.join(marker), "").unwrap();
            fs::write(project.join("Main.java"), "class Main {}").unwrap();
        }
        let paths = FilesystemProjectSource::new(vec![root.clone()])
            .candidate_paths()
            .unwrap();
        assert_eq!(paths.len(), markers.len());
        for index in 0..markers.len() {
            assert!(paths.contains(&root.join(format!("java-{index}"))));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn skips_dependency_directories() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("localcodepilot-scan-{nonce}"));
        fs::create_dir_all(root.join("app")).unwrap();
        fs::create_dir_all(root.join("node_modules").join("dependency")).unwrap();
        fs::write(root.join("app").join("Cargo.toml"), "").unwrap();
        fs::write(
            root.join("node_modules")
                .join("dependency")
                .join("package.json"),
            "{}",
        )
        .unwrap();
        let paths = FilesystemProjectSource::new(vec![root.clone()])
            .candidate_paths()
            .unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].ends_with("app"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignores_build_or_dependency_directory_used_as_a_scan_root() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("localcodepilot-ignored-root-{nonce}"));
        let target = root.join("target");
        let dependency = root.join("node_modules");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&dependency).unwrap();
        fs::write(target.join("Cargo.toml"), "").unwrap();
        fs::write(dependency.join("package.json"), "{}").unwrap();

        let source = FilesystemProjectSource::new(vec![target, dependency]);

        assert!(source.roots().is_empty());
        assert!(source.candidate_paths().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn does_not_list_subprojects_inside_a_project() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("localcodepilot-nested-{nonce}"));
        let nested = root.join("apps").join("web");
        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("Cargo.toml"), "").unwrap();
        fs::write(nested.join("package.json"), "{}").unwrap();

        let paths = FilesystemProjectSource::new(vec![root.clone()])
            .candidate_paths()
            .unwrap();

        assert_eq!(paths.len(), 1);
        assert!(paths.iter().any(|path| path == &root));
        assert!(!paths.iter().any(|path| path == &nested));
        fs::remove_dir_all(root).unwrap();
    }

    /// `Projetos/loja` and `Projetos/api/cadastro`, each with a `package.json` (#234).
    fn folder_with_two_projects(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = scratch(name);
        let shop = root.join("loja");
        let api = root.join("api").join("cadastro");
        fs::create_dir_all(&shop).unwrap();
        fs::create_dir_all(&api).unwrap();
        fs::write(shop.join("package.json"), "{}").unwrap();
        fs::write(api.join("package.json"), "{}").unwrap();
        (root, shop, api)
    }

    #[test]
    fn a_folder_away_is_not_searched_and_not_forgotten() {
        // T058, CA-1 and CA-3: an external drive or a share away now.
        let (root, shop, _) = folder_with_two_projects("away");
        let away = root.join("hd-externo");
        let source = FilesystemProjectSource::new(vec![root.clone(), away.clone()]);
        assert_eq!(source.unavailable(), std::slice::from_ref(&away));
        assert_eq!(source.roots(), std::slice::from_ref(&root));
        assert!(source.scan().unwrap().projects.contains(&shop));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn one_unreadable_folder_never_costs_the_projects_of_the_others() {
        // #234, problem 7 (T060, CA-1 and CA-2): a read error used to end the whole search.
        let (root, shop, _) = folder_with_two_projects("unreadable");
        let photos = root.join("fotos");
        fs::create_dir_all(&photos).unwrap();
        let mut source = FilesystemProjectSource::new(vec![root.clone()]);
        source.failing = vec![root.join("api"), photos.clone()];

        let mut scan = source.scan().unwrap();

        assert_eq!(scan.projects, vec![shop]);
        scan.unreadable.sort();
        let mut expected = vec![root.join("api"), photos];
        expected.sort();
        assert_eq!(scan.unreadable, expected);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_unreadable_added_folder_is_named_and_the_others_still_searched() {
        let (root, shop, _) = folder_with_two_projects("unreadable-root");
        let other = scratch("unreadable-other");
        let mut source = FilesystemProjectSource::new(vec![other.clone(), root.clone()]);
        source.failing = vec![other.clone()];

        let scan = source.scan().unwrap();

        assert!(scan.projects.contains(&shop), "{scan:?}");
        assert_eq!(scan.unreadable, vec![other.clone()]);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(other).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_without_permission_is_skipped_without_a_word() {
        // T060, CA-5: the protected folders of the system would make a notice every time.
        use std::os::unix::fs::PermissionsExt;
        let (root, shop, _) = folder_with_two_projects("no-permission");
        let locked = root.join("api");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let scan = FilesystemProjectSource::new(vec![root.clone()])
            .scan()
            .unwrap();

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(scan.projects.contains(&shop), "{scan:?}");
        assert!(scan.unreadable.is_empty(), "{scan:?}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn loose_files_in_an_added_folder_never_hide_its_subprojects() {
        // T057, CA-1: two loose PHP files used to turn the whole folder into one project.
        let (root, shop, api) = folder_with_two_projects("loose");
        fs::write(root.join("t1.php"), "").unwrap();
        fs::write(root.join("t2.php"), "").unwrap();
        let scan = FilesystemProjectSource::new(vec![root.clone()])
            .scan()
            .unwrap();
        assert!(scan.projects.contains(&shop), "{scan:?}");
        assert!(scan.projects.contains(&api), "{scan:?}");
        // The loose files still make a project: nothing disappears.
        assert!(scan.projects.contains(&root), "{scan:?}");
        assert!(scan.stopped.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_entry_file_alone_makes_a_project_and_the_search_goes_on_below() {
        // T072: a folder with only `main.py` was not a project at all.
        let root = std::env::temp_dir().join(format!(
            "lcp-entry-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let course = root.join("curso");
        let lessons = [course.join("aula1"), course.join("aula2")];
        let api = course.join("api");
        let tests = course.join("tests");
        let utilities = root.join("utilitarios");
        for folder in lessons.iter().chain([&api, &tests, &utilities]) {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(course.join("main.py"), "print('curso')").unwrap();
        fs::write(lessons[0].join("main.py"), "print(1)").unwrap();
        fs::write(lessons[1].join("main.pl"), "print 2;").unwrap();
        fs::write(api.join("package.json"), "{}").unwrap();
        fs::write(tests.join("test_a.py"), "").unwrap();
        fs::write(tests.join("test_b.py"), "").unwrap();
        fs::write(utilities.join("utils.py"), "").unwrap();

        let scan = FilesystemProjectSource::new(vec![root.clone()])
            .scan()
            .unwrap();
        for project in [&course, &lessons[0], &lessons[1], &api] {
            assert!(scan.projects.contains(project), "{project:?}: {scan:?}");
        }
        // Loose tests of the entry project are not a project; a file that is not an entry
        // (`utils.py`) alone is not one either.
        assert!(!scan.projects.contains(&tests), "{scan:?}");
        assert!(!scan.projects.contains(&utilities), "{scan:?}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_index_page_in_an_added_folder_never_hides_its_subprojects() {
        // T057, CA-2.
        let (root, shop, api) = folder_with_two_projects("index");
        fs::write(root.join("index.html"), "<p></p>").unwrap();
        let scan = FilesystemProjectSource::new(vec![root.clone()])
            .scan()
            .unwrap();
        assert!(
            scan.projects.contains(&shop) && scan.projects.contains(&api),
            "{scan:?}"
        );
        assert!(scan.stopped.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_project_folder_added_says_where_the_search_stopped_and_can_go_deeper() {
        // T057, CA-3 and CA-4, with .git and with a manifest.
        for marker in [".git", "composer.json"] {
            let (root, shop, api) = folder_with_two_projects("strong");
            if marker == ".git" {
                fs::create_dir_all(root.join(marker)).unwrap();
            } else {
                fs::write(root.join(marker), "{}").unwrap();
            }
            let source = FilesystemProjectSource::new(vec![root.clone()]);
            let scan = source.scan().unwrap();
            assert_eq!(scan.projects, vec![root.clone()], "{marker}");
            assert_eq!(scan.stopped, vec![root.clone()], "{marker}");
            let deeper = source
                .with_deep_roots(std::slice::from_ref(&root))
                .scan()
                .unwrap();
            assert!(deeper.projects.contains(&root), "{marker}: {deeper:?}");
            assert!(deeper.projects.contains(&shop), "{marker}: {deeper:?}");
            assert!(deeper.projects.contains(&api), "{marker}: {deeper:?}");
            assert!(deeper.stopped.is_empty(), "{marker}");
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn a_project_folder_without_subprojects_gets_no_notice() {
        let root = scratch("plain");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(root.join("src").join("index.js"), "").unwrap();
        let scan = FilesystemProjectSource::new(vec![root.clone()])
            .scan()
            .unwrap();
        assert_eq!(scan.projects, vec![root.clone()]);
        assert!(scan.stopped.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn going_deeper_keeps_the_limits_of_the_search() {
        // T057, CA-5: ignored folders and the maximum depth hold below a project folder too,
        // for the notice and for "Procurar também nas subpastas".
        let root = scratch("limits");
        fs::write(root.join("package.json"), "{}").unwrap();
        let ignored = root.join("node_modules").join("pacote");
        fs::create_dir_all(&ignored).unwrap();
        fs::write(ignored.join("package.json"), "{}").unwrap();
        let mut deep = root.clone();
        for level in 0..10 {
            deep = deep.join(format!("n{level}"));
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("package.json"), "{}").unwrap();
        let source = FilesystemProjectSource::new(vec![root.clone()]);
        assert!(source.scan().unwrap().stopped.is_empty());
        let deeper = source
            .with_deep_roots(std::slice::from_ref(&root))
            .scan()
            .unwrap();
        assert_eq!(deeper.projects, vec![root.clone()]);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn going_deeper_never_follows_symbolic_links() {
        let root = scratch("links");
        let outside = scratch("links-target");
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(outside.join("package.json"), "{}").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("atalho")).unwrap();
        let source = FilesystemProjectSource::new(vec![root.clone()]);
        assert!(source.scan().unwrap().stopped.is_empty());
        let deeper = source
            .with_deep_roots(std::slice::from_ref(&root))
            .scan()
            .unwrap();
        assert_eq!(deeper.projects, vec![root.clone()]);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn uses_git_repository_as_the_project_root() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("localcodepilot-git-root-{nonce}"));
        let nested = root.join("app");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("composer.json"), "{}").unwrap();

        let paths = FilesystemProjectSource::new(vec![root.clone()])
            .candidate_paths()
            .unwrap();

        assert_eq!(paths, vec![root.clone()]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn discovers_local_exercises_without_git_or_manifest() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let container = std::env::temp_dir().join(format!("localcodepilot-exercises-{nonce}"));
        let exercises = container.join("exercios");
        fs::create_dir_all(&exercises).unwrap();
        fs::write(exercises.join("exercicio1.php"), "<?php").unwrap();
        fs::write(exercises.join("exercicio2.php"), "<?php").unwrap();

        let paths = FilesystemProjectSource::new(vec![container.clone()])
            .candidate_paths()
            .unwrap();

        assert_eq!(paths, vec![exercises]);
        fs::remove_dir_all(container).unwrap();
    }

    #[test]
    fn ignores_macos_archive_metadata_directories() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("localcodepilot-macosx-{nonce}"));
        let metadata = root.join("__MACOSX").join("curso").join("app");
        fs::create_dir_all(&metadata).unwrap();
        fs::write(metadata.join("Controller.php"), "<?php").unwrap();
        fs::write(metadata.join("Model.php"), "<?php").unwrap();

        let paths = FilesystemProjectSource::new(vec![root.clone()])
            .candidate_paths()
            .unwrap();

        assert!(paths.is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
