use localcodepilot_core::environments::{InstallationStep, InstallationStepKind};
#[cfg(target_os = "windows")]
use std::collections::HashSet;
use std::{
    env,
    ffi::{OsStr, OsString},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How long a program may take to answer its version. Some SDKs (Flutter, Kotlin) take
/// several seconds on the first run.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// What a program said when asked for its version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionAnswer {
    Version(String),
    TimedOut,
    Failed,
}

const NODE_LTS_PACKAGE_ID: &str = "OpenJS.NodeJS.LTS";
const BUN_PACKAGE_ID: &str = "Oven-sh.Bun";
const GO_PACKAGE_ID: &str = "GoLang.Go";
const DART_PACKAGE_ID: &str = "Google.DartSDK";
const BABASHKA_PACKAGE_ID: &str = "Babashka.Babashka";
const STACK_PACKAGE_ID: &str = "commercialhaskell.stack";
const ZIG_PACKAGE_ID: &str = "zig.zig";
/// Build tools of C/C++ projects (T028.02). The Meson installer brings Ninja with it.
pub const BUILD_TOOL_PACKAGES: [(&str, &str, &str); 2] = [
    ("cmake", "Kitware.CMake", "CMake"),
    ("meson", "mesonbuild.meson", "Meson"),
];

/// A language the app starts and installs from winget when its program is missing: the
/// programs that call for it, the packages in installation order (Erlang before Elixir), the
/// MSYS2 packages pacman adds after them (T086) and the program and arguments that confirm
/// it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguagePackage {
    pub language: &'static str,
    pub programs: &'static [&'static str],
    pub packages: &'static [(&'static str, &'static str)],
    /// What pacman installs in MSYS2 after the winget packages: a name to show and the
    /// packages.
    pub pacman: Option<(&'static str, &'static [&'static str])>,
    /// Other programs the installation brings and validates, such as the GCC that links
    /// Assembly.
    pub brings: &'static [&'static str],
    pub verify: (&'static str, &'static [&'static str]),
}

/// Languages installed from the program a project starts with (T085). The version is the
/// latest winget offers: these projects rarely pin one.
pub const LANGUAGE_PACKAGES: &[LanguagePackage] = &[
    LanguagePackage {
        language: "Ruby",
        programs: &["ruby", "bundle", "rackup"],
        packages: &[("RubyInstallerTeam.RubyWithDevKit.3.4", "Ruby")],
        pacman: None,
        brings: &[],
        verify: ("ruby", &["--version"]),
    },
    LanguagePackage {
        language: "Julia",
        programs: &["julia"],
        packages: &[("Julialang.Julia", "Julia")],
        pacman: None,
        brings: &[],
        verify: ("julia", &["--version"]),
    },
    LanguagePackage {
        language: "Perl",
        programs: &["perl"],
        packages: &[("StrawberryPerl.StrawberryPerl", "Strawberry Perl")],
        pacman: None,
        brings: &[],
        verify: ("perl", &["-v"]),
    },
    LanguagePackage {
        language: "R",
        programs: &["Rscript", "R"],
        packages: &[("RProject.R", "R")],
        pacman: None,
        brings: &[],
        verify: ("Rscript", &["--version"]),
    },
    LanguagePackage {
        language: "Lua",
        programs: &["lua"],
        packages: &[("DEVCOM.Lua", "Lua")],
        pacman: None,
        brings: &[],
        verify: ("lua", &["-v"]),
    },
    LanguagePackage {
        language: "Deno",
        programs: &["deno"],
        packages: &[("DenoLand.Deno", "Deno")],
        pacman: None,
        brings: &[],
        verify: ("deno", &["--version"]),
    },
    LanguagePackage {
        language: "Elixir",
        programs: &["elixir", "mix", "iex"],
        packages: &[
            ("Erlang.ErlangOTP", "Erlang/OTP"),
            ("Elixir.Elixir", "Elixir"),
        ],
        pacman: None,
        brings: &[],
        verify: ("elixir", &["-e", "IO.puts(System.version())"]),
    },
    LanguagePackage {
        language: "Swift",
        programs: &["swift"],
        packages: &[("Swift.Toolchain", "Swift")],
        pacman: None,
        brings: &[],
        verify: ("swift", &["--version"]),
    },
    LanguagePackage {
        language: "Scala",
        programs: &["sbt"],
        packages: &[("sbt.sbt", "sbt")],
        pacman: None,
        brings: &[],
        verify: ("sbt", &["--script-version"]),
    },
    // Compiled from one file (T086). GnuCOBOL, gfortran and NASM have no winget package of
    // their own: they come from MSYS2's UCRT64 environment, with the GCC they call.
    LanguagePackage {
        language: "COBOL",
        programs: &["cobc"],
        packages: &[(MSYS2_PACKAGE_ID, "MSYS2")],
        pacman: Some((
            "GnuCOBOL",
            &[
                "mingw-w64-ucrt-x86_64-gnucobol",
                "mingw-w64-ucrt-x86_64-gcc",
            ],
        )),
        brings: &[],
        verify: ("cobc", &["--version"]),
    },
    LanguagePackage {
        language: "Fortran",
        programs: &["gfortran"],
        packages: &[(MSYS2_PACKAGE_ID, "MSYS2")],
        pacman: Some(("gfortran", &["mingw-w64-ucrt-x86_64-gcc-fortran"])),
        brings: &[],
        verify: ("gfortran", &["--version"]),
    },
    LanguagePackage {
        language: "Pascal",
        programs: &["fpc"],
        packages: &[("FreePascal.FreePascalCompiler", "Free Pascal")],
        pacman: None,
        brings: &[],
        verify: ("fpc", &["-iV"]),
    },
    LanguagePackage {
        language: "Assembly",
        programs: &["nasm"],
        packages: &[(MSYS2_PACKAGE_ID, "MSYS2")],
        pacman: Some((
            "NASM e GCC",
            &["mingw-w64-ucrt-x86_64-nasm", "mingw-w64-ucrt-x86_64-gcc"],
        )),
        brings: &["gcc"],
        verify: ("nasm", &["-v"]),
    },
    // T087. Racket is left out while its winget package does not match its installer's hash
    // (2026-12-25): the app starts Racket projects and says to install the language.
    LanguagePackage {
        language: "Common Lisp",
        programs: &["sbcl"],
        packages: &[("SBCL.SBCL", "SBCL")],
        pacman: None,
        brings: &[],
        verify: ("sbcl", &["--version"]),
    },
    LanguagePackage {
        language: "D",
        programs: &["dmd"],
        packages: &[("Dlang.DMD", "DMD")],
        pacman: None,
        brings: &[],
        verify: ("dmd", &["--version"]),
    },
    LanguagePackage {
        language: "Nim",
        programs: &["nim"],
        packages: &[(MSYS2_PACKAGE_ID, "MSYS2")],
        pacman: Some((
            "Nim e GCC",
            &["mingw-w64-ucrt-x86_64-nim", "mingw-w64-ucrt-x86_64-gcc"],
        )),
        brings: &["gcc"],
        verify: ("nim", &["--version"]),
    },
    LanguagePackage {
        language: "OCaml",
        programs: &["ocaml"],
        packages: &[(MSYS2_PACKAGE_ID, "MSYS2")],
        pacman: Some(("OCaml", &["mingw-w64-ucrt-x86_64-ocaml"])),
        brings: &[],
        verify: ("ocaml", &["-version"]),
    },
    LanguagePackage {
        language: "Ada",
        programs: &["gnatmake"],
        packages: &[(MSYS2_PACKAGE_ID, "MSYS2")],
        pacman: Some(("GNAT", &["mingw-w64-ucrt-x86_64-gcc-ada"])),
        brings: &[],
        verify: ("gnatmake", &["--version"]),
    },
    LanguagePackage {
        language: "Erlang",
        programs: &["escript", "erl"],
        packages: &[("Erlang.ErlangOTP", "Erlang/OTP")],
        pacman: None,
        brings: &[],
        verify: (
            "erl",
            &[
                "-noshell",
                "-eval",
                "io:format(\"~s~n\", [erlang:system_info(otp_release)]), halt().",
            ],
        ),
    },
    LanguagePackage {
        language: "Prolog",
        programs: &["swipl"],
        packages: &[("SWI-Prolog.SWI-Prolog", "SWI-Prolog")],
        pacman: None,
        brings: &[],
        verify: ("swipl", &["--version"]),
    },
    LanguagePackage {
        language: "Groovy",
        programs: &["groovy"],
        packages: &[
            ("Microsoft.OpenJDK.21", "Java 21"),
            ("Apache.Groovy.5", "Groovy"),
        ],
        pacman: None,
        brings: &[],
        verify: ("groovy", &["--version"]),
    },
];

const MSYS2_PACKAGE_ID: &str = "MSYS2.MSYS2";

/// MSYS2's shell where winget installs it. A login shell sets MSYS2 up on its first run
/// before pacman runs.
pub const MSYS2_BASH: &str = r"C:\msys64\usr\bin\bash.exe";

/// What MSYS2 tools need outside the MSYS2 shell (T086, T087), from the folders next to the
/// program found, unless the user set them. Built for MSYS2, they look for their files under a
/// POSIX path such as `/ucrt64/lib`: GnuCOBOL its configuration and copybooks (and it calls
/// the first `gcc` in `PATH`, which may be another MinGW without `libcob.h`), the OCaml
/// toplevel its standard library ("Unbound module Stdlib").
pub fn tool_environment(program: &Path) -> Vec<(&'static str, PathBuf)> {
    let Some(root) = program.parent().and_then(Path::parent) else {
        return Vec::new();
    };
    let stem = program
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let candidates = match stem.as_str() {
        "cobc" => {
            let share = root.join("share").join("gnucobol");
            let gcc = root
                .join("bin")
                .join(if cfg!(windows) { "gcc.exe" } else { "gcc" });
            vec![
                ("COB_CONFIG_DIR", share.join("config")),
                ("COB_COPY_DIR", share.join("copy")),
                ("COB_CC", gcc),
            ]
        }
        "ocaml" | "ocamlc" | "ocamlopt" => vec![("OCAMLLIB", root.join("lib").join("ocaml"))],
        _ => Vec::new(),
    };
    candidates
        .into_iter()
        .filter(|(name, path)| env::var_os(name).is_none() && path.exists())
        .collect()
}

/// Installs MSYS2 packages with pacman (T086). `--needed` keeps what is already there.
pub fn pacman_step(name: &str, packages: &[&str], working_directory: &Path) -> InstallationStep {
    InstallationStep {
        label: format!("Instalar {name}"),
        detail: format!("Pacotes do MSYS2: {}", packages.join(", ")),
        source: Some("MSYS2 · pacman".into()),
        requires_elevation: false,
        kind: InstallationStepKind::Command {
            program: MSYS2_BASH.into(),
            args: vec![
                "-lc".into(),
                format!(
                    "pacman -S --noconfirm --needed --refresh {}",
                    packages.join(" ")
                ),
            ],
            working_directory: working_directory.to_path_buf(),
        },
    }
}

/// The language package a missing program calls for, if the app installs it.
pub fn language_package_for(program: &str) -> Option<&'static LanguagePackage> {
    LANGUAGE_PACKAGES
        .iter()
        .find(|package| package.programs.contains(&program))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramInventory {
    pub command: String,
    pub path: PathBuf,
    pub version: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WindowsWingetProvider;

impl WindowsWingetProvider {
    pub fn is_available(&self) -> bool {
        find_executable("winget", None).is_some()
    }

    pub fn resolve_node_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        self.resolve_package_installation(
            NODE_LTS_PACKAGE_ID,
            "Node.js",
            version_constraint,
            working_directory,
            matches,
        )
    }

    pub fn resolve_bun_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
    ) -> Result<InstallationStep, String> {
        self.resolve_package_installation(
            BUN_PACKAGE_ID,
            "Bun",
            version_constraint,
            working_directory,
            version_matches,
        )
    }

    pub fn resolve_go_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        self.resolve_package_installation(
            GO_PACKAGE_ID,
            "Go",
            version_constraint,
            working_directory,
            matches,
        )
    }

    /// Babashka runs Clojure `deps.edn` projects with its built-in Clojure CLI.
    pub fn resolve_babashka_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        self.resolve_package_installation(
            BABASHKA_PACKAGE_ID,
            "Babashka (Clojure)",
            version_constraint,
            working_directory,
            matches,
        )
    }

    /// Stack builds Haskell projects and downloads the GHC each one asks for.
    pub fn resolve_stack_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        self.resolve_package_installation(
            STACK_PACKAGE_ID,
            "Haskell Stack",
            version_constraint,
            working_directory,
            matches,
        )
    }

    pub fn resolve_zig_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        self.resolve_package_installation(
            ZIG_PACKAGE_ID,
            "Zig",
            version_constraint,
            working_directory,
            matches,
        )
    }

    /// The installation steps of a language the app installs from winget (T085), one per
    /// package, each with the latest version winget offers.
    pub fn resolve_language_installation(
        &self,
        package: &LanguagePackage,
        working_directory: &Path,
    ) -> Result<Vec<InstallationStep>, String> {
        let mut steps = package
            .packages
            .iter()
            .map(|(package_id, display_name)| {
                self.resolve_package_installation(
                    package_id,
                    display_name,
                    "a versão mais recente",
                    working_directory,
                    |_, _| Some(true),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some((name, packages)) = package.pacman {
            steps.push(pacman_step(name, packages, working_directory));
        }
        Ok(steps)
    }

    /// The latest CMake or Meson from winget, for a C/C++ project that compiles before it
    /// runs (T028.02).
    pub fn resolve_build_tool_installation(
        &self,
        program: &str,
        working_directory: &Path,
    ) -> Result<InstallationStep, String> {
        let (_, package_id, display_name) = BUILD_TOOL_PACKAGES
            .iter()
            .find(|(name, ..)| *name == program)
            .ok_or_else(|| format!("Não há pacote conhecido para {program}"))?;
        self.resolve_package_installation(
            package_id,
            display_name,
            "a versão mais recente",
            working_directory,
            |_, _| Some(true),
        )
    }

    pub fn resolve_dart_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        self.resolve_package_installation(
            DART_PACKAGE_ID,
            "Dart SDK",
            version_constraint,
            working_directory,
            matches,
        )
    }

    pub fn resolve_python_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        let version = [(3, 14), (3, 13), (3, 12), (3, 11), (3, 10)]
            .into_iter()
            .find(|(major, minor)| {
                matches(version_constraint, &format!("{major}.{minor}.0")).unwrap_or(true)
            })
            .ok_or_else(|| {
                format!(
                    "Nenhuma versão Python aprovada atende a {version_constraint} (suportadas: 3.10 a 3.14)"
                )
            })?;
        let package_id = match version {
            (3, 10) => "Python.Python.3.10",
            (3, 11) => "Python.Python.3.11",
            (3, 12) => "Python.Python.3.12",
            (3, 13) => "Python.Python.3.13",
            (3, 14) => "Python.Python.3.14",
            _ => {
                return Err(format!(
                    "A versão Python {}.{} ainda não possui um pacote aprovado no LocalCodePilot",
                    version.0, version.1
                ));
            }
        };
        self.resolve_package_installation(
            package_id,
            "Python",
            version_constraint,
            working_directory,
            matches,
        )
    }

    pub fn resolve_java_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        let major = [25, 21, 17]
            .into_iter()
            .find(|major| matches(version_constraint, &format!("{major}.0.0")).unwrap_or(true))
            .ok_or_else(|| {
                format!(
                    "Nenhum JDK aprovado atende a {version_constraint} (suportados: 17, 21 e 25)"
                )
            })?;
        let package_id = match major {
            17 => "Microsoft.OpenJDK.17",
            21 => "Microsoft.OpenJDK.21",
            25 => "Microsoft.OpenJDK.25",
            _ => {
                return Err(format!(
                    "O JDK {major} ainda não possui um pacote aprovado no LocalCodePilot"
                ));
            }
        };
        self.resolve_package_installation(
            package_id,
            "Microsoft OpenJDK",
            version_constraint,
            working_directory,
            matches,
        )
    }

    pub fn resolve_php_installation(
        &self,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        let version = [(8, 5), (8, 4), (8, 3), (8, 2), (8, 1)]
            .into_iter()
            .find(|(major, minor)| {
                matches(version_constraint, &format!("{major}.{minor}.0")).unwrap_or(true)
            })
            .ok_or_else(|| {
                format!(
                    "Nenhuma versão PHP aprovada atende a {version_constraint} (suportadas: 8.1 a 8.5)"
                )
            })?;
        let package_id = match version {
            (8, 1) => "PHP.PHP.8.1",
            (8, 2) => "PHP.PHP.8.2",
            (8, 3) => "PHP.PHP.8.3",
            (8, 4) => "PHP.PHP.8.4",
            (8, 5) => "PHP.PHP.8.5",
            _ => {
                return Err(format!(
                    "A versão PHP {}.{} ainda não possui um pacote aprovado no LocalCodePilot",
                    version.0, version.1
                ));
            }
        };
        self.resolve_package_installation(
            package_id,
            "PHP",
            version_constraint,
            working_directory,
            matches,
        )
    }

    fn resolve_package_installation(
        &self,
        package_id: &str,
        display_name: &str,
        version_constraint: &str,
        working_directory: &Path,
        matches: impl Fn(&str, &str) -> Option<bool>,
    ) -> Result<InstallationStep, String> {
        if !cfg!(target_os = "windows") {
            return Err(
                "A instalação automática com winget está disponível apenas no Windows".into(),
            );
        }
        if !self.is_available() {
            return Err(
                "O winget não foi encontrado. Atualize ou instale o App Installer da Microsoft Store."
                    .into(),
            );
        }

        let mut command = Command::new("winget");
        command.args([
            "show",
            "--id",
            package_id,
            "--exact",
            "--versions",
            "--source",
            "winget",
            "--accept-source-agreements",
            "--disable-interactivity",
        ]);
        configure_background_command(&mut command);
        let output = command.output().map_err(|error| {
            format!("Não foi possível consultar versões do {display_name}: {error}")
        })?;
        if !output.status.success() {
            return Err(format!(
                "O winget não conseguiu consultar o pacote {package_id}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let versions = parse_winget_versions(&String::from_utf8_lossy(&output.stdout));
        let selected = versions
            .iter()
            .find(|version| matches(version_constraint, version).unwrap_or(true))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "O winget não oferece uma versão de {display_name} compatível com {version_constraint}"
                )
            })?;

        Ok(package_installation_step(
            package_id,
            display_name,
            working_directory,
            version_constraint,
            &selected,
        ))
    }
}

