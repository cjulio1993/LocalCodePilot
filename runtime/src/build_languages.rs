//! C/C++ projects built with CMake or Meson (T028.02) or Visual Studio (T033.01): "Iniciar"
//! configures, compiles and runs the project's only executable. The build folder lives in the
//! app's cache, never inside the project, and the executable always lands in `<build>/bin`
//! (CMake, Visual Studio) or `<build>` (Meson).

use localcodepilot_core::{paths::plain_path, processes::PrepareStep};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// The executable target of a CMake, Meson or Visual Studio project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildTarget {
    CMake(String),
    Meson(String),
    /// A `.vcxproj` that builds an application (Windows, T033.01).
    VisualStudio(VisualStudioProject),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualStudioProject {
    /// The `.vcxproj` file.
    pub file: PathBuf,
    /// The executable's name, without `.exe`.
    pub name: String,
    /// `x64` when the project has `Debug|x64`, otherwise `Win32`.
    pub platform: String,
}

impl BuildTarget {
    pub fn name(&self) -> &str {
        match self {
            Self::CMake(name) | Self::Meson(name) => name,
            Self::VisualStudio(project) => &project.name,
        }
    }
}

/// Targets declared with `add_executable(<name> ...)` (CMake) or `executable('<name>', ...)`
/// (Meson) in the project's root file. Imported and alias targets are not programs to run.
pub fn build_targets(folder: &Path) -> Vec<BuildTarget> {
    if let Ok(contents) = fs::read_to_string(folder.join("CMakeLists.txt")) {
        return cmake_executables(&without_comments(&contents, true))
            .into_iter()
            .map(BuildTarget::CMake)
            .collect();
    }
    if let Ok(contents) = fs::read_to_string(folder.join("meson.build")) {
        return meson_executables(&without_comments(&contents, false))
            .into_iter()
            .map(BuildTarget::Meson)
            .collect();
    }
    visual_studio_applications(folder)
        .into_iter()
        .map(BuildTarget::VisualStudio)
        .collect()
}

/// The applications of a Visual Studio project in `folder`: the projects a `.sln` lists
/// (when there is one solution), or the `.vcxproj` files beside it. Libraries and projects
/// without a `Debug` configuration are left out.
pub fn visual_studio_applications(folder: &Path) -> Vec<VisualStudioProject> {
    let mut files: Vec<PathBuf> = vec![];
    let entries: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    let with_extension = |extension: &str| {
        let mut found: Vec<&PathBuf> = entries
            .iter()
            .filter(|path| {
                path.extension()
                    .is_some_and(|found| found.eq_ignore_ascii_case(extension))
            })
            .collect();
        found.sort();
        found
    };
    let solutions = with_extension("sln");
    if let [solution] = solutions.as_slice() {
        if let Ok(text) = fs::read_to_string(solution) {
            files = solution_projects(&text)
                .into_iter()
                .map(|relative| folder.join(relative))
                .collect();
        }
    } else if solutions.is_empty() {
        files = with_extension("vcxproj").into_iter().cloned().collect();
    } else {
        // Two solutions: which one is the project is not the app's to guess.
        return vec![];
    }
    files
        .iter()
        .filter_map(|file| {
            let text = fs::read_to_string(file).ok()?;
            vcxproj_application(file, &text)
        })
        .collect()
}

/// The `.vcxproj` paths a solution lists (`Project("{...}") = "Name", "dir\\x.vcxproj", ...`).
fn solution_projects(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter(|line| line.trim_start().starts_with("Project("))
        .filter_map(|line| {
            let path = line.split(',').nth(1)?.trim().trim_matches('"');
            path.to_ascii_lowercase()
                .ends_with(".vcxproj")
                .then(|| PathBuf::from(path.replace('\\', "/")))
        })
        .collect()
}

