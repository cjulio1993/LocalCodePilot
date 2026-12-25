//! Installs a language started from one entry file (COBOL, Fortran, Pascal, Assembly: T086;
//! Racket, Common Lisp, D, Nim, OCaml, Ada, Erlang, Groovy: T087; Prolog: T088) the way "Preparar ambiente"
//! does and starts a one-file project the way Iniciar does, on a clean Windows machine in CI:
//! `cargo run -p localcodepilot-runtime --example compiled_language_check -- cobol`.
//!
//! The project is detected, its command comes from the app's own detection, the compile steps
//! run with the PATH the app reloads after an installation, and the program must print
//! `lcp-ok <language>`.

use localcodepilot_core::{
    environments::InstallationStepKind, paths::plain_path, projects::Project,
};
use localcodepilot_platform::installations::{
    LANGUAGE_PACKAGES, VERSION_TIMEOUT, VersionAnswer, WindowsWingetProvider, find_executable,
    read_version, refreshed_environment_path, tool_environment,
};
use std::{env, fs, process::Command};

/// winget's "no newer version" and "already installed" answers, and an MSI that says another
/// version is installed (1638): the program is there.
const ALREADY_INSTALLED: [i32; 3] = [-1978335189, -1978335135, -1978334963];

fn main() {
    let language = env::args().nth(1).unwrap_or_default().to_lowercase();
    let package = LANGUAGE_PACKAGES
        .iter()
        .find(|package| package.language.to_lowercase().replace(' ', "-") == language)
        .unwrap_or_else(|| fail(&format!("linguagem desconhecida: {language:?}")));
    let (file, source) = sample(package.language);

    let work = env::temp_dir().join(format!("lcp-t086-{language}"));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap_or_else(|error| fail(&error.to_string()));
    let steps = WindowsWingetProvider
        .resolve_language_installation(package, &work)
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
            .unwrap_or_else(|error| fail(&format!("{program} não rodou: {error}")));
        let code = status.code().unwrap_or(-1);
        if !status.success() && !(program == "winget" && ALREADY_INSTALLED.contains(&code)) {
            fail(&format!("{program} terminou com o código {code}"));
        }
    }

    // The app looks for the programs again in the PATH it reloads after an installation,
    // which includes the folders where these languages install themselves.
    let path = refreshed_environment_path().unwrap_or_else(|error| fail(&error));
    let (program, args) = package.verify;
    let verified = std::iter::once((program, args)).chain(
        package
            .brings
            .iter()
            .map(|program| (*program, &["--version"][..])),
    );
    for (program, args) in verified {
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
            VersionAnswer::Version(text) => {
                println!("ok: {} responde: {}", executable.display(), text.trim());
            }
            answer => fail(&format!("{program} não respondeu: {answer:?}")),
        }
    }

    // The project, as Iniciar starts it.
    let folder = work.join("projeto");
    fs::create_dir_all(&folder).unwrap_or_else(|error| fail(&error.to_string()));
    fs::write(folder.join(file), source).unwrap_or_else(|error| fail(&error.to_string()));
    let kinds = localcodepilot_runtime::detect(&folder);
    let project = Project::new(folder.clone(), kinds.clone());
    let processes = localcodepilot_runtime::detect_processes(&project);
    let Some(process) = processes.first() else {
        fail(&format!(
            "o app não achou como iniciar o projeto: linguagens {kinds:?}, processos {:?}",
            processes
                .iter()
                .map(|process| process.command_line())
                .collect::<Vec<_>>()
        ));
    };
    println!("processo: {} · {}", process.name, process.command_line());
    let built = std::path::Path::new(&process.program);
    if built.is_absolute()
        && let Some(parent) = built.parent()
    {
        fs::create_dir_all(parent).unwrap_or_else(|error| fail(&error.to_string()));
    }
    for step in &process.prepare {
        println!("$ {}", step.command_line());
        let executable = find_executable(&step.program, Some(path.as_os_str()))
            .unwrap_or_else(|| fail(&format!("{} não encontrado", step.program)));
        let output = Command::new(plain_path(&executable))
            .args(&step.args)
            .current_dir(&folder)
            .env("PATH", &path)
            .envs(tool_environment(&executable))
            .output()
            .unwrap_or_else(|error| fail(&format!("{} não rodou: {error}", step.program)));
        if !output.status.success() {
            fail(&format!(
                "a compilação falhou: {} / {}",
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    // A compiled program is a path; an interpreter is looked up in the PATH, as the app does.
    let program = find_executable(&process.program, Some(path.as_os_str()))
        .unwrap_or_else(|| fail(&format!("{} não encontrado", process.program)));
    let output = Command::new(plain_path(&program))
        .envs(tool_environment(&program))
        .args(&process.args)
        .current_dir(&folder)
        .env("PATH", &path)
        .output()
        .unwrap_or_else(|error| fail(&format!("o programa não rodou: {error}")));
    let text = String::from_utf8_lossy(&output.stdout);
    let wanted = format!("lcp-ok {language}");
    if !output.status.success() || !text.contains(&wanted) {
        fail(&format!(
            "o programa não respondeu {wanted}: {} / {}",
            text.trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    println!(
        "ok: o projeto {} iniciou e respondeu {wanted}",
        package.language
    );
}

/// The entry file of a small project of each language.
fn sample(language: &str) -> (&'static str, &'static str) {
    match language {
        "COBOL" => (
            "main.cob",
            "       IDENTIFICATION DIVISION.\n       PROGRAM-ID. HELLO.\n       PROCEDURE DIVISION.\n           DISPLAY \"lcp-ok cobol\".\n           STOP RUN.\n",
        ),
        "Fortran" => (
            "main.f90",
            "program hello\n  print *, 'lcp-ok fortran'\nend program hello\n",
        ),
        "Pascal" => (
            "main.pas",
            "program hello;\nbegin\n  writeln('lcp-ok pascal');\nend.\n",
        ),
        "Assembly" => (
            "main.asm",
            "default rel\nextern printf\nglobal main\nsection .data\nmsg db \"lcp-ok assembly\", 10, 0\nsection .text\nmain:\n    sub rsp, 40\n    lea rcx, [msg]\n    call printf\n    xor eax, eax\n    add rsp, 40\n    ret\n",
        ),
        "Racket" => (
            "main.rkt",
            "#lang racket/base\n(displayln \"lcp-ok racket\")\n",
        ),
        "Common Lisp" => ("main.lisp", "(format t \"lcp-ok common-lisp~%\")\n"),
        "D" => (
            "main.d",
            "import std.stdio;\nvoid main() { writeln(\"lcp-ok d\"); }\n",
        ),
        "Nim" => ("main.nim", "echo \"lcp-ok nim\"\n"),
        "OCaml" => ("main.ml", "let () = print_endline \"lcp-ok ocaml\"\n"),
        "Ada" => (
            "main.adb",
            "with Ada.Text_IO;\nprocedure Main is\nbegin\n   Ada.Text_IO.Put_Line (\"lcp-ok ada\");\nend Main;\n",
        ),
        "Erlang" => (
            "main.erl",
            "-module(main).\n-export([main/1]).\nmain(_) -> io:format(\"lcp-ok erlang~n\").\n",
        ),
        "Groovy" => ("main.groovy", "println \"lcp-ok groovy\"\n"),
        "Prolog" => (
            "main.pl",
            ":- initialization(main, main).\nmain :- write('lcp-ok prolog'), nl.\n",
        ),
        other => fail(&format!("sem projeto de exemplo para {other}")),
    }
}

fn fail(message: &str) -> ! {
    eprintln!("falhou: {message}");
    std::process::exit(1);
}