pub fn inspect_program(
    program: &str,
    version_args: &[&str],
    path: Option<&OsStr>,
) -> Option<ProgramInventory> {
    let executable = find_executable(program, path)?;
    let VersionAnswer::Version(version) =
        read_version(&executable, version_args, path, VERSION_TIMEOUT)
    else {
        return None;
    };
    Some(ProgramInventory {
        command: program.to_owned(),
        path: executable,
        version,
    })
}

/// Runs `executable` with `version_args`, without a shell (`.bat` and `.cmd` go through
/// `cmd.exe`, as Windows requires), and returns the first line it prints. A program that does not answer within
/// `timeout` is stopped.
pub fn read_version(
    executable: &Path,
    version_args: &[&str],
    path: Option<&OsStr>,
    timeout: Duration,
) -> VersionAnswer {
    read_version_in(executable, version_args, path, timeout, &env::temp_dir())
}

/// The temporary folder is the working directory of every version query: whatever a
/// program writes to its current folder (the Erlang VM writes `erl_crash.dump` when it
/// fails to boot) never lands in the folder the app was opened from. Without a usable
/// temporary folder nothing runs, rather than falling back to that folder.
fn read_version_in(
    executable: &Path,
    version_args: &[&str],
    path: Option<&OsStr>,
    timeout: Duration,
    working_directory: &Path,
) -> VersionAnswer {
    if !working_directory.is_dir() {
        return VersionAnswer::Failed;
    }
    // Batch files included: the standard library runs them through cmd.exe and quotes them.
    let mut command = Command::new(localcodepilot_core::paths::plain_path(executable));
    command
        .args(version_args)
        .current_dir(working_directory)
        // Only for this child: the Erlang VM (Elixir, Erlang) skips its crash dump.
        .env("ERL_CRASH_DUMP_SECONDS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    configure_background_command(&mut command);
    let Ok(mut child) = command.spawn() else {
        return VersionAnswer::Failed;
    };
    let read = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(stream) = stream {
                let _ = stream.take(65_536).read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|stream| Box::new(stream) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|stream| Box::new(stream) as Box<dyn Read + Send>),
    );
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = crate::ports::terminate_process_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return VersionAnswer::TimedOut;
            }
            Err(_) => return VersionAnswer::Failed,
        }
    };
    let output = stdout.join().unwrap_or_default() + "\n" + &stderr.join().unwrap_or_default();
    if !status.success() {
        return VersionAnswer::Failed;
    }
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map_or(VersionAnswer::Failed, |line| {
            VersionAnswer::Version(line.to_owned())
        })
}