/// The application a `.vcxproj` builds, if it builds one.
fn vcxproj_application(file: &Path, text: &str) -> Option<VisualStudioProject> {
    // The Debug configuration the app builds must itself be an application: a project that
    // builds a program only in Release, or a library in Debug, is not chosen.
    let platform = ["x64", "Win32"].into_iter().find(|platform| {
        text.contains(&format!("Include=\"Debug|{platform}\""))
            && debug_configuration_type(text, platform).as_deref() == Some("Application")
    })?;
    // <TargetName> or <ProjectName> when they are plain names; the file name otherwise.
    let tag = |name: &str| {
        let open = format!("<{name}>");
        let start = text.find(&open)? + open.len();
        let end = text[start..].find('<')? + start;
        let value = text[start..end].trim();
        (!value.is_empty() && !value.contains('$')).then(|| value.to_owned())
    };
    let name = tag("TargetName")
        .or_else(|| tag("ProjectName"))
        .or_else(|| {
            file.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })?;
    Some(VisualStudioProject {
        file: file.to_path_buf(),
        name,
        platform: platform.into(),
    })
}

/// The `<ConfigurationType>` that applies to `Debug|platform`: from a `<PropertyGroup>` whose
/// condition names that configuration, or else from one without a condition.
fn debug_configuration_type(text: &str, platform: &str) -> Option<String> {
    let wanted = format!("'Debug|{platform}'");
    let mut unconditional = None;
    let mut rest = text;
    while let Some(start) = rest.find("<PropertyGroup") {
        let block = &rest[start..];
        let end = block.find("</PropertyGroup>").unwrap_or(block.len());
        let group = &block[..end];
        let header = &group[..group.find('>').unwrap_or(group.len())];
        let value = group
            .split("<ConfigurationType>")
            .nth(1)
            .and_then(|after| after.split('<').next())
            .map(|value| value.trim().to_owned());
        if let Some(value) = value {
            if !header.contains("Condition") {
                unconditional.get_or_insert(value);
            } else if header.contains(&wanted) {
                return Some(value);
            }
        }
        rest = &block[end.max(1)..];
    }
    unconditional
}

/// MSBuild from the Visual Studio installed here, found by Microsoft's `vswhere` (MSBuild is
/// not on the PATH). Windows only; read once.
pub fn msbuild() -> Option<PathBuf> {
    // Only a found MSBuild is kept: after "Preparar ambiente" installs the Build Tools, the
    // next look finds it without restarting the app (T033.03).
    static FOUND: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(found) = FOUND.get() {
        return Some(found.clone());
    }
    let found = vswhere(&[
        "-latest",
        "-products",
        "*",
        "-requires",
        "Microsoft.Component.MSBuild",
        "-find",
        "MSBuild\\**\\Bin\\MSBuild.exe",
    ])
    .map(PathBuf::from)
    .filter(|path| path.is_file())?;
    Some(FOUND.get_or_init(|| found).clone())
}

/// The first line Microsoft's `vswhere` answers. Windows only.
fn vswhere(args: &[&str]) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let installer = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)?
        .join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe");
    let mut command = std::process::Command::new(installer);
    command.args(args);
    localcodepilot_platform::installations::configure_background_command(&mut command);
    let output = command.output().ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// The Visual Studio component with the MSVC compiler, and the workload of the Build Tools
/// that brings it (with the Windows SDK and CMake support among its recommended components).
pub const MSVC_COMPONENT: &str = "Microsoft.VisualStudio.Component.VC.Tools.x86.x64";
pub const BUILD_TOOLS_PACKAGE: &str = "Microsoft.VisualStudio.2022.BuildTools";
pub const BUILD_TOOLS_WORKLOAD: &str = "Microsoft.VisualStudio.Workload.VCTools";

