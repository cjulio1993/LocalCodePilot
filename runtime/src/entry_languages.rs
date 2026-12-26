//! Languages a project starts by running one file or one standard command (T028.01): Perl,
//! Lua, R (Shiny apps as sites), Julia, Haskell with only Cabal and Clojure with Leiningen.
//! Only an unequivocal entry is used; with several candidates the app asks for the command
//! and says why, and with none it says that nothing to start was found. COBOL, Fortran,
//! Pascal and Assembly compile that one file in the app's build folder and run it (T086).

use super::push_process;
use localcodepilot_core::{
    paths::plain_path,
    ports::Port,
    processes::{PrepareStep, ProjectProcess},
    projects::Project,
    runtimes::RuntimeKind,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Port of a Shiny app started by the app (Shiny's own default is random).
const SHINY_PORT: u16 = 3838;

/// The entry of a language that runs one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    One(String),
    /// More than one plausible file: the app does not pick one. Holds the candidates.
    Many(Vec<String>),
    None,
}

/// The file to run: one of `preferred` when exactly one exists, otherwise the only file with
/// one of `extensions` in the folder.
pub fn entry_file(folder: &Path, extensions: &[&str], preferred: &[&str]) -> Entry {
    let files = root_files(folder);
    let found = preferred
        .iter()
        .filter(|name| files.iter().any(|file| file == *name))
        .collect::<Vec<_>>();
    match found.as_slice() {
        [one] => return Entry::One((**one).to_owned()),
        [_, _, ..] => return Entry::Many(found.iter().map(|name| (**name).to_owned()).collect()),
        [] => {}
    }
    let candidates = files
        .iter()
        .filter(|file| {
            Path::new(file).extension().is_some_and(|extension| {
                extensions
                    .iter()
                    .any(|wanted| extension.eq_ignore_ascii_case(wanted))
            })
        })
        .collect::<Vec<_>>();
    match candidates.as_slice() {
        [one] => Entry::One((*one).clone()),
        [] => Entry::None,
        _ => Entry::Many(candidates.into_iter().cloned().collect()),
    }
}

fn root_files(folder: &Path) -> Vec<String> {
    let mut files = fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// Executables declared in the only `.cabal` file of a Cabal project (no `stack.yaml`).
fn cabal_entry(folder: &Path) -> Entry {
    if folder.join("stack.yaml").is_file() {
        return Entry::None;
    }
    let cabal_files = root_files(folder)
        .into_iter()
        .filter(|file| file.to_ascii_lowercase().ends_with(".cabal"))
        .collect::<Vec<_>>();
    let [cabal] = cabal_files.as_slice() else {
        return if cabal_files.is_empty() {
            Entry::None
        } else {
            Entry::Many(cabal_files)
        };
    };
    let Ok(contents) = fs::read_to_string(folder.join(cabal)) else {
        return Entry::None;
    };
    let executables = contents
        .lines()
        .filter_map(|line| {
            let rest = line.to_ascii_lowercase();
            rest.strip_prefix("executable")
                .filter(|rest| rest.starts_with(char::is_whitespace))
                .map(|rest| format!("executable {}", rest.trim()))
        })
        .collect::<Vec<_>>();
    match executables.len() {
        0 => Entry::None,
        1 => Entry::One("cabal run".into()),
        _ => Entry::Many(executables),
    }
}

/// C/C++ with CMake, Meson or Visual Studio: the only executable target (T028.02, T033.01);
/// otherwise a Makefile's `run` target on macOS and Linux (T033.02).
fn cpp_entry(folder: &Path) -> Entry {
    let targets = crate::build_languages::build_targets(folder);
    let names = targets
        .iter()
        .map(|target| target.name().to_owned())
        .collect::<Vec<_>>();
    match names.as_slice() {
        [] if cfg!(windows) => Entry::None,
        [] => match makefile_run(folder) {
            MakeRun::One { .. } => Entry::One("make run".into()),
            MakeRun::Ambiguous(candidates) => Entry::Many(candidates),
            MakeRun::None => Entry::None,
        },
        [one] => Entry::One(one.clone()),
        _ => Entry::Many(names),
    }
}

/// A Makefile's `run` target on macOS and Linux (Windows has no make of its own: a task of its
/// own, decided by the founder). Only an unequivocal `run` counts: the app does not guess which
/// of the Makefile's targets is the program.
fn makefile_runs(folder: &Path) -> bool {
    !cfg!(windows) && matches!(makefile_run(folder), MakeRun::One { .. })
}

/// What `make run` would run in a folder, read from its Makefile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MakeRun {
    /// No Makefile, no `run` rule, or rules the app cannot see (`include`).
    None,
    /// One Makefile with exactly one `run` rule: the rules `make run` runs, as written (the
    /// explicit rules of its prerequisites first, then `run`), and the whole Makefile, which
    /// the first-run confirmation binds.
    One { rule: String, makefile: String },
    /// More than one Makefile name, or more than one `run` rule: the person picks.
    Ambiguous(Vec<String>),
}

const MAKEFILE_NAMES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];

/// One rule of a Makefile: the line it starts on, its targets and its prerequisites.
struct MakeRule {
    line: usize,
    targets: Vec<String>,
    prerequisites: Vec<String>,
}

/// Reads the folder's Makefile and finds its `run` rule. The names come from the folder
/// listing, so `makefile` and `Makefile` on a case-insensitive disk are one file, not two.
pub fn makefile_run(folder: &Path) -> MakeRun {
    let mut names = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|name| MAKEFILE_NAMES.contains(&name.as_str()))
        .collect::<Vec<_>>();
    names.sort();
    let name = match names.as_slice() {
        [] => return MakeRun::None,
        [name] => name.clone(),
        _ => return MakeRun::Ambiguous(names),
    };
    let Ok(text) = fs::read_to_string(folder.join(&name)) else {
        return MakeRun::None;
    };
    let lines = text.lines().collect::<Vec<_>>();
    let Some(rules) = make_rules(&lines) else {
        return MakeRun::None;
    };
    let run = rules
        .iter()
        .filter(|rule| rule.targets.iter().any(|target| target == "run"))
        .collect::<Vec<_>>();
    match run.as_slice() {
        [] => MakeRun::None,
        [_] => {
            let mut order = Vec::new();
            visit_rule("run", &rules, &mut Vec::new(), &mut order);
            let rule = order
                .iter()
                .map(|line| rule_block(&lines, *line))
                .collect::<Vec<_>>()
                .join("\n\n");
            MakeRun::One {
                rule,
                makefile: text.clone(),
            }
        }
        _ => MakeRun::Ambiguous(
            run.iter()
                .map(|rule| format!("{name}: run (linha {})", rule.line + 1))
                .collect(),
        ),
    }
}