pub fn find_executable(program: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    let program_path = Path::new(program);
    if program_path.components().count() > 1 {
        return executable_candidate(program_path).then(|| program_path.to_path_buf());
    }

    let search_path = path.map(OsString::from).or_else(|| env::var_os("PATH"))?;
    for directory in env::split_paths(&search_path) {
        let candidate = directory.join(program);
        if (cfg!(not(target_os = "windows")) || candidate.extension().is_some())
            && executable_candidate(&candidate)
        {
            return Some(resolve_dart_launcher(program, candidate));
        }
        #[cfg(target_os = "windows")]
        if candidate.extension().is_none() {
            let extensions = env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
            for extension in extensions.to_string_lossy().split(';') {
                let extension = extension.trim().trim_start_matches('.');
                let candidate = candidate.with_extension(extension);
                if !extension.is_empty() && executable_candidate(&candidate) {
                    return Some(resolve_dart_launcher(program, candidate));
                }
            }
        }
    }
    None
}

fn resolve_dart_launcher(program: &str, candidate: PathBuf) -> PathBuf {
    if (program.eq_ignore_ascii_case("dart") || program.eq_ignore_ascii_case("dart.bat"))
        && let Some(bin) = candidate.parent()
    {
        let sdk = bin
            .join("cache")
            .join("dart-sdk")
            .join("bin")
            .join("dart.exe");
        if executable_candidate(&sdk) {
            return sdk;
        }
    }
    candidate
}

