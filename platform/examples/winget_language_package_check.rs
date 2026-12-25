//! Installs one language of `LANGUAGE_PACKAGES` the way **Preparar ambiente** does on Windows
//! (T085), then checks that the app finds its program in the PATH it reloads and that a small
//! program runs. Run on a CI Windows runner, never on a person's computer: it installs software
//! for the whole machine.
//!
//! `cargo run -p localcodepilot-platform --example winget_language_package_check -- <language>`
//! where `<language>` is a `LanguagePackage::language`, in any case (ruby, julia, elixir...).

use localcodepilot_core::environments::InstallationStepKind;
use localcodepilot_platform::installations::{
    LANGUAGE_PACKAGES, VERSION_TIMEOUT, VersionAnswer, WindowsWingetProvider, find_executable,
    read_version, refreshed_environment_path,
};
use std::{env, process::Command};

/// winget's "no newer version" and "already installed" answers: the package is there.
const ALREADY_INSTALLED: [i32; 2] = [-1978335189, -1978335135];

fn main() {
    let wanted = env::args().nth(1).unwrap_or_default().to_lowercase();
    let package = LANGUAGE_PACKAGES
        .iter()
        .find(|package| package.language.to_lowercase() == wanted)
        .unwrap_or_else(|| fail(&format!("linguagem desconhecida: {wanted:?}")));
    let steps = WindowsWingetProvider
        .resolve_language_installation(package, &env::temp_dir())
        .unwrap_or_else(|error| fail(&error));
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
    let executable = find_executable(program, Some(path.as_os_str())).unwrap_or_else(|| {
        fail(&format!(
            "o app não encontra {program} depois da instalação. PATH: {}",
            path.to_string_lossy()
        ))
    });
    match read_version(
        &executable,
        args,
        Some(path.as_os_str()),
        VERSION_TIMEOUT * 6,
    ) {
        VersionAnswer::Version(text) => println!(
            "ok: {} responde {}",
            executable.display(),
            text.lines().next().unwrap_or_default().trim()
        ),
        other => fail(&format!(
            "{} não respondeu: {other:?}",
            executable.display()
        )),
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

fn fail(message: &str) -> ! {
    eprintln!("falhou: {message}");
    std::process::exit(1);
}
