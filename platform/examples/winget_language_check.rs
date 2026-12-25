//! Installs one language the way **Preparar ambiente** does on Windows, then checks that the
//! app finds the installed version (D-04). Run on a CI Windows runner, never on a person's
//! computer: it installs software for the whole machine.
//!
//! `cargo run -p localcodepilot-platform --example winget_language_check -- <language>`
//! where `<language>` is python, java, php, node, go or dart.

use localcodepilot_core::environments::InstallationStepKind;
use localcodepilot_platform::installations::{
    VERSION_TIMEOUT, VersionAnswer, WindowsWingetProvider, read_version, refreshed_environment_path,
};
use std::{env, path::Path, process::Command};

/// winget's "no newer version" and "already installed" answers: the version is there.
const ALREADY_INSTALLED: [i32; 2] = [-1978335189, -1978335135];

fn main() {
    let language = env::args().nth(1).unwrap_or_default();
    let winget = WindowsWingetProvider;
    let folder = env::temp_dir();
    let any = |_: &str, _: &str| None;
    let (step, program, args): (_, &str, &[&str]) = match language.as_str() {
        "python" => (
            winget.resolve_python_installation("*", &folder, any),
            "python",
            &["--version"],
        ),
        "java" => (
            winget.resolve_java_installation("*", &folder, any),
            "java",
            &["-version"],
        ),
        "php" => (
            winget.resolve_php_installation("*", &folder, any),
            "php",
            &["--version"],
        ),
        "node" => (
            winget.resolve_node_installation("*", &folder, any),
            "node",
            &["--version"],
        ),
        "go" => (
            winget.resolve_go_installation("*", &folder, any),
            "go",
            &["version"],
        ),
        "dart" => (
            winget.resolve_dart_installation("*", &folder, any),
            "dart",
            &["--version"],
        ),
        other => fail(&format!("linguagem desconhecida: {other:?}")),
    };
    let step = step.unwrap_or_else(|error| fail(&error));
    println!(
        "etapa: {} ({})",
        step.label,
        step.source.unwrap_or_default()
    );
    let InstallationStepKind::Command {
        program: installer,
        args: installer_args,
        ..
    } = step.kind
    else {
        fail("a etapa não é um comando");
    };
    let version = installer_args
        .iter()
        .position(|arg| arg == "--version")
        .and_then(|index| installer_args.get(index + 1))
        .cloned()
        .unwrap_or_else(|| fail("a etapa não fixa a versão"));
    println!("$ {installer} {}", installer_args.join(" "));
    let status = Command::new(&installer)
        .args(&installer_args)
        .status()
        .unwrap_or_else(|error| fail(&format!("o winget não rodou: {error}")));
    let code = status.code().unwrap_or(-1);
    if !status.success() && !ALREADY_INSTALLED.contains(&code) {
        fail(&format!("o winget terminou com o código {code}"));
    }

    // The app looks for the program again in the PATH it reloads after an installation.
    let path = refreshed_environment_path().unwrap_or_else(|error| fail(&error));
    // Major, minor and patch: a program that was already on the machine (the runner has PHP
    // 8.5 in c:\tools) must not pass for the one winget installed.
    let wanted: String = version.split('.').take(3).collect::<Vec<_>>().join(".");
    let mut seen = Vec::new();
    for folder in env::split_paths(&path) {
        for name in [format!("{program}.exe"), format!("{program}.bat")] {
            let candidate = folder.join(&name);
            if !candidate.is_file() {
                continue;
            }
            let answer = read_version(&candidate, args, Some(path.as_os_str()), VERSION_TIMEOUT);
            if let VersionAnswer::Version(text) = &answer
                && contains_version(text, &wanted)
            {
                println!("ok: {} responde {}", show(&candidate), text.trim());
                return;
            }
            seen.push(format!("{} -> {answer:?}", show(&candidate)));
        }
    }
    fail(&format!(
        "nenhum {program} no PATH do app responde a versão {wanted}. Encontrados: {seen:#?}"
    ));
}

/// "Python 3.14.2", "v24.12.0", "go version go1.25.5", "openjdk 25.0.1", "Dart SDK version: 3.10.4".
fn contains_version(text: &str, wanted: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .any(|token| token == wanted || token.starts_with(&format!("{wanted}.")))
}

fn show(path: &Path) -> String {
    path.display().to_string()
}

fn fail(message: &str) -> ! {
    eprintln!("falhou: {message}");
    std::process::exit(1);
}