pub fn refreshed_environment_path() -> Result<OsString, String> {
    #[cfg(target_os = "windows")]
    {
        let script = concat!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8;",
            "$machine=[Environment]::GetEnvironmentVariable('Path','Machine');",
            "$user=[Environment]::GetEnvironmentVariable('Path','User');",
            // Variables an installer just created (GROOVY_HOME for %GROOVY_HOME%\bin) are not in
            // this process yet: without them the PATH keeps the literal reference (T087).
            "foreach($scope in 'Machine','User'){$vars=[Environment]::GetEnvironmentVariables($scope);",
            "foreach($name in $vars.Keys){if($name -ne 'Path' -and -not [Environment]::GetEnvironmentVariable($name,'Process')){",
            "[Environment]::SetEnvironmentVariable($name,$vars[$name],'Process')}}};",
            "[Environment]::ExpandEnvironmentVariables(($machine,$user -join ';'))"
        );
        let mut command = Command::new("powershell.exe");
        command.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ]);
        configure_background_command(&mut command);
        let output = command
            .output()
            .map_err(|error| format!("Não foi possível atualizar o PATH: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "Não foi possível atualizar o PATH: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let refreshed = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let merged = merge_paths(Some(OsString::from(refreshed)), env::var_os("PATH"))?;
        let mut dart_paths = Vec::new();
        for base in [
            env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Microsoft/WinGet/Packages")),
            env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("WinGet/Packages")),
        ]
        .into_iter()
        .flatten()
        {
            if let Ok(entries) = std::fs::read_dir(base) {
                for entry in entries.flatten() {
                    if entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("Google.DartSDK_")
                    {
                        let bin = entry.path().join("dart-sdk/bin");
                        if executable_candidate(&bin.join("dart.exe")) {
                            dart_paths.push(bin);
                        }
                    }
                }
            }
        }
        let dart_path = env::join_paths(dart_paths)
            .map_err(|error| format!("PATH do Dart inválido: {error}"))?;
        let merged = merge_paths(Some(dart_path), Some(merged))?;
        let merged = merge_paths(managed_bin_directory().map(OsString::from), Some(merged))?;
        let install_dirs = env::join_paths(crate::languages::existing_install_dirs())
            .map_err(|error| format!("Pastas de instalação inválidas: {error}"))?;
        merge_paths(Some(merged), Some(install_dirs))
    }

    #[cfg(not(target_os = "windows"))]
    env::var_os("PATH").ok_or_else(|| "A variável PATH não está disponível".into())
}