/// The explicit rules of a Makefile, or `None` when rules come from another file (`include`):
/// what `run` does cannot be read here.
fn make_rules(lines: &[&str]) -> Option<Vec<MakeRule>> {
    let mut rules = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with('\t') {
            continue;
        }
        let code = line.split('#').next().unwrap_or_default().trim();
        let directive = code.split_whitespace().next().unwrap_or_default();
        if matches!(directive, "include" | "-include" | "sinclude") {
            return None;
        }
        let Some((targets, rest)) = code.split_once(':') else {
            continue;
        };
        // `run := x`, `run ::= x`, `x = a:b` and `run: X = y` set variables, not rules.
        if targets.contains('=') || rest.starts_with('=') || rest.starts_with(":=") {
            continue;
        }
        let rest = rest.strip_prefix(':').unwrap_or(rest);
        let prerequisites = rest.split(';').next().unwrap_or_default();
        if prerequisites.contains('=') {
            continue;
        }
        rules.push(MakeRule {
            line: index,
            targets: targets.split_whitespace().map(str::to_owned).collect(),
            prerequisites: prerequisites
                .split_whitespace()
                .filter(|prerequisite| *prerequisite != "|")
                .map(str::to_owned)
                .collect(),
        });
    }
    Some(rules)
}

/// The rules `make` runs for a target, prerequisites first, each once.
fn visit_rule(target: &str, rules: &[MakeRule], seen: &mut Vec<String>, order: &mut Vec<usize>) {
    if seen.iter().any(|done| done == target) {
        return;
    }
    seen.push(target.to_owned());
    for rule in rules
        .iter()
        .filter(|rule| rule.targets.iter().any(|name| name == target))
    {
        for prerequisite in &rule.prerequisites {
            visit_rule(prerequisite, rules, seen, order);
        }
        if !order.contains(&rule.line) {
            order.push(rule.line);
        }
    }
}

/// A rule as written: its target line and the recipe lines after it.
fn rule_block(lines: &[&str], start: usize) -> String {
    let mut block = vec![lines[start]];
    for line in &lines[start + 1..] {
        if line.starts_with('\t') || line.trim().is_empty() {
            block.push(line);
        } else {
            break;
        }
    }
    while block.last().is_some_and(|line| line.trim().is_empty()) {
        block.pop();
    }
    block.join("\n")
}

/// Leiningen runs the namespace in `:main`.
fn leiningen_entry(folder: &Path) -> Entry {
    match fs::read_to_string(folder.join("project.clj")) {
        Ok(contents) if contents.contains(":main") => Entry::One("lein run".into()),
        _ => Entry::None,
    }
}

fn perl_entry(folder: &Path) -> Entry {
    entry_file(folder, &["pl"], &["main.pl", "app.pl", "script.pl"])
}

/// What a `.pl` entry file holds: Perl and Prolog share the extension (T088).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlLanguage {
    Perl,
    Prolog,
    /// No mark of either, or marks of both: the person chooses.
    Unclear,
}

/// The language of the folder's `.pl` entry file, when it has one.
pub fn pl_language(folder: &Path) -> Option<PlLanguage> {
    let Entry::One(entry) = perl_entry(folder) else {
        return None;
    };
    let bytes = fs::read(folder.join(entry)).ok()?;
    Some(classify_pl(&String::from_utf8_lossy(&bytes)))
}

/// Prolog: a directive or a rule (`:-`, which Perl does not write). Perl: `use strict`,
/// `my $x`, `sub name`, a Perl shebang, or statements ending in `;` without any `:-`.
pub fn classify_pl(text: &str) -> PlLanguage {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('%'));
    let mut prolog = false;
    let mut perl = false;
    let mut semicolons = false;
    for line in lines {
        if line.starts_with("#!") {
            perl |= line.contains("perl");
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        prolog |= line.contains(":-");
        // A line opening with `use`, `sub` or `package` is Perl: Prolog loads modules with
        // `:- use_module(...)`. The other marks do not exist in Prolog, anywhere in a line, so a
        // one-line script (`use IO::Socket::INET;$|=1;...;my $s=...`) is Perl too.
        perl |= ["use ", "sub ", "package "]
            .iter()
            .any(|mark| line.starts_with(mark))
            || [
                "my $", "my @", "my %", "our $", "our @", "$|", "@ARGV", "=~",
            ]
            .iter()
            .any(|mark| line.contains(mark));
        semicolons |= line.ends_with(';');
    }
    let perl = perl || (semicolons && !prolog);
    match (perl, prolog) {
        (true, false) => PlLanguage::Perl,
        (false, true) => PlLanguage::Prolog,
        _ => PlLanguage::Unclear,
    }
}

/// How SWI-Prolog runs the entry: a file with `:- initialization(...)` runs it; one that only
/// defines `main` runs `main` and halts; otherwise there is nothing to start.
fn prolog_args(folder: &Path, entry: &str) -> Option<Vec<String>> {
    let text = fs::read(folder.join(entry))
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let compact = text.replace([' ', '\t'], "");
    if compact.contains(":-initialization(") {
        return Some(vec![entry.to_owned()]);
    }
    let defines_main = text.lines().map(str::trim_start).any(|line| {
        line.starts_with("main:-") || line.starts_with("main :-") || line.starts_with("main.")
    });
    defines_main.then(|| {
        vec![
            "-g".into(),
            "main".into(),
            "-t".into(),
            "halt".into(),
            entry.to_owned(),
        ]
    })
}

fn lua_entry(folder: &Path) -> Entry {
    entry_file(folder, &["lua"], &["main.lua"])
}

fn r_entry(folder: &Path) -> Entry {
    entry_file(folder, &["r"], &["main.R", "app.R"])
}

fn julia_entry(folder: &Path) -> Entry {
    entry_file(folder, &["jl"], &["main.jl", "app.jl", "run.jl"])
}

fn cobol_entry(folder: &Path) -> Entry {
    entry_file(folder, &["cob", "cbl", "cobol"], &["main.cob", "main.cbl"])
}

fn fortran_entry(folder: &Path) -> Entry {
    entry_file(
        folder,
        &["f90", "f95", "f03", "f08", "f", "for"],
        &["main.f90"],
    )
}

fn pascal_entry(folder: &Path) -> Entry {
    // Units sit next to the program: `main.pas` settles which file is the program.
    entry_file(folder, &["pas", "pp", "lpr"], &["main.pas"])
}