/// A C/C++ compiler is installed (T033.03):
/// - Windows: a Visual Studio or Build Tools with the MSVC compiler, which CMake, Meson and
///   MSBuild find on their own;
/// - macOS: the Apple command line tools or Xcode (`xcode-select -p`), never `clang` itself,
///   which opens the Apple installer when the tools are missing;
/// - Linux: `cc`, `gcc` or `clang` on the PATH.
///
/// Found once, it is kept; a missing compiler is looked for again on the next check.
pub fn cpp_compiler_available(path: Option<&std::ffi::OsStr>) -> bool {
    static FOUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // Debug builds only: lets the isolated test instance show the card of a machine without
    // a compiler, on a machine that has one. "1": never found; a Visual Studio version
    // ("17"): only an MSVC of that version or newer counts, so a real installation of the
    // Build Tools 2022 is what the verification finds.
    let minimum = test_minimum_visual_studio();
    if minimum.as_deref() == Some("1") {
        return false;
    }
    if minimum.is_none() && FOUND.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    let found = if cfg!(windows) {
        let version = minimum.map(|major| format!("[{major}.0,)"));
        let mut args = vec![
            "-latest",
            "-products",
            "*",
            "-requires",
            MSVC_COMPONENT,
            "-property",
            "installationPath",
        ];
        if let Some(version) = &version {
            args.extend(["-version", version.as_str()]);
        }
        vswhere(&args).is_some()
    } else if cfg!(target_os = "macos") {
        apple_developer_tools()
    } else {
        ["cc", "gcc", "clang"].iter().any(|program| {
            localcodepilot_platform::installations::find_executable(program, path).is_some()
        })
    };
    if found {
        FOUND.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    found
}

fn test_minimum_visual_studio() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    env::var("LCP_TESTE_SEM_COMPILADOR").ok()
}

/// A Build Tools 2022 already installed without the C++ workload: winget would answer
/// "already installed", so the workload is added through the Visual Studio Installer of this
/// installation instead (T033.03). Windows only.
pub fn build_tools_without_cpp() -> Option<PathBuf> {
    let path = vswhere(&[
        "-latest",
        "-products",
        "Microsoft.VisualStudio.Product.BuildTools",
        "-version",
        "[17.0,18.0)",
        "-property",
        "installationPath",
    ])?;
    let with_cpp = vswhere(&[
        "-latest",
        "-products",
        "Microsoft.VisualStudio.Product.BuildTools",
        "-version",
        "[17.0,18.0)",
        "-requires",
        MSVC_COMPONENT,
        "-property",
        "installationPath",
    ]);
    (with_cpp.as_deref() != Some(path.as_str())).then(|| PathBuf::from(path))
}

/// The Visual Studio Installer, which adds workloads to an installation.
pub fn visual_studio_installer() -> Option<PathBuf> {
    Some(
        env::var_os("ProgramFiles(x86)")
            .map(PathBuf::from)?
            .join("Microsoft Visual Studio")
            .join("Installer")
            .join("setup.exe"),
    )
    .filter(|path| path.is_file())
}

/// `xcode-select -p` names an existing developer folder (command line tools or Xcode).
fn apple_developer_tools() -> bool {
    let mut command = std::process::Command::new("xcode-select");
    command.arg("-p");
    localcodepilot_platform::installations::configure_background_command(&mut command);
    command.output().is_ok_and(|output| {
        output.status.success()
            && Path::new(String::from_utf8_lossy(&output.stdout).trim()).is_dir()
    })
}

/// The development package a Linux distribution names for its C/C++ compiler, from the
/// `ID` and `ID_LIKE` of `/etc/os-release`.
pub fn linux_compiler_package(os_release: &str) -> Option<&'static str> {
    let ids = os_release
        .lines()
        .filter_map(|line| {
            line.strip_prefix("ID=")
                .or_else(|| line.strip_prefix("ID_LIKE="))
        })
        .flat_map(|value| value.trim_matches('"').split_whitespace())
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    let has = |names: &[&str]| ids.iter().any(|id| names.contains(&id.as_str()));
    if has(&["debian", "ubuntu"]) {
        Some("build-essential")
    } else if has(&["arch"]) {
        Some("base-devel")
    } else if has(&["alpine"]) {
        Some("build-base")
    } else if has(&["fedora", "rhel", "centos", "suse", "opensuse"]) {
        Some("gcc-c++")
    } else {
        None
    }
}