pub fn managed_bin_directory() -> Option<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("APPDATA"))
            .map(PathBuf::from)
    } else {
        env::var_os("HOME").map(|home| PathBuf::from(home).join(".local"))
    }?;
    Some(base.join("LocalCodePilot").join("bin"))
}

fn package_installation_step(
    package_id: &str,
    display_name: &str,
    working_directory: &Path,
    version_constraint: &str,
    selected_version: &str,
) -> InstallationStep {
    InstallationStep {
        label: format!("Instalar {display_name} {selected_version}"),
        detail: format!("Versão compatível com {version_constraint}"),
        source: Some(format!("winget · {package_id}")),
        requires_elevation: true,
        kind: InstallationStepKind::Command {
            program: "winget".into(),
            args: vec![
                "install".into(),
                "--id".into(),
                package_id.into(),
                "--exact".into(),
                "--version".into(),
                selected_version.into(),
                "--source".into(),
                "winget".into(),
                "--accept-package-agreements".into(),
                "--accept-source-agreements".into(),
                "--disable-interactivity".into(),
            ],
            working_directory: working_directory.to_path_buf(),
        },
    }
}

fn version_matches(constraint: &str, candidate: &str) -> Option<bool> {
    let constraint = constraint.trim().trim_start_matches(['v', 'V']);
    if matches!(
        constraint.to_ascii_lowercase().as_str(),
        "latest" | "stable" | "*"
    ) {
        return None;
    }
    let requested = constraint
        .split(['-', '+'])
        .next()?
        .split('.')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let candidate = candidate
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?
        .split('.')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some(
        candidate.len() >= requested.len()
            && candidate
                .iter()
                .zip(&requested)
                .all(|(candidate, requested)| candidate == requested),
    )
}

