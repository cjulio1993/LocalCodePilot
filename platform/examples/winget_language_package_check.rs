//! Installs one language of `LANGUAGE_PACKAGES` the way **Preparar ambiente** does on Windows
//! (T085), then checks that the app finds the installed version in the PATH it reloads and
//! that a small program runs. Run on a CI Windows runner, never on a person's computer: it
//! installs software for the whole machine.
//!
//! `cargo run -p localcodepilot-platform --example winget_language_package_check -- <language>`
//! where `<language>` is a `LanguagePackage::language`, in any case (ruby, julia, elixir...).

use localcodepilot_core::environments::InstallationStepKind;
use localcodepilot_platform::installations::{
    LANGUAGE_PACKAGES, VERSION_TIMEOUT, VersionAnswer, WindowsWingetProvider, find_executable,
    read_version, refreshed_environment_path,
};
use std::{env, process::Command};

/// winget's "no newer version" and "already installed" answers, and an MSI that says another
/// version is installed (1638; the runner image brings sbt): the program is there.
const ALREADY_INSTALLED: [i32; 3] = [-1978335189, -1978335135, -1978334963];

fn main() {
    let language = env::args().nth(1).unwrap_or_default().to_lowercase();
    let package = LANGUAGE_PACKAGES
        .iter()
        .find(|package| package.language.to_lowercase() == language)
        .unwrap_or_else(|| fail(&format!("linguagem desconhecida: {language:?}")));
    let steps = WindowsWingetProvider
        .resolve_language_installation(package, &env::temp_dir())
        .unwrap_or_else(|error| fail(&error));
    // The version of the language's own package (the last one: Elixir after Erlang), as
    // major.minor.patch, which the program must answer: one already on the runner must not
    // pass for the installed one.
    let wanted = steps
        .last()
        .and_then(|step| match &step.kind {
            InstallationStepKind::Command { args, .. } => args
                .iter()
                .position(|arg| arg == "--version")
                .and_then(|index| args.get(index + 1))
                .cloned(),
            _ => None,
        })
        .map(|version| {
            version
                .split('-')
                .next()
                .unwrap_or_default()
                .split('.')
                .take(3)
                .collect::<Vec<_>>()
                .join(".")
        })
        .unwrap_or_else(|| fail("a etapa não fixa a versão"));
    for step in steps {
        println!(
            "etapa: {} ({})",
            step.label,
            step.source.unwrap_or_default()
        );
        let InstallationStepKind::Command { program, args, .. } = step.kind else {
            fail("a etapa não é um comando");
        };
        println!("$ {program} {}", args.join(" "));
        let status = Command::new(&program)
            .args(&args)
            .status()
            .unwrap_or_else(|error| fail(&format!("o winget não rodou: {error}")));
        let code = status.code().unwrap_or(-1);
        if !status.success() && !ALREADY_INSTALLED.contains(&code) {
            fail(&format!("o winget terminou com o código {code}"));
        }
    }

    // The app looks for the program again in the PATH it reloads after an installation,
    // which includes the folders where these languages install themselves.
    let path = refreshed_environment_path().unwrap_or_else(|error| fail(&error));
    let (program, args) = package.verify;
    if find_executable(program, Some(path.as_os_str())).is_none() {
        fail(&format!(
            "o app não encontra {program} depois da instalação. PATH: {}",
            path.to_string_lossy()
        ));
    }
    let mut seen = Vec::new();
    let mut found = false;
    'folders: for folder in env::split_paths(&path) {
        for extension in ["exe", "bat", "cmd"] {
            let candidate = folder.join(format!("{program}.{extension}"));
            if !candidate.is_file() {
                continue;
            }
            let answer = read_version(
                &candidate,
                args,
                Some(path.as_os_str()),
                VERSION_TIMEOUT * 6,
            );
            if let VersionAnswer::Version(text) = &answer
                && contains_version(text, &wanted)
            {
                println!(
                    "ok: {} responde a versão instalada {wanted}",
                    candidate.display()
                );
                found = true;
                break 'folders;
            }
            seen.push(format!("{} -> {answer:?}", candidate.display()));
        }
    }
    if !found {
        fail(&format!(
            "nenhum {program} no PATH do app responde a versão {wanted}. Encontrados: {seen:#?}"
        ));
    }

    // A small program, as a project would run.
    let hello: Option<(&str, Vec<&str>)> = match package.language {
        "Ruby" => Some(("ruby", vec!["-e", "puts 'lcp-ok'"])),
        "Julia" => Some(("julia", vec!["-e", "println(\"lcp-ok\")"])),
        "Perl" => Some(("perl", vec!["-e", "print qq(lcp-ok\\n)"])),
        "R" => Some(("Rscript", vec!["-e", "cat('lcp-ok\\n')"])),
        "Lua" => Some(("lua", vec!["-e", "print('lcp-ok')"])),
        "Deno" => Some(("deno", vec!["eval", "console.log('lcp-ok')"])),
        "Elixir" => Some(("elixir", vec!["-e", "IO.puts(\"lcp-ok\")"])),
        _ => None,
    };
    if let Some((program, args)) = hello {
        let executable = find_executable(program, Some(path.as_os_str()))
            .unwrap_or_else(|| fail(&format!("{program} não encontrado")));
        let output = Command::new(localcodepilot_core::paths::plain_path(&executable))
            .args(&args)
            .env("PATH", &path)
            .output()
            .unwrap_or_else(|error| fail(&format!("{program} não rodou: {error}")));
        let text = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() || !text.contains("lcp-ok") {
            fail(&format!(
                "o programa de teste falhou: {} / {}",
                text.trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        println!("ok: o programa de teste rodou ({program})");
    }
}

/// "ruby 3.4.13 (...)", "This is perl 5, version 42 ... (v5.42.3)", "Elixir 1.20.5".
fn contains_version(text: &str, wanted: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .any(|token| token == wanted || token.starts_with(&format!("{wanted}.")))
}

fn fail(message: &str) -> ! {
    eprintln!("falhou: {message}");
    std::process::exit(1);
}