/// A Kotlin program in one file. A Gradle build starts first (`gradle run`); this is the
/// folder without one.
fn kotlin_entry(folder: &Path) -> Entry {
    entry_file(folder, &["kt"], &["main.kt", "Main.kt"])
}

fn assembly_entry(folder: &Path) -> Entry {
    entry_file(folder, &["asm", "nasm"], &["main.asm"])
}

fn single_file_entry(runtime: RuntimeKind, folder: &Path) -> Entry {
    let (extensions, preferred): (&[&str], &[&str]) = match runtime {
        RuntimeKind::Racket => (&["rkt"], &["main.rkt"]),
        RuntimeKind::CommonLisp => (&["lisp", "lsp"], &["main.lisp"]),
        RuntimeKind::D => (&["d"], &["main.d", "app.d"]),
        RuntimeKind::Nim => (&["nim"], &["main.nim"]),
        RuntimeKind::Ocaml => (&["ml"], &["main.ml"]),
        // Ada specs (`.ads`) and other bodies sit next to the main procedure.
        RuntimeKind::Ada => (&["adb"], &["main.adb"]),
        RuntimeKind::Erlang => (&["erl"], &["main.erl"]),
        RuntimeKind::Groovy => (&["groovy"], &["main.groovy"]),
        _ => return Entry::None,
    };
    entry_file(folder, extensions, preferred)
}

fn step(program: &str, args: Vec<String>) -> PrepareStep {
    PrepareStep {
        program: program.into(),
        args,
        skip_if_exists: None,
    }
}

/// The process name, the compile steps and the program they produce for a language that
/// compiles one file (T086). Everything the compiler writes goes to `build`, outside the
/// project.
pub fn compiled_entry(
    runtime: RuntimeKind,
    entry: &str,
    build: &Path,
) -> Option<(&'static str, Vec<PrepareStep>, PathBuf)> {
    let stem = Path::new(entry)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "main".into());
    let program = build.join(crate::build_languages::executable_name(&stem));
    let output = plain_path(&program).to_string_lossy().into_owned();
    let folder = plain_path(build).to_string_lossy().into_owned();
    let entry = entry.to_owned();
    Some(match runtime {
        RuntimeKind::Cobol => (
            "Compilar e executar (COBOL)",
            vec![step("cobc", vec!["-x".into(), "-o".into(), output, entry])],
            program,
        ),
        RuntimeKind::Fortran => (
            "Compilar e executar (Fortran)",
            vec![step(
                "gfortran",
                vec![entry, "-J".into(), folder, "-o".into(), output],
            )],
            program,
        ),
        RuntimeKind::Pascal => (
            "Compilar e executar (Pascal)",
            vec![step(
                "fpc",
                vec![format!("-FE{folder}"), format!("-FU{folder}"), entry],
            )],
            program,
        ),
        RuntimeKind::D => (
            "Compilar e executar (D)",
            vec![step(
                "dmd",
                vec![entry, format!("-of{output}"), format!("-od{folder}")],
            )],
            program,
        ),
        RuntimeKind::Nim => {
            let cache = plain_path(&build.join("nimcache"))
                .to_string_lossy()
                .into_owned();
            (
                "Compilar e executar (Nim)",
                vec![step(
                    "nim",
                    vec![
                        "c".into(),
                        "--hints:off".into(),
                        format!("--out:{output}"),
                        format!("--nimcache:{cache}"),
                        entry,
                    ],
                )],
                program,
            )
        }
        RuntimeKind::Ada => (
            "Compilar e executar (Ada)",
            vec![step(
                "gnatmake",
                vec![entry, "-D".into(), folder, "-o".into(), output],
            )],
            program,
        ),
        RuntimeKind::Assembly => {
            let (format, object) = if cfg!(windows) {
                ("win64", format!("{stem}.obj"))
            } else if cfg!(target_os = "macos") {
                ("macho64", format!("{stem}.o"))
            } else {
                ("elf64", format!("{stem}.o"))
            };
            let object = plain_path(&build.join(object))
                .to_string_lossy()
                .into_owned();
            let mut link = vec![object.clone(), "-o".into(), output];
            // A program that calls the C library without `wrt ..plt` links only without PIE.
            if cfg!(target_os = "linux") {
                link.push("-no-pie".into());
            }
            (
                "Montar e executar (Assembly)",
                vec![
                    step(
                        "nasm",
                        vec!["-f".into(), format.into(), entry, "-o".into(), object],
                    ),
                    step("gcc", link),
                ],
                program,
            )
        }
        _ => return None,
    })
}

/// The entry of each language this module starts, for the languages the project has.
fn entries(project: &Project) -> Vec<(RuntimeKind, Entry)> {
    let folder = &project.path;
    project
        .runtimes
        .iter()
        .filter_map(|runtime| {
            let entry = match runtime {
                RuntimeKind::Perl | RuntimeKind::Prolog => perl_entry(folder),
                RuntimeKind::Lua => lua_entry(folder),
                RuntimeKind::R => r_entry(folder),
                RuntimeKind::Julia => julia_entry(folder),
                RuntimeKind::Cobol => cobol_entry(folder),
                RuntimeKind::Fortran => fortran_entry(folder),
                RuntimeKind::Pascal => pascal_entry(folder),
                RuntimeKind::Assembly => assembly_entry(folder),
                RuntimeKind::Kotlin => kotlin_entry(folder),
                RuntimeKind::Racket
                | RuntimeKind::CommonLisp
                | RuntimeKind::D
                | RuntimeKind::Nim
                | RuntimeKind::Ocaml
                | RuntimeKind::Ada
                | RuntimeKind::Erlang
                | RuntimeKind::Groovy => single_file_entry(*runtime, folder),
                RuntimeKind::Haskell => cabal_entry(folder),
                RuntimeKind::Clojure => leiningen_entry(folder),
                RuntimeKind::Cpp => cpp_entry(folder),
                _ => return None,
            };
            Some((*runtime, entry))
        })
        .collect()
}