fn parse_winget_versions(output: &str) -> Vec<String> {
    let mut versions = output
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.chars()
                .next()
                .is_some_and(|value| value.is_ascii_digit())
        })
        .filter_map(|line| line.split_whitespace().next())
        // RubyInstaller numbers its builds after a hyphen ("3.4.13-1").
        .filter(|value| {
            value
                .chars()
                .all(|character| character.is_ascii_digit() || matches!(character, '.' | '-'))
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    versions.sort_by_key(|value| std::cmp::Reverse(version_components(value)));
    versions.dedup();
    versions
}

fn version_components(value: &str) -> Vec<u64> {
    value
        .split(['.', '-'])
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

#[cfg(target_os = "windows")]
fn merge_paths(first: Option<OsString>, second: Option<OsString>) -> Result<OsString, String> {
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for value in [first, second].into_iter().flatten() {
        for path in env::split_paths(&value) {
            let key = path.to_string_lossy().to_ascii_lowercase();
            if !key.is_empty() && seen.insert(key) {
                paths.push(path);
            }
        }
    }
    env::join_paths(paths).map_err(|error| format!("Não foi possível montar o PATH: {error}"))
}

fn executable_candidate(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

pub fn configure_background_command(_command: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        _command.creation_flags(CREATE_NO_WINDOW);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_candidate_accepts_only_executable_files() {
        let directory =
            env::temp_dir().join(format!("lcp executable candidate {}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("qa-tool");
        std::fs::write(&file, "conteudo").unwrap();

        assert!(!executable_candidate(&directory.join("nao-existe")));
        assert!(!executable_candidate(&directory));
        #[cfg(not(unix))]
        assert!(executable_candidate(&file));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(!executable_candidate(&file));
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(executable_candidate(&file));
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[cfg(target_os = "windows")]
    #[test]
    fn prefers_windows_launcher_over_extensionless_unix_script() {
        let directory = env::temp_dir().join(format!("lcp npm launcher {}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("qa-npm"), "#!/bin/sh\necho unix").unwrap();
        std::fs::write(directory.join("qa-npm.cmd"), "@echo off\r\necho 10.0.0\r\n").unwrap();
        let path = env::join_paths([&directory]).unwrap();
        assert_eq!(
            find_executable("qa-npm", Some(&path)).map(|path| std::fs::canonicalize(path).unwrap()),
            Some(std::fs::canonicalize(directory.join("qa-npm.cmd")).unwrap())
        );
        assert_eq!(
            inspect_program("qa-npm", &["--version"], Some(&path))
                .unwrap()
                .version,
            "10.0.0"
        );
        std::fs::remove_file(directory.join("qa-npm.cmd")).unwrap();
        assert_eq!(find_executable("qa-npm", Some(&path)), None);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn uses_flutter_embedded_dart_without_bootstrapping_flutter() {
        let root = env::temp_dir().join(format!("lcp-flutter-dart-{}", std::process::id()));
        let bin = root.join("bin");
        let sdk = bin.join("cache/dart-sdk/bin/dart.exe");
        std::fs::create_dir_all(sdk.parent().unwrap()).unwrap();
        std::fs::write(&sdk, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sdk, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(resolve_dart_launcher("dart", bin.join("dart.bat")), sdk);
        assert_eq!(
            resolve_dart_launcher("flutter", bin.join("flutter.bat")),
            bin.join("flutter.bat")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn inspects_batch_runtime_in_a_path_with_spaces() {
        let directory = env::temp_dir().join(format!("lcp batch runtime {}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("qa-runtime.bat"),
            "@echo off\r\necho Dart SDK version: 3.13.4\r\n",
        )
        .unwrap();
        let path = env::join_paths([&directory]).unwrap();
        let inventory = inspect_program("qa-runtime.bat", &["--version"], Some(&path)).unwrap();
        assert_eq!(inventory.version, "Dart SDK version: 3.13.4");
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// A stand-in launcher that prints its working folder and the crash-dump variable,
    /// in a folder whose name has spaces (like `elixir.bat` under Program Files).
    fn reporting_launcher(directory: &Path) -> PathBuf {
        std::fs::create_dir_all(directory).unwrap();
        if cfg!(target_os = "windows") {
            let script = directory.join("qa-elixir.bat");
            std::fs::write(
                &script,
                "@echo off\r\necho %CD%^|%ERL_CRASH_DUMP_SECONDS%\r\n",
            )
            .unwrap();
            script
        } else {
            let script = directory.join("qa-elixir");
            std::fs::write(
                &script,
                "#!/bin/sh\necho \"$(pwd)|$ERL_CRASH_DUMP_SECONDS\"\n",
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            script
        }
    }

    #[test]
    fn version_queries_run_in_the_temporary_folder_without_erlang_crash_dumps() {
        let root = env::temp_dir().join(format!("lcp version query {}", std::process::id()));
        let launcher = reporting_launcher(&root.join("bin com espaço"));
        let work = root.join("pasta temporaria");
        std::fs::create_dir_all(&work).unwrap();
        let VersionAnswer::Version(line) =
            read_version_in(&launcher, &["--version"], None, VERSION_TIMEOUT, &work)
        else {
            panic!("the stand-in launcher did not answer");
        };
        let (folder, dump_seconds) = line.rsplit_once('|').unwrap();
        assert_eq!(
            std::fs::canonicalize(folder.trim()).unwrap(),
            std::fs::canonicalize(&work).unwrap()
        );
        assert_eq!(dump_seconds.trim(), "0");
        // Only the child got the variable.
        assert!(env::var_os("ERL_CRASH_DUMP_SECONDS").is_none());
        // The public entry point uses the system temporary folder.
        let VersionAnswer::Version(line) =
            read_version(&launcher, &["--version"], None, VERSION_TIMEOUT)
        else {
            panic!("the stand-in launcher did not answer");
        };
        let (folder, _) = line.rsplit_once('|').unwrap();
        assert_eq!(
            std::fs::canonicalize(folder.trim()).unwrap(),
            std::fs::canonicalize(env::temp_dir()).unwrap()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn without_a_usable_temporary_folder_the_query_fails_and_runs_nothing() {
        let root = env::temp_dir().join(format!("lcp version missing {}", std::process::id()));
        let launcher = reporting_launcher(&root.join("bin"));
        let missing = root.join("nao existe");
        assert_eq!(
            read_version_in(&launcher, &["--version"], None, VERSION_TIMEOUT, &missing),
            VersionAnswer::Failed
        );
        assert!(!missing.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_and_orders_winget_versions() {
        let output =
            "Found Node.js (LTS) [OpenJS.NodeJS.LTS]\nVersion\n-------\n22.12.0\n24.1.0\n20.18.1\n";
        assert_eq!(
            parse_winget_versions(output),
            ["24.1.0", "22.12.0", "20.18.1"]
        );
        // RubyInstaller builds: the number after the hyphen orders them too.
        assert_eq!(
            parse_winget_versions(
                "Version
-------
3.4.6-1
3.4.13-1
3.4.4-2
"
            ),
            ["3.4.13-1", "3.4.6-1", "3.4.4-2"]
        );
    }

    #[test]
    fn builds_an_exact_trusted_node_installation() {
        let step = package_installation_step(
            NODE_LTS_PACKAGE_ID,
            "Node.js",
            Path::new("project"),
            ">=20 <23",
            "22.12.0",
        );
        assert!(step.requires_elevation);
        assert_eq!(step.source.as_deref(), Some("winget · OpenJS.NodeJS.LTS"));
        let InstallationStepKind::Command { program, args, .. } = step.kind else {
            panic!("expected command step");
        };
        assert_eq!(program, "winget");
        assert!(
            args.windows(2)
                .any(|values| values == ["--version", "22.12.0"])
        );
        assert!(args.contains(&"--disable-interactivity".to_owned()));
    }

    #[test]
    fn matches_an_explicit_bun_version_without_upgrading_it() {
        assert_eq!(version_matches("1.3.0", "1.3.0"), Some(true));
        assert_eq!(version_matches("1.3.0", "1.4.2"), Some(false));
        assert_eq!(version_matches("latest", "1.4.2"), None);
    }
}