/// The file without `#` comments, so a commented-out `add_executable` or `executable` is
/// not a target. Quoted text keeps its `#`. CMake also has bracket comments (`#[[ ... ]]`,
/// `#[=[ ... ]=]`), which may span lines.
fn without_comments(contents: &str, cmake: bool) -> String {
    let mut out = String::with_capacity(contents.len());
    let mut rest = contents;
    let mut quote: Option<char> = None;
    while let Some(character) = rest.chars().next() {
        if let Some(open) = quote {
            // Meson names targets with quoted text, so it stays; in CMake a quoted
            // `add_executable(` is a message, not a call, and is blanked.
            let keep = |character: char| {
                if cmake && character != '\n' && character != open {
                    ' '
                } else {
                    character
                }
            };
            out.push(keep(character));
            rest = &rest[character.len_utf8()..];
            if character == '\\' {
                if let Some(next) = rest.chars().next() {
                    out.push(if cmake && next != '\n' { ' ' } else { next });
                    rest = &rest[next.len_utf8()..];
                }
            } else if character == open {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                // CMake has no single-quoted strings.
                if character == '"' || !cmake {
                    quote = Some(character);
                }
                out.push(character);
                rest = &rest[1..];
            }
            '#' => {
                let after = &rest[1..];
                let bracket = cmake
                    .then(|| after.strip_prefix('['))
                    .flatten()
                    .and_then(|open| {
                        let equals = open.len() - open.trim_start_matches('=').len();
                        open[equals..]
                            .starts_with('[')
                            .then(|| format!("]{}]", "=".repeat(equals)))
                    });
                rest = match bracket
                    .and_then(|close| after.find(&close).map(|end| end + close.len()))
                {
                    Some(end) => &after[end..],
                    // A line comment, or a bracket comment that never closes.
                    None => after.find('\n').map_or("", |end| &after[end..]),
                };
            }
            _ => {
                out.push(character);
                rest = &rest[character.len_utf8()..];
            }
        }
    }
    out
}

fn cmake_executables(contents: &str) -> Vec<String> {
    let lower = contents.to_ascii_lowercase();
    let mut names = Vec::new();
    let mut rest = lower.as_str();
    let mut offset = 0;
    while let Some(position) = rest.find("add_executable(") {
        let start = offset + position + "add_executable(".len();
        let call = &contents[start..];
        let end = call.find(')').unwrap_or(call.len());
        let mut words = call[..end].split_whitespace();
        if let Some(name) = words.next() {
            let arguments = call[..end].to_ascii_uppercase();
            let imported = arguments.contains(" IMPORTED") || arguments.contains(" ALIAS ");
            // A name built from a variable cannot be known without configuring.
            if !imported && !name.contains("${") {
                names.push(name.to_owned());
            }
        }
        offset = start;
        rest = &lower[offset..];
    }
    names
}

fn meson_executables(contents: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = contents;
    while let Some(position) = rest.find("executable(") {
        // `shared_library(` and others end in other words; only a bare `executable(` counts.
        let before = rest[..position].chars().last();
        let call = &rest[position + "executable(".len()..];
        if !before.is_some_and(|character| character.is_alphanumeric() || character == '_') {
            let quoted = call.trim_start();
            if let Some(stripped) = quoted
                .strip_prefix('\'')
                .or_else(|| quoted.strip_prefix('"'))
                && let Some(end) = stripped.find(['\'', '"'])
            {
                names.push(stripped[..end].to_owned());
            }
        }
        rest = call;
    }
    names
}

/// The app's build folder for `project`, outside the project.
pub fn build_folder(project: &Path) -> Option<PathBuf> {
    let root = if cfg!(windows) {
        PathBuf::from(env::var_os("LOCALAPPDATA")?)
            .join("LocalCodePilot")
            .join("builds")
    } else if cfg!(target_os = "macos") {
        PathBuf::from(env::var_os("HOME")?)
            .join("Library")
            .join("Caches")
            .join("LocalCodePilot")
            .join("builds")
    } else {
        env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?
            .join("localcodepilot")
            .join("builds")
    };
    let mut path = plain_path(project).to_string_lossy().into_owned();
    if cfg!(windows) {
        path = path.to_lowercase();
    }
    let digest = Sha256::digest(path.as_bytes());
    let hash = digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let name = project
        .file_name()
        .map(|name| {
            name.to_string_lossy()
                .chars()
                .map(|character| {
                    if character.is_ascii_alphanumeric() || character == '-' {
                        character
                    } else {
                        '_'
                    }
                })
                .collect::<String>()
        })
        .unwrap_or_default();
    Some(root.join(format!("{name}-{hash}")))
}

pub(crate) fn executable_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