/// What Iniciar looks for in a project of this language, for the card of a project with
/// nothing to start (T089): "Nada para iniciar. Procuramos {hint}." Each hint names an entry the
/// detection accepts (a test builds each one); a language without a simple entry has none.
pub fn entry_hint(runtime: RuntimeKind) -> Option<&'static str> {
    Some(match runtime {
        RuntimeKind::Python => "um main.py, app.py ou manage.py",
        RuntimeKind::Node => "um script dev ou start no package.json",
        RuntimeKind::Deno => "uma tarefa no deno.json ou um main.ts",
        RuntimeKind::Ruby => "um config.ru, app.rb ou main.rb",
        RuntimeKind::Php => "um index.php na pasta ou na pasta public",
        RuntimeKind::Perl => "um main.pl",
        RuntimeKind::Prolog => "um main.pl com :- initialization(main) ou um predicado main",
        RuntimeKind::Lua => "um main.lua",
        RuntimeKind::R => "um main.R ou app.R",
        RuntimeKind::Julia => "um main.jl",
        RuntimeKind::Cobol => "um main.cob",
        RuntimeKind::Fortran => "um main.f90",
        RuntimeKind::Pascal => "um main.pas",
        RuntimeKind::Assembly => "um main.asm",
        RuntimeKind::Racket => "um main.rkt",
        RuntimeKind::CommonLisp => "um main.lisp",
        RuntimeKind::D => "um main.d",
        RuntimeKind::Nim => "um main.nim",
        RuntimeKind::Ocaml => "um main.ml",
        RuntimeKind::Ada => "um main.adb",
        RuntimeKind::Erlang => "um main.erl",
        RuntimeKind::Groovy => "um main.groovy",
        RuntimeKind::Kotlin => "um main.kt ou um build Gradle com o plugin application",
        // make exists on macOS and Linux; on Windows the app does not run Makefiles.
        RuntimeKind::Cpp if cfg!(windows) => {
            "um único programa no CMake, no Meson ou num projeto do Visual Studio"
        }
        RuntimeKind::Cpp => {
            "um único programa no CMake, no Meson ou num projeto do Visual Studio, ou uma regra run no Makefile"
        }
        _ => return None,
    })
}

/// Several plausible entries for a language of the project: the card says so instead of
/// picking one.
pub fn has_ambiguous_entry(project: &Project) -> bool {
    ambiguous_entries(project).is_some()
}

/// The candidates of each ambiguous language, for "Detalhes técnicos": "Perl: a.pl, b.pl".
pub fn ambiguous_entries(project: &Project) -> Option<String> {
    let mut lines = entries(project)
        .into_iter()
        .filter_map(|(runtime, entry)| match entry {
            Entry::Many(candidates) => Some(format!("{runtime}: {}", candidates.join(", "))),
            _ => None,
        })
        .collect::<Vec<_>>();
    // Two applications among the subprojects of a Gradle build (T074).
    if let crate::GradleRunnable::Several(names) = crate::gradle_runnable(&project.path) {
        lines.push(format!("Gradle: {}", names.join(", ")));
    }
    (!lines.is_empty()).then(|| lines.join("; "))
}