/// The steps before the program, and the program itself.
pub fn build_plan(
    project: &Path,
    target: &BuildTarget,
    build: &Path,
) -> (Vec<PrepareStep>, PathBuf) {
    // Build tools do not accept the verbatim `\\?\` prefix (MSBuild fails with it).
    let project_arg = plain_path(project).to_string_lossy().into_owned();
    let build_arg = plain_path(build).to_string_lossy().into_owned();
    match target {
        BuildTarget::CMake(name) => {
            let bin = build.join("bin");
            let bin_arg = plain_path(&bin).to_string_lossy().into_owned();
            (
                vec![
                    PrepareStep {
                        program: "cmake".into(),
                        args: vec![
                            "-S".into(),
                            project_arg,
                            "-B".into(),
                            build_arg.clone(),
                            format!("-DCMAKE_RUNTIME_OUTPUT_DIRECTORY={bin_arg}"),
                            format!("-DCMAKE_RUNTIME_OUTPUT_DIRECTORY_DEBUG={bin_arg}"),
                        ],
                        skip_if_exists: Some(build.join("CMakeCache.txt")),
                    },
                    PrepareStep {
                        program: "cmake".into(),
                        args: vec![
                            "--build".into(),
                            build_arg,
                            "--target".into(),
                            name.clone(),
                            "--config".into(),
                            "Debug".into(),
                        ],
                        skip_if_exists: None,
                    },
                ],
                bin.join(executable_name(name)),
            )
        }
        BuildTarget::Meson(name) => (
            vec![
                PrepareStep {
                    program: "meson".into(),
                    args: vec!["setup".into(), build_arg.clone(), project_arg],
                    skip_if_exists: Some(build.join("meson-private").join("coredata.dat")),
                },
                PrepareStep {
                    program: "meson".into(),
                    args: vec!["compile".into(), "-C".into(), build_arg],
                    skip_if_exists: None,
                },
            ],
            build.join(executable_name(name)),
        ),
        BuildTarget::VisualStudio(target) => {
            // Forward slashes: MSBuild takes them, and a trailing backslash would escape the
            // closing quote of the argument. The output and the intermediate files both go to
            // the app's build folder: nothing is written inside the project.
            let slash = |path: &Path| plain_path(path).to_string_lossy().replace('\\', "/");
            let stem = target
                .file
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| target.name.clone());
            let program = msbuild()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| "MSBuild.exe".into());
            (
                vec![PrepareStep {
                    program,
                    args: vec![
                        plain_path(&target.file).to_string_lossy().into_owned(),
                        "/nologo".into(),
                        "/v:minimal".into(),
                        "/m".into(),
                        "/p:Configuration=Debug".into(),
                        format!("/p:Platform={}", target.platform),
                        format!("/p:OutDir={}/bin/", slash(build)),
                        format!("/p:IntDir={}/obj/{stem}/", slash(build)),
                    ],
                    skip_if_exists: None,
                }],
                build.join("bin").join(format!("{}.exe", target.name)),
            )
        }
    }
}

#[cfg(test)]
mod compiler_tests {
    use super::*;

    #[test]
    fn the_compiler_package_follows_the_distribution() {
        let release = |text: &str| linux_compiler_package(text);
        assert_eq!(
            release("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n"),
            Some("build-essential")
        );
        assert_eq!(
            release("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"),
            Some("build-essential")
        );
        assert_eq!(release("ID=fedora\n"), Some("gcc-c++"));
        assert_eq!(
            release("ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n"),
            Some("gcc-c++")
        );
        assert_eq!(release("ID=arch\n"), Some("base-devel"));
        assert_eq!(release("ID=manjaro\nID_LIKE=arch\n"), Some("base-devel"));
        assert_eq!(release("ID=alpine\n"), Some("build-base"));
        assert_eq!(
            release("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n"),
            Some("gcc-c++")
        );
        assert_eq!(release("ID=nixos\n"), None);
        assert_eq!(release(""), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_executables_of_cmake_and_meson_projects() {
        let cmake = "cmake_minimum_required(VERSION 3.20)\nproject(loja C)\nadd_executable(loja main.c util.c)\nadd_library(util STATIC util.c)\n";
        assert_eq!(cmake_executables(cmake), vec!["loja"]);
        let two = "add_executable(servidor s.c)\nADD_EXECUTABLE(cliente c.c)\n";
        assert_eq!(cmake_executables(two), vec!["servidor", "cliente"]);
        let imported =
            "add_executable(ferramenta IMPORTED)\nadd_executable(${PROJECT_NAME} main.c)\n";
        assert!(cmake_executables(imported).is_empty());

        let meson =
            "project('loja', 'c')\nexecutable('loja', 'main.c')\nshared_library('util', 'u.c')\n";
        assert_eq!(meson_executables(meson), vec!["loja"]);
        let lib_only = "project('x', 'c')\nshared_library('x', 'x.c')\n";
        assert!(meson_executables(lib_only).is_empty());
    }

    #[test]
    fn commented_out_targets_are_not_targets() {
        let cmake = "project(loja C)\n# add_executable(antigo old.c)\nadd_executable(loja main.c) # add_executable(outro o.c)\n#[[\nadd_executable(bloco b.c)\n]]\n#[==[ add_executable(igual e.c) ]==]\nmessage(\"# add_executable(texto t.c)\")\n";
        let cleaned = without_comments(cmake, true);
        assert_eq!(cmake_executables(&cleaned), vec!["loja"]);
        assert!(cleaned.contains("message(\""));
        assert!(!cleaned.contains("texto"));

        let meson = "project('loja', 'c')\n# executable('velho', 'v.c')\nexecutable('loja', 'main.c') # executable('x', 'x.c')\nmessage('# executable(\\'texto\\')')\n";
        assert_eq!(
            meson_executables(&without_comments(meson, false)),
            vec!["loja"]
        );

        // A real second target is still ambiguous.
        let two = "# add_executable(velho v.c)\nadd_executable(a a.c)\nadd_executable(b b.c)\n";
        assert_eq!(
            cmake_executables(&without_comments(two, true)),
            vec!["a", "b"]
        );
    }

    #[test]
    fn visual_studio_applications_come_from_the_vcxproj_or_the_solution() {
        let folder = std::env::temp_dir().join(format!("lcp-vs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("app")).unwrap();
        let application = |name: &str| {
            format!(
                "<Project><ItemGroup><ProjectConfiguration Include=\"Debug|x64\"/></ItemGroup><PropertyGroup><ConfigurationType>Application</ConfigurationType><TargetName>{name}</TargetName></PropertyGroup></Project>"
            )
        };
        let library = "<Project><ItemGroup><ProjectConfiguration Include=\"Debug|Win32\"/></ItemGroup><PropertyGroup><ConfigurationType>StaticLibrary</ConfigurationType></PropertyGroup></Project>";
        // One .vcxproj beside the folder: that application.
        fs::write(folder.join("loja.vcxproj"), application("loja")).unwrap();
        let found = visual_studio_applications(&folder);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "loja");
        assert_eq!(found[0].platform, "x64");
        // A solution decides: one application among its projects, a library is left out.
        fs::write(folder.join("app/servidor.vcxproj"), application("servidor")).unwrap();
        fs::write(folder.join("app/util.vcxproj"), library).unwrap();
        fs::write(
            folder.join("loja.sln"),
            "Project(\"{8BC9CEB8}\") = \"servidor\", \"app\\servidor.vcxproj\", \"{1}\"\nEndProject\nProject(\"{8BC9CEB8}\") = \"util\", \"app\\util.vcxproj\", \"{2}\"\nEndProject\n",
        )
        .unwrap();
        let found = visual_studio_applications(&folder);
        assert_eq!(
            found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["servidor"]
        );
        // Two applications in the solution: both listed, the caller does not pick.
        fs::write(
            folder.join("loja.sln"),
            "Project(\"{8BC9CEB8}\") = \"servidor\", \"app\\servidor.vcxproj\", \"{1}\"\nEndProject\nProject(\"{8BC9CEB8}\") = \"loja\", \"loja.vcxproj\", \"{2}\"\nEndProject\n",
        )
        .unwrap();
        assert_eq!(visual_studio_applications(&folder).len(), 2);
        // A library alone is no program.
        assert!(vcxproj_application(Path::new("x.vcxproj"), library).is_none());
        // A program only in Release (a library in Debug) is not chosen: the app builds Debug.
        let release_only = "<Project><ItemGroup><ProjectConfiguration Include=\"Debug|x64\"/><ProjectConfiguration Include=\"Release|x64\"/></ItemGroup><PropertyGroup Condition=\"'$(Configuration)|$(Platform)'=='Debug|x64'\" Label=\"Configuration\"><ConfigurationType>StaticLibrary</ConfigurationType></PropertyGroup><PropertyGroup Condition=\"'$(Configuration)|$(Platform)'=='Release|x64'\" Label=\"Configuration\"><ConfigurationType>Application</ConfigurationType></PropertyGroup></Project>";
        assert!(vcxproj_application(Path::new("r.vcxproj"), release_only).is_none());
        // Debug|x64 a library, Debug|Win32 a program: Win32 is built.
        let win32 = "<Project><ItemGroup><ProjectConfiguration Include=\"Debug|x64\"/><ProjectConfiguration Include=\"Debug|Win32\"/></ItemGroup><PropertyGroup Condition=\"'$(Configuration)|$(Platform)'=='Debug|x64'\"><ConfigurationType>DynamicLibrary</ConfigurationType></PropertyGroup><PropertyGroup Condition=\"'$(Configuration)|$(Platform)'=='Debug|Win32'\"><ConfigurationType>Application</ConfigurationType></PropertyGroup></Project>";
        assert_eq!(
            vcxproj_application(Path::new("w.vcxproj"), win32).map(|p| p.platform),
            Some("Win32".into())
        );
        // A name built from a macro falls back to the file name.
        let macro_name = "<Project><ItemGroup><ProjectConfiguration Include=\"Debug|Win32\"/></ItemGroup><PropertyGroup><ConfigurationType>Application</ConfigurationType><TargetName>$(ProjectName)_d</TargetName></PropertyGroup></Project>";
        let project = vcxproj_application(Path::new("C:/p/calc.vcxproj"), macro_name).unwrap();
        assert_eq!(project.name, "calc");
        assert_eq!(project.platform, "Win32");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn msbuild_builds_debug_into_the_apps_folder_and_runs_the_exe_from_bin() {
        let target = BuildTarget::VisualStudio(VisualStudioProject {
            file: PathBuf::from("P/loja.vcxproj"),
            name: "loja".into(),
            platform: "x64".into(),
        });
        let (steps, program) = build_plan(Path::new("P"), &target, Path::new("B"));
        assert_eq!(steps.len(), 1);
        let line = steps[0].args.join(" ");
        assert!(
            line.contains("/p:Configuration=Debug /p:Platform=x64"),
            "{line}"
        );
        assert!(line.contains("/p:OutDir=B/bin/"), "{line}");
        assert!(line.contains("/p:IntDir=B/obj/loja/"), "{line}");
        assert_eq!(program, Path::new("B").join("bin").join("loja.exe"));
        assert_eq!(target.name(), "loja");
    }

    #[test]
    fn the_build_folder_is_outside_the_project_and_stable() {
        let project = Path::new("C:/projetos/loja");
        let Some(build) = build_folder(project) else {
            return;
        };
        assert!(!build.starts_with(project));
        assert_eq!(build_folder(project), Some(build.clone()));
        assert_ne!(build_folder(Path::new("C:/projetos/outra")), Some(build));
    }

    #[test]
    fn cmake_configures_once_builds_the_target_and_runs_it_from_bin() {
        let build = Path::new("B");
        let (steps, program) =
            build_plan(Path::new("P"), &BuildTarget::CMake("loja".into()), build);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].program, "cmake");
        assert_eq!(steps[0].skip_if_exists, Some(build.join("CMakeCache.txt")));
        assert!(
            steps[1]
                .command_line()
                .contains("--build B --target loja --config Debug")
        );
        assert_eq!(program, build.join("bin").join(executable_name("loja")));

        let (steps, program) =
            build_plan(Path::new("P"), &BuildTarget::Meson("loja".into()), build);
        assert_eq!(steps[0].command_line(), "meson setup B P");
        assert_eq!(steps[1].command_line(), "meson compile -C B");
        assert_eq!(program, build.join(executable_name("loja")));
    }
}