/// Adds the process of the first language with an unequivocal entry. Called only when no
/// framework or manifest gave a command, so a helper script never replaces the real one.
pub(super) fn detect_entry_process(project: &Project, processes: &mut Vec<ProjectProcess>) {
    let folder = &project.path;
    // With an ambiguous language the app asks instead of starting another one.
    if has_ambiguous_entry(project) {
        return;
    }
    for (runtime, entry) in entries(project) {
        let Entry::One(entry) = entry else {
            continue;
        };
        match runtime {
            RuntimeKind::Perl => {
                push_process(
                    processes,
                    project,
                    folder,
                    "Executar script Perl",
                    "perl",
                    &[&entry],
                );
            }
            RuntimeKind::Prolog => {
                if let Some(args) = prolog_args(folder, &entry) {
                    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
                    push_process(
                        processes,
                        project,
                        folder,
                        "Executar programa Prolog",
                        "swipl",
                        &args,
                    );
                }
            }
            RuntimeKind::Lua => {
                push_process(
                    processes,
                    project,
                    folder,
                    "Executar script Lua",
                    "lua",
                    &[&entry],
                );
            }
            RuntimeKind::R => {
                let shiny = fs::read_to_string(folder.join(&entry)).is_ok_and(|contents| {
                    contents.contains("shinyApp(") || contents.contains("shinyServer(")
                });
                if shiny {
                    let expression = format!(
                        "shiny::runApp('{entry}', port={SHINY_PORT}, launch.browser=FALSE)"
                    );
                    push_process(
                        processes,
                        project,
                        folder,
                        "Servidor Shiny",
                        "Rscript",
                        &["-e", &expression],
                    );
                    if let Some(process) = processes.last_mut() {
                        process.expected_port = Port::new(SHINY_PORT);
                    }
                } else {
                    push_process(
                        processes,
                        project,
                        folder,
                        "Executar script R",
                        "Rscript",
                        &[&entry],
                    );
                }
            }
            RuntimeKind::Julia => {
                if folder.join("Project.toml").is_file() {
                    push_process(
                        processes,
                        project,
                        folder,
                        "Executar programa Julia",
                        "julia",
                        &["--project=.", &entry],
                    );
                } else {
                    push_process(
                        processes,
                        project,
                        folder,
                        "Executar programa Julia",
                        "julia",
                        &[&entry],
                    );
                }
            }
            RuntimeKind::Racket
            | RuntimeKind::CommonLisp
            | RuntimeKind::Ocaml
            | RuntimeKind::Erlang
            | RuntimeKind::Groovy => {
                let (name, program, args): (&str, &str, Vec<&str>) = match runtime {
                    RuntimeKind::Racket => ("Executar programa Racket", "racket", vec![&entry]),
                    RuntimeKind::CommonLisp => (
                        "Executar script Common Lisp",
                        "sbcl",
                        vec!["--script", &entry],
                    ),
                    RuntimeKind::Ocaml => ("Executar script OCaml", "ocaml", vec![&entry]),
                    RuntimeKind::Erlang => ("Executar script Erlang", "escript", vec![&entry]),
                    _ => ("Executar script Groovy", "groovy", vec![&entry]),
                };
                push_process(processes, project, folder, name, program, &args);
            }
            RuntimeKind::Cobol
            | RuntimeKind::Fortran
            | RuntimeKind::Pascal
            | RuntimeKind::Assembly
            | RuntimeKind::D
            | RuntimeKind::Nim
            | RuntimeKind::Ada => {
                let Some(build) = crate::build_languages::build_folder(folder) else {
                    continue;
                };
                let Some((name, steps, program)) = compiled_entry(runtime, &entry, &build) else {
                    continue;
                };
                push_process(
                    processes,
                    project,
                    folder,
                    name,
                    &program.to_string_lossy(),
                    &[],
                );
                if let Some(process) = processes.last_mut() {
                    process.prepare = steps;
                }
            }
            RuntimeKind::Kotlin => {
                // `kotlinc` builds a jar with the Kotlin runtime in it, and `java` runs it.
                let Some(build) = crate::build_languages::build_folder(folder) else {
                    continue;
                };
                let stem = Path::new(&entry)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "main".into());
                let jar = plain_path(&build.join(format!("{stem}.jar")))
                    .to_string_lossy()
                    .into_owned();
                push_process(
                    processes,
                    project,
                    folder,
                    "Compilar e executar (Kotlin)",
                    "java",
                    &["-jar", &jar],
                );
                // Unlike Pascal units, the other files of the program go to the compiler too.
                let mut args = vec![entry.clone()];
                args.extend(root_files(folder).into_iter().filter(|file| {
                    *file != entry
                        && Path::new(file)
                            .extension()
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("kt"))
                }));
                args.extend(["-include-runtime".into(), "-d".into(), jar]);
                if let Some(process) = processes.last_mut() {
                    process.prepare = vec![step("kotlinc", args)];
                }
            }
            RuntimeKind::Haskell => {
                push_process(
                    processes,
                    project,
                    folder,
                    "Executar projeto Haskell",
                    "cabal",
                    &["run"],
                );
            }
            RuntimeKind::Cpp => {
                let targets = crate::build_languages::build_targets(folder);
                if targets.is_empty() && makefile_runs(folder) {
                    push_process(
                        processes,
                        project,
                        folder,
                        "Executar (Makefile)",
                        "make",
                        &["run"],
                    );
                    continue;
                }
                let Ok([target]) = <[_; 1]>::try_from(targets) else {
                    continue;
                };
                let Some(build) = crate::build_languages::build_folder(folder) else {
                    continue;
                };
                let (steps, program) = crate::build_languages::build_plan(folder, &target, &build);
                let name = match target {
                    crate::build_languages::BuildTarget::CMake(_) => "Compilar e executar (CMake)",
                    crate::build_languages::BuildTarget::Meson(_) => "Compilar e executar (Meson)",
                    crate::build_languages::BuildTarget::VisualStudio(_) => {
                        "Compilar e executar (Visual Studio)"
                    }
                };
                push_process(
                    processes,
                    project,
                    folder,
                    name,
                    &program.to_string_lossy(),
                    &[],
                );
                if let Some(process) = processes.last_mut() {
                    process.prepare = steps;
                }
            }
            RuntimeKind::Clojure => {
                push_process(
                    processes,
                    project,
                    folder,
                    "Executar projeto Clojure",
                    "lein",
                    &["run"],
                );
            }
            _ => continue,
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("lcp-t028-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str, contents: &str) -> &Self {
            fs::write(self.0.join(name), contents).unwrap();
            self
        }

        fn project(&self, runtimes: &[RuntimeKind]) -> Project {
            Project::new(self.0.clone(), runtimes.to_vec())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn one_file_of_cobol_fortran_pascal_or_assembly_compiles_in_the_build_folder_and_runs() {
        for (file, runtime, compiler) in [
            ("main.cob", RuntimeKind::Cobol, "cobc"),
            ("main.f90", RuntimeKind::Fortran, "gfortran"),
            ("main.pas", RuntimeKind::Pascal, "fpc"),
            ("main.asm", RuntimeKind::Assembly, "nasm"),
        ] {
            let folder = Folder::new(&format!("t086-{compiler}"));
            folder.file(file, "");
            let project = folder.project(&[runtime]);
            let mut processes = Vec::new();
            detect_entry_process(&project, &mut processes);
            let [process] = processes.as_slice() else {
                panic!("{runtime}: {processes:?}");
            };
            assert_eq!(process.prepare[0].program, compiler);
            assert!(process.prepare[0].args.contains(&file.to_owned()));
            // The program goes to the app's build folder, never into the project.
            // The same path the app uses (a temporary folder has two names on the runners).
            let build = crate::build_languages::build_folder(&project.path).unwrap();
            assert!(
                Path::new(&process.program).starts_with(&build),
                "{runtime}: {} fora de {}",
                process.program,
                build.display()
            );
            assert!(!Path::new(&process.program).starts_with(&project.path));
        }
        // Assembly is assembled, then linked by GCC.
        let folder = Folder::new("t086-link");
        folder.file("main.asm", "");
        let mut processes = Vec::new();
        detect_entry_process(&folder.project(&[RuntimeKind::Assembly]), &mut processes);
        assert_eq!(processes[0].prepare[1].program, "gcc");
        // Two programs and no main.cob: the app asks instead of picking one.
        let two = Folder::new("t086-two");
        two.file("a.cob", "").file("b.cob", "");
        assert!(has_ambiguous_entry(&two.project(&[RuntimeKind::Cobol])));
        // Pascal units next to main.pas do not make it ambiguous.
        let units = Folder::new("t086-units");
        units.file("main.pas", "").file("util.pas", "");
        assert!(!has_ambiguous_entry(&units.project(&[RuntimeKind::Pascal])));
    }

    #[test]
    fn a_kotlin_file_compiles_to_a_jar_in_the_build_folder_and_java_runs_it() {
        let folder = Folder::new("t091-kotlin");
        folder
            .file("main.kt", "fun main() { println(texto()) }\n")
            .file("util.kt", "fun texto() = \"ok\"\n");
        let project = folder.project(&[RuntimeKind::Kotlin]);
        let mut processes = Vec::new();
        detect_entry_process(&project, &mut processes);
        let [process] = processes.as_slice() else {
            panic!("{processes:?}");
        };
        assert_eq!(process.program, "java");
        assert_eq!(process.args[0], "-jar");
        let build = crate::build_languages::build_folder(&project.path).unwrap();
        assert!(Path::new(&process.args[1]).starts_with(&build));
        let [compile] = process.prepare.as_slice() else {
            panic!("{:?}", process.prepare);
        };
        assert_eq!(compile.program, "kotlinc");
        // The entry first, then the other files of the program, then the jar the run uses.
        assert_eq!(
            compile.args,
            [
                "main.kt",
                "util.kt",
                "-include-runtime",
                "-d",
                &process.args[1]
            ]
        );
        // Two files with no main.kt: the app asks which one is the program.
        let two = Folder::new("t091-two");
        two.file("a.kt", "").file("b.kt", "");
        assert!(has_ambiguous_entry(&two.project(&[RuntimeKind::Kotlin])));
        // A Gradle build with the application plugin runs with Gradle, not kotlinc.
        let gradle = Folder::new("t091-gradle");
        gradle
            .file(
                "build.gradle.kts",
                "plugins {\n    kotlin(\"jvm\") version \"2.1.0\"\n    application\n}\napplication { mainClass.set(\"MainKt\") }\n",
            )
            .file("main.kt", "fun main() {}\n");
        let commands = crate::detect_processes(&gradle.project(&[RuntimeKind::Kotlin]))
            .iter()
            .map(|process| process.program.clone())
            .collect::<Vec<_>>();
        assert!(
            !commands.iter().any(|program| program == "java"),
            "{commands:?}"
        );
    }

    #[test]
    fn the_languages_of_t087_run_or_compile_their_entry_file() {
        for (file, runtime, command) in [
            ("main.rkt", RuntimeKind::Racket, "racket main.rkt"),
            (
                "main.lisp",
                RuntimeKind::CommonLisp,
                "sbcl --script main.lisp",
            ),
            ("main.ml", RuntimeKind::Ocaml, "ocaml main.ml"),
            ("main.erl", RuntimeKind::Erlang, "escript main.erl"),
            ("main.groovy", RuntimeKind::Groovy, "groovy main.groovy"),
        ] {
            let folder = Folder::new(&format!("t087-{runtime}").replace(' ', "-"));
            folder.file(file, "");
            assert_eq!(commands(&folder.project(&[runtime])), [command]);
        }
        for (file, runtime, compiler) in [
            ("main.d", RuntimeKind::D, "dmd"),
            ("main.nim", RuntimeKind::Nim, "nim"),
            ("main.adb", RuntimeKind::Ada, "gnatmake"),
        ] {
            let folder = Folder::new(&format!("t087-{compiler}"));
            folder.file(file, "");
            let project = folder.project(&[runtime]);
            let mut processes = Vec::new();
            detect_entry_process(&project, &mut processes);
            assert_eq!(processes[0].prepare[0].program, compiler);
            let build = crate::build_languages::build_folder(&project.path).unwrap();
            assert!(Path::new(&processes[0].program).starts_with(&build));
        }
        // Ada specs and other bodies next to main.adb do not make it ambiguous.
        let ada = Folder::new("t087-ada-units");
        ada.file("main.adb", "")
            .file("util.adb", "")
            .file("util.ads", "");
        assert!(!has_ambiguous_entry(&ada.project(&[RuntimeKind::Ada])));
    }

    #[test]
    fn a_pl_file_is_perl_or_prolog_by_its_content() {
        use super::{PlLanguage, classify_pl};
        assert_eq!(
            classify_pl(":- initialization(main).\nmain :- write(ok), nl.\n"),
            PlLanguage::Prolog
        );
        assert_eq!(
            classify_pl("pai(joao, maria).\navo(X, Z) :- pai(X, Y), pai(Y, Z).\n"),
            PlLanguage::Prolog
        );
        // A disjunction ends a line with ";" in Prolog too.
        assert_eq!(classify_pl("a :-\n    b ;\n    c.\n"), PlLanguage::Prolog);
        assert_eq!(
            classify_pl("use strict;\nmy $x = 1;\nprint \"$x\\n\";\n"),
            PlLanguage::Perl
        );
        assert_eq!(
            classify_pl("#!/usr/bin/perl\nprint \"oi\\n\"\n"),
            PlLanguage::Perl
        );
        assert_eq!(classify_pl("print \"oi\\n\";\n"), PlLanguage::Perl);
        // A one-line Perl server that ends in "}" (the regression sample of the rc.3 candidate).
        assert_eq!(
            classify_pl(
                "use IO::Socket::INET;$|=1;print \"ok\\n\";my $s=IO::Socket::INET->new(LocalPort=>3106) or die;while(my $c=$s->accept){close $c}"
            ),
            PlLanguage::Perl
        );
        assert_eq!(
            classify_pl("use Mojolicious::Lite\nget '/' => {text => 'ok'}\n"),
            PlLanguage::Perl
        );
        assert_eq!(classify_pl("package Main\n"), PlLanguage::Perl);
        // Prolog loads modules after ":-": not a Perl "use".
        assert_eq!(
            classify_pl(":- use_module(library(lists)).\nmain :- write(ok).\n"),
            PlLanguage::Prolog
        );
        // Nothing to tell, or marks of both: the person chooses.
        assert_eq!(classify_pl(""), PlLanguage::Unclear);
        assert_eq!(classify_pl("hello.\n"), PlLanguage::Unclear);
        assert_eq!(
            classify_pl("use strict;\nmain :- true.\n"),
            PlLanguage::Unclear
        );
        // Comments of either language say nothing.
        assert_eq!(classify_pl("% my $x\n# :- nada\n"), PlLanguage::Unclear);
    }

    #[test]
    fn swi_prolog_runs_the_initialization_or_main() {
        let start = Folder::new("t088-init");
        start.file(
            "main.pl",
            ":- initialization(main, main).\nmain :- write(ok).\n",
        );
        assert_eq!(
            commands(&start.project(&[RuntimeKind::Prolog])),
            ["swipl main.pl"]
        );
        let main = Folder::new("t088-main");
        main.file("main.pl", "main :- write(ok), nl.\n");
        assert_eq!(
            commands(&main.project(&[RuntimeKind::Prolog])),
            ["swipl -g main -t halt main.pl"]
        );
        // Facts and rules alone: nothing to start.
        let facts = Folder::new("t088-facts");
        facts.file("main.pl", "pai(joao, maria).\n");
        assert!(commands(&facts.project(&[RuntimeKind::Prolog])).is_empty());
    }

    #[test]
    fn every_entry_hint_names_an_entry_the_detection_accepts() {
        // The project each hint describes, built from the hint's own words (T089).
        let cases: &[(RuntimeKind, &[(&str, &str)])] = &[
            (RuntimeKind::Python, &[("main.py", "print('ok')\n")]),
            (RuntimeKind::Python, &[("app.py", "print('ok')\n")]),
            (RuntimeKind::Python, &[("manage.py", "print('ok')\n")]),
            (
                RuntimeKind::Node,
                &[("package.json", r#"{"scripts":{"dev":"node a.js"}}"#)],
            ),
            (
                RuntimeKind::Node,
                &[("package.json", r#"{"scripts":{"start":"node a.js"}}"#)],
            ),
            (
                RuntimeKind::Deno,
                &[("deno.json", r#"{"tasks":{"dev":"deno run a.ts"}}"#)],
            ),
            (
                RuntimeKind::Deno,
                &[("deno.json", "{}"), ("main.ts", "console.log(1)\n")],
            ),
            (
                RuntimeKind::Ruby,
                &[("config.ru", "run ->(_) { [200, {}, ['ok']] }\n")],
            ),
            (RuntimeKind::Ruby, &[("app.rb", "puts 1\n")]),
            (RuntimeKind::Ruby, &[("main.rb", "puts 1\n")]),
            (RuntimeKind::Php, &[("index.php", "<?php echo 1;")]),
            (
                RuntimeKind::Php,
                &[
                    ("composer.json", "{}"),
                    ("public/index.php", "<?php echo 1;"),
                ],
            ),
            (RuntimeKind::Perl, &[("main.pl", "use strict;\nprint 1;\n")]),
            (
                RuntimeKind::Prolog,
                &[("main.pl", ":- initialization(main).\nmain :- true.\n")],
            ),
            (RuntimeKind::Prolog, &[("main.pl", "main :- true.\n")]),
            (RuntimeKind::Lua, &[("main.lua", "print(1)\n")]),
            (RuntimeKind::R, &[("main.R", "cat(1)\n")]),
            (RuntimeKind::R, &[("app.R", "cat(1)\n")]),
            (RuntimeKind::Julia, &[("main.jl", "println(1)\n")]),
            (
                RuntimeKind::Cobol,
                &[("main.cob", "       PROGRAM-ID. A.\n")],
            ),
            (
                RuntimeKind::Fortran,
                &[("main.f90", "program a\nend program a\n")],
            ),
            (RuntimeKind::Pascal, &[("main.pas", "begin end.\n")]),
            (RuntimeKind::Assembly, &[("main.asm", "global main\n")]),
            (RuntimeKind::Racket, &[("main.rkt", "#lang racket/base\n")]),
            (RuntimeKind::CommonLisp, &[("main.lisp", "(print 1)\n")]),
            (RuntimeKind::D, &[("main.d", "void main() {}\n")]),
            (RuntimeKind::Nim, &[("main.nim", "echo 1\n")]),
            (RuntimeKind::Ocaml, &[("main.ml", "let () = ()\n")]),
            (
                RuntimeKind::Ada,
                &[("main.adb", "procedure Main is begin null; end Main;\n")],
            ),
            (RuntimeKind::Erlang, &[("main.erl", "-module(main).\n")]),
            (RuntimeKind::Groovy, &[("main.groovy", "println 1\n")]),
            (RuntimeKind::Kotlin, &[("main.kt", "fun main() {}\n")]),
        ];
        for (index, (runtime, files)) in cases.iter().enumerate() {
            let hint = entry_hint(*runtime).unwrap_or_else(|| panic!("{runtime}: sem dica"));
            let folder = Folder::new(&format!("t089-{index}"));
            for (name, contents) in *files {
                let path = folder.0.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, contents).unwrap();
                let file = Path::new(name).file_name().unwrap().to_string_lossy();
                assert!(
                    hint.contains(&*file) || name.ends_with(".json"),
                    "{runtime}: {hint} / {name}"
                );
            }
            let kinds = crate::detect(&folder.0);
            assert!(kinds.contains(runtime), "{runtime}: detect deu {kinds:?}");
            let project = Project::new(folder.0.clone(), kinds);
            assert!(
                !crate::detect_processes(&project).is_empty(),
                "{runtime}: nada para iniciar com {files:?}"
            );
        }
    }

    fn commands(project: &Project) -> Vec<String> {
        let mut processes = Vec::new();
        detect_entry_process(project, &mut processes);
        processes.iter().map(ProjectProcess::command_line).collect()
    }

    #[test]
    fn one_obvious_file_starts_and_more_than_one_asks() {
        let perl = Folder::new("perl");
        perl.file("main.pl", "print 1;").file("util.pl", "1;");
        assert_eq!(
            commands(&perl.project(&[RuntimeKind::Perl])),
            vec!["perl main.pl"]
        );

        let single = Folder::new("lua-unico");
        single.file("jogo.lua", "print(1)");
        assert_eq!(
            commands(&single.project(&[RuntimeKind::Lua])),
            vec!["lua jogo.lua"]
        );

        let many = Folder::new("lua-varios");
        many.file("a.lua", "").file("b.lua", "");
        let project = many.project(&[RuntimeKind::Lua]);
        assert!(commands(&project).is_empty());
        assert!(has_ambiguous_entry(&project));
        assert_eq!(
            ambiguous_entries(&project).as_deref(),
            Some("Lua: a.lua, b.lua")
        );

        let two_preferred = Folder::new("perl-dois");
        two_preferred.file("main.pl", "").file("app.pl", "");
        assert!(has_ambiguous_entry(
            &two_preferred.project(&[RuntimeKind::Perl])
        ));

        let none = Folder::new("julia-nada");
        none.file("README.md", "");
        let project = none.project(&[RuntimeKind::Julia]);
        assert!(commands(&project).is_empty());
        assert!(!has_ambiguous_entry(&project));
    }

    #[test]
    fn r_scripts_run_and_shiny_apps_open_as_sites() {
        let script = Folder::new("r-script");
        script.file("main.R", "print(1)");
        assert_eq!(
            commands(&script.project(&[RuntimeKind::R])),
            vec!["Rscript main.R"]
        );

        let shiny = Folder::new("r-shiny");
        shiny.file("app.R", "library(shiny)\nshinyApp(ui, server)\n");
        let mut processes = Vec::new();
        detect_entry_process(&shiny.project(&[RuntimeKind::R]), &mut processes);
        assert_eq!(
            processes[0].command_line(),
            "Rscript -e shiny::runApp('app.R', port=3838, launch.browser=FALSE)"
        );
        assert_eq!(processes[0].expected_port, Port::new(SHINY_PORT));
    }

    #[test]
    fn julia_uses_the_project_environment_when_there_is_one() {
        let plain = Folder::new("julia");
        plain.file("main.jl", "println(1)");
        assert_eq!(
            commands(&plain.project(&[RuntimeKind::Julia])),
            vec!["julia main.jl"]
        );
        plain.file("Project.toml", "name = \"App\"\n");
        assert_eq!(
            commands(&plain.project(&[RuntimeKind::Julia])),
            vec!["julia --project=. main.jl"]
        );
    }

    #[test]
    fn cabal_and_leiningen_need_one_declared_executable() {
        let cabal = Folder::new("cabal");
        cabal.file(
            "app.cabal",
            "cabal-version: 3.0\nname: app\nexecutable app\n  main-is: Main.hs\n",
        );
        assert_eq!(
            commands(&cabal.project(&[RuntimeKind::Haskell])),
            vec!["cabal run"]
        );

        let two = Folder::new("cabal-dois");
        two.file(
            "app.cabal",
            "executable app\n  main-is: A.hs\nexecutable outra\n  main-is: B.hs\n",
        );
        assert!(has_ambiguous_entry(&two.project(&[RuntimeKind::Haskell])));

        let library = Folder::new("cabal-lib");
        library.file("lib.cabal", "library\n  exposed-modules: Lib\n");
        assert!(commands(&library.project(&[RuntimeKind::Haskell])).is_empty());

        // Stack projects keep `stack run` (detected elsewhere).
        let stack = Folder::new("stack");
        stack
            .file("stack.yaml", "")
            .file("app.cabal", "executable app\n");
        assert!(commands(&stack.project(&[RuntimeKind::Haskell])).is_empty());

        let lein = Folder::new("lein");
        lein.file("project.clj", "(defproject app \"0.1.0\" :main app.core)");
        assert_eq!(
            commands(&lein.project(&[RuntimeKind::Clojure])),
            vec!["lein run"]
        );
        let no_main = Folder::new("lein-sem-main");
        no_main.file("project.clj", "(defproject app \"0.1.0\")");
        assert!(commands(&no_main.project(&[RuntimeKind::Clojure])).is_empty());
    }

    #[test]
    fn a_cmake_or_meson_project_with_one_executable_compiles_then_runs() {
        let cmake = Folder::new("cmake");
        cmake.file(
            "CMakeLists.txt",
            "project(loja C)\nadd_executable(loja main.c)\n",
        );
        let project = cmake.project(&[RuntimeKind::Cpp]);
        let mut processes = Vec::new();
        detect_entry_process(&project, &mut processes);
        if crate::build_languages::build_folder(&cmake.0).is_some() {
            assert_eq!(processes.len(), 1);
            let process = &processes[0];
            assert_eq!(process.name, "Compilar e executar (CMake)");
            assert_eq!(process.prepare.len(), 2);
            assert_eq!(process.prepare[0].program, "cmake");
            // The build folder is never inside the project.
            assert!(!Path::new(&process.program).starts_with(&cmake.0));
        }

        let two = Folder::new("cmake-dois");
        two.file(
            "CMakeLists.txt",
            "add_executable(servidor s.c)\nadd_executable(cliente c.c)\n",
        );
        assert!(has_ambiguous_entry(&two.project(&[RuntimeKind::Cpp])));
        assert!(commands(&two.project(&[RuntimeKind::Cpp])).is_empty());

        let library = Folder::new("cmake-lib");
        library.file("CMakeLists.txt", "add_library(util STATIC u.c)\n");
        assert!(commands(&library.project(&[RuntimeKind::Cpp])).is_empty());
        assert!(!has_ambiguous_entry(&library.project(&[RuntimeKind::Cpp])));
    }

    #[test]
    fn only_an_unequivocal_run_target_of_a_makefile_starts() {
        let make = Folder::new("make-run");
        make.file(
            "Makefile",
            "CC=cc\n.PHONY: run\nall: loja\nloja: main.c\n\t$(CC) -o loja main.c\n\nrun: loja # inicia\n\t./loja\n\nclean:\n\trm -f loja\n",
        )
        .file("main.c", "int main(){return 0;}")
        .file("util.c", "");
        let MakeRun::One { rule, makefile } = makefile_run(&make.0) else {
            panic!("{:?}", makefile_run(&make.0));
        };
        // The prerequisite rules run first and are shown first; main.c has no rule.
        assert_eq!(
            rule,
            "loja: main.c\n\t$(CC) -o loja main.c\n\nrun: loja # inicia\n\t./loja"
        );
        assert!(makefile.contains("clean:"));
        let started = commands(&make.project(&[RuntimeKind::Cpp]));
        if cfg!(windows) {
            assert!(started.is_empty());
        } else {
            assert_eq!(started, vec!["make run"]);
        }

        // No run rule, or only variables named run: nothing is guessed.
        let no_run = Folder::new("make-sem-run");
        no_run
            .file(
                "Makefile",
                "run := ./loja\nrun ::= x\nrun: CFLAGS = -g\nX = a:run\nall:\n\tcc -o loja main.c\n",
            )
            .file("main.c", "")
            .file("util.c", "");
        assert_eq!(makefile_run(&no_run.0), MakeRun::None);
        assert!(commands(&no_run.project(&[RuntimeKind::Cpp])).is_empty());

        // Two run rules: the person picks.
        let twice = Folder::new("make-dois-run");
        twice
            .file("Makefile", "run: a\n\t./a\nrun test: b\n\t./b\n")
            .file("main.c", "")
            .file("util.c", "");
        assert_eq!(
            makefile_run(&twice.0),
            MakeRun::Ambiguous(vec![
                "Makefile: run (linha 1)".into(),
                "Makefile: run (linha 3)".into()
            ])
        );
        let project = twice.project(&[RuntimeKind::Cpp]);
        assert!(commands(&project).is_empty());
        assert_eq!(has_ambiguous_entry(&project), !cfg!(windows));

        // Two Makefile names (make would pick one silently): the person picks.
        let two_files = Folder::new("make-dois-arquivos");
        two_files
            .file("GNUmakefile", "run:\n\t./a\n")
            .file("Makefile", "run:\n\t./b\n");
        if matches!(makefile_run(&two_files.0), MakeRun::Ambiguous(_)) {
            assert!(commands(&two_files.project(&[RuntimeKind::Cpp])).is_empty());
        } else {
            panic!("{:?}", makefile_run(&two_files.0));
        }

        // Rules from an included file cannot be read here: nothing is started.
        let included = Folder::new("make-include");
        included
            .file("Makefile", "include regras.mk\nrun:\n\t./a\n")
            .file("regras.mk", "run:\n\t./b\n");
        assert_eq!(makefile_run(&included.0), MakeRun::None);

        // CMake wins over a Makefile beside it.
        let both = Folder::new("make-e-cmake");
        both.file("Makefile", "run:\n\t./x\n")
            .file("CMakeLists.txt", "add_executable(loja main.c)\n");
        assert!(!commands(&both.project(&[RuntimeKind::Cpp])).contains(&"make run".to_owned()));
    }

    #[test]
    fn a_language_the_project_does_not_have_is_never_started() {
        let node = Folder::new("node-com-perl");
        node.file("main.pl", "print 1;");
        assert!(commands(&node.project(&[RuntimeKind::Node])).is_empty());
    }
}
