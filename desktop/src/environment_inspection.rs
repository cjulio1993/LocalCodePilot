//! Inspecting a project's environment: installed runtimes and PHP extensions, version
//! requirements, manifest errors and whether dependencies still need installing.

use super::*;

pub(super) fn inspect_project_environment(
    project: &Project,
    processes: &[ProjectProcess],
    environment_path: Option<&OsStr>,
) -> ProjectEnvironment {
    let runtime_inventory = inspect_runtime_inventory(environment_path);
    inspect_project_environment_with_inventory(
        project,
        processes,
        environment_path,
        &runtime_inventory,
    )
}

pub(super) fn inspect_runtime_inventory(environment_path: Option<&OsStr>) -> RuntimeInventory {
    RuntimeInventory {
        node: inspect_program("node", &["--version"], environment_path),
        python: inspect_program("python", &["--version"], environment_path),
        php: inspect_program(
            "php",
            &["-r", "echo PHP_VERSION, PHP_EOL;"],
            environment_path,
        ),
        java: inspect_program("java", &["-version"], environment_path),
        go: inspect_program("go", &["version"], environment_path),
        dart: inspect_program("dart", &["--version"], environment_path),
        babashka: inspect_program("bb", &["--version"], environment_path),
        stack: inspect_program("stack", &["--version"], environment_path),
        zig: inspect_program("zig", &["version"], environment_path),
        php_extensions: inspect_php_extensions(environment_path),
    }
}

pub(super) fn inspect_project_environment_with_inventory(
    project: &Project,
    processes: &[ProjectProcess],
    environment_path: Option<&OsStr>,
    runtime_inventory: &RuntimeInventory,
) -> ProjectEnvironment {
    let project_processes: Vec<_> = processes
        .iter()
        .filter(|process| process.project_path == project.path)
        .collect();
    // Read once here, not on every frame (T088).
    let pl_language = localcodepilot_runtime::entry_languages::pl_language(&project.path);
    let mut missing_programs = Vec::new();
    let mut missing_dependencies = Vec::new();
    let mut install_steps = Vec::new();
    let mut required_php_extensions = project_processes
        .iter()
        .map(|process| process.working_directory.as_path())
        .chain(std::iter::once(project.path.as_path()))
        .flat_map(|directory| detect_php_extensions(directory, &project.path))
        .collect::<Vec<_>>();
    required_php_extensions.sort();
    required_php_extensions.dedup();
    let missing_php_extensions = required_php_extensions
        .into_iter()
        .filter(|extension| !runtime_inventory.php_extensions.contains(extension))
        .collect::<Vec<_>>();
    let mut runtime_requirements = Vec::new();
    for directory in project_processes
        .iter()
        .map(|process| process.working_directory.as_path())
        .chain(std::iter::once(project.path.as_path()))
    {
        let Some(mut requirement) = detect_node_requirement(directory, &project.path) else {
            continue;
        };
        if runtime_requirements
            .iter()
            .any(|existing: &RuntimeRequirement| {
                existing.version == requirement.version && existing.source == requirement.source
            })
        {
            continue;
        }
        requirement.status =
            runtime_requirement_status(&requirement, runtime_inventory.node.as_ref());
        runtime_requirements.push(requirement);
    }
    for directory in project_processes
        .iter()
        .map(|process| process.working_directory.as_path())
        .chain(std::iter::once(project.path.as_path()))
    {
        for (detected, inventory) in [
            (
                detect_python_requirement(directory, &project.path),
                runtime_inventory.python.as_ref(),
            ),
            (
                detect_php_requirement(directory, &project.path),
                runtime_inventory.php.as_ref(),
            ),
            (
                detect_java_requirement(directory, &project.path),
                runtime_inventory.java.as_ref(),
            ),
            (
                detect_go_requirement(directory, &project.path),
                runtime_inventory.go.as_ref(),
            ),
            (
                detect_dart_requirement(directory, &project.path),
                runtime_inventory.dart.as_ref(),
            ),
            (
                detect_clojure_requirement(directory, &project.path),
                runtime_inventory.babashka.as_ref(),
            ),
            (
                detect_clojure_java_requirement(directory, &project.path),
                runtime_inventory.java.as_ref(),
            ),
            (
                detect_haskell_requirement(directory, &project.path),
                runtime_inventory.stack.as_ref(),
            ),
            (
                detect_zig_requirement(directory, &project.path),
                runtime_inventory.zig.as_ref(),
            ),
        ] {
            let Some(mut requirement) = detected else {
                continue;
            };
            if runtime_requirements
                .iter()
                .any(|existing: &RuntimeRequirement| {
                    existing.runtime == requirement.runtime
                        && existing.version == requirement.version
                        && existing.source == requirement.source
                })
            {
                continue;
            }
            requirement.status = runtime_requirement_status(&requirement, inventory);
            runtime_requirements.push(requirement);
        }
    }
    let laravel_constraint = project_processes
        .iter()
        .map(|process| process.working_directory.as_path())
        .chain(std::iter::once(project.path.as_path()))
        .find_map(read_laravel_constraint);

    for process in &project_processes {
        let programs = if process.prepare.is_empty() {
            vec![process.program.clone()]
        } else {
            process
                .prepare
                .iter()
                .map(|step| step.program.clone())
                .collect()
        };
        for program in programs {
            // MSBuild comes with the C/C++ Build Tools: a missing one is a missing compiler.
            if is_msbuild(&program) {
                continue;
            }
            if find_executable(&program, environment_path).is_none()
                && !missing_programs.contains(&program)
            {
                missing_programs.push(program);
            }
        }

        let uses_node = matches!(process.program.as_str(), "npm" | "pnpm" | "yarn" | "bun");
        let missing_node_dependencies = uses_node
            && node_project_needs_dependencies(&process.working_directory)
            && !has_node_dependencies(&process.working_directory, &project.path);
        if missing_node_dependencies {
            if !missing_dependencies.iter().any(|item| item == "Node.js") {
                missing_dependencies.push("Node.js".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == process.program
                    && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: format!("dependências Node.js com {}", process.program),
                    program: process.program.clone(),
                    args: vec!["install".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        let uses_python = process.program == "python"
            || process.program.ends_with("python.exe")
            || process.program.ends_with("/python");
        let requirements_file = process.working_directory.join("requirements.txt");
        let pyproject_file = process.working_directory.join("pyproject.toml");
        let virtual_python = if cfg!(windows) {
            process
                .working_directory
                .join(".venv")
                .join("Scripts")
                .join("python.exe")
        } else {
            process
                .working_directory
                .join(".venv")
                .join("bin")
                .join("python")
        };
        if uses_python
            && (requirements_file.is_file() || pyproject_file.is_file())
            && !virtual_python.is_file()
        {
            if !missing_dependencies.iter().any(|item| item == "Python") {
                missing_dependencies.push("Python".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.label == "ambiente virtual Python"
                    && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: "ambiente virtual Python".into(),
                    program: "python".into(),
                    args: vec!["-m".into(), "venv".into(), ".venv".into()],
                    working_directory: process.working_directory.clone(),
                });
                let args = if requirements_file.is_file() {
                    vec![
                        "-m".into(),
                        "pip".into(),
                        "install".into(),
                        "-r".into(),
                        "requirements.txt".into(),
                    ]
                } else {
                    vec![
                        "-m".into(),
                        "pip".into(),
                        "install".into(),
                        "-e".into(),
                        ".".into(),
                    ]
                };
                install_steps.push(DependencyInstall {
                    label: "dependências Python na .venv".into(),
                    program: virtual_python.to_string_lossy().into_owned(),
                    args,
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        // Stack keeps its build in `.stack-work`; before the first build it also downloads the
        // GHC compiler, which takes a while, so it happens here and not on "Iniciar".
        if process.program == "stack" && !process.working_directory.join(".stack-work").is_dir() {
            if !missing_dependencies
                .iter()
                .any(|item| item == "Haskell (Stack)")
            {
                missing_dependencies.push("Haskell (Stack)".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == "stack" && step.working_directory == process.working_directory
            }) {
                for (label, args) in [
                    (
                        "compilador GHC do projeto (stack setup)",
                        vec!["setup".into()],
                    ),
                    ("dependências Haskell (stack build)", vec!["build".into()]),
                ] {
                    install_steps.push(DependencyInstall {
                        label: label.into(),
                        program: "stack".into(),
                        args,
                        working_directory: process.working_directory.clone(),
                    });
                }
            }
        }

        // Mix keeps the project's dependencies in `deps`. A project that declares none, like
        // the one `mix new` creates, never gets that folder, so it needs nothing.
        if process.program == "mix"
            && mix_project_needs_dependencies(&process.working_directory)
            && !process.working_directory.join("deps").is_dir()
        {
            if !missing_dependencies
                .iter()
                .any(|item| item == "Elixir (Mix)")
            {
                missing_dependencies.push("Elixir (Mix)".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == "mix" && step.working_directory == process.working_directory
            }) {
                // A fresh Elixir has no Hex or Rebar, and `deps.get` would stop to ask for
                // them; each step does nothing when they are already there.
                for (label, tool) in [
                    ("gerenciador de pacotes Hex", "local.hex"),
                    ("ferramenta de build Rebar", "local.rebar"),
                ] {
                    install_steps.push(DependencyInstall {
                        label: label.into(),
                        program: "mix".into(),
                        args: vec![tool.into(), "--force".into(), "--if-missing".into()],
                        working_directory: process.working_directory.clone(),
                    });
                }
                install_steps.push(DependencyInstall {
                    label: "dependências Elixir (mix deps.get)".into(),
                    program: "mix".into(),
                    args: vec!["deps.get".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        // Ruby gems go to the project's vendor/bundle, so a missing folder means they are not
        // installed yet, like Composer's vendor.
        let uses_bundler = matches!(process.program.as_str(), "ruby" | "bundle" | "rackup")
            && process.working_directory.join("Gemfile").is_file();
        if uses_bundler
            && !process
                .working_directory
                .join("vendor")
                .join("bundle")
                .is_dir()
        {
            if !missing_dependencies
                .iter()
                .any(|item| item == "Ruby (Bundler)")
            {
                missing_dependencies.push("Ruby (Bundler)".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == "bundle" && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: "Bundler na pasta do projeto (gems em vendor/bundle)".into(),
                    program: "bundle".into(),
                    args: ["config", "set", "--local", "path", "vendor/bundle"]
                        .map(str::to_owned)
                        .to_vec(),
                    working_directory: process.working_directory.clone(),
                });
                install_steps.push(DependencyInstall {
                    label: "dependências Ruby (bundle install)".into(),
                    program: "bundle".into(),
                    args: vec!["install".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        let uses_composer = process.program == "composer"
            || (process.program == "php"
                && process.working_directory.join("composer.json").is_file());
        let missing_composer_dependencies = uses_composer
            && !has_dependency_directory(&process.working_directory, &project.path, "vendor");
        if missing_composer_dependencies {
            if !missing_dependencies.iter().any(|item| item == "Composer") {
                missing_dependencies.push("Composer".to_owned());
            }
            if find_executable("composer", environment_path).is_none()
                && !missing_programs.iter().any(|item| item == "composer")
            {
                missing_programs.push("composer".to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == "composer" && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: "dependências Composer".into(),
                    program: "composer".into(),
                    args: vec!["install".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }

        // A cloned Laravel project has `.env.example` but no `.env`, and answers every page with
        // an error until it has one with an application key. The key needs `vendor`, so these
        // steps come after Composer.
        let serves_laravel = process.program == "php"
            && process
                .args
                .first()
                .is_some_and(|argument| argument == "artisan");
        let directory = &process.working_directory;
        // Lumen serves with `php -S` from its root and has no `key:generate`: only the copy.
        let serves_lumen = process.program == "php"
            && process
                .args
                .first()
                .is_some_and(|argument| argument == "-S")
            && directory.join("artisan").is_file();
        if (serves_laravel || serves_lumen)
            && directory.join(".env.example").is_file()
            && !directory.join(".env").is_file()
            && !install_steps.iter().any(|step: &DependencyInstall| {
                step.args.first().is_some_and(|argument| argument == "-r")
                    && step.working_directory == *directory
            })
        {
            let framework = if serves_laravel { "Laravel" } else { "Lumen" };
            let configuration = format!("configuração do {framework}");
            if !missing_dependencies.contains(&configuration) {
                missing_dependencies.push(configuration);
            }
            install_steps.push(DependencyInstall {
                label: "Criar o arquivo .env a partir de .env.example".into(),
                program: "php".into(),
                args: vec!["-r".into(), "copy('.env.example', '.env');".into()],
                working_directory: directory.clone(),
            });
        }
        if serves_laravel
            && directory.join(".env.example").is_file()
            && !directory.join(".env").is_file()
            && !install_steps.iter().any(|step: &DependencyInstall| {
                step.args
                    .get(1)
                    .is_some_and(|argument| argument == "key:generate")
                    && step.working_directory == *directory
            })
        {
            install_steps.push(DependencyInstall {
                label: "Gerar a chave da aplicação Laravel (APP_KEY)".into(),
                program: "php".into(),
                args: vec!["artisan".into(), "key:generate".into(), "--ansi".into()],
                working_directory: directory.clone(),
            });
            // New projects keep sessions, cache and jobs in SQLite: without tables every page
            // fails with "no such table". The database is new here, so nothing is lost.
            if fs::read_to_string(directory.join(".env.example")).is_ok_and(|example| {
                example
                    .lines()
                    .any(|line| line.trim() == "DB_CONNECTION=sqlite")
            }) {
                install_steps.push(DependencyInstall {
                    label: "Criar as tabelas do banco SQLite (php artisan migrate)".into(),
                    program: "php".into(),
                    args: vec![
                        "artisan".into(),
                        "migrate".into(),
                        "--force".into(),
                        "--no-interaction".into(),
                    ],
                    working_directory: directory.clone(),
                });
            }
        }

        let uses_pub = matches!(process.program.as_str(), "dart" | "flutter");
        let missing_pub_dependencies = uses_pub
            && process.working_directory.join("pubspec.yaml").is_file()
            && !process
                .working_directory
                .join(".dart_tool")
                .join("package_config.json")
                .is_file();
        if missing_pub_dependencies {
            let dependency_name = if process.program == "flutter" {
                "Flutter"
            } else {
                "Dart"
            };
            if !missing_dependencies
                .iter()
                .any(|item| item == dependency_name)
            {
                missing_dependencies.push(dependency_name.to_owned());
            }
            if !install_steps.iter().any(|step: &DependencyInstall| {
                step.program == process.program
                    && step.working_directory == process.working_directory
            }) {
                install_steps.push(DependencyInstall {
                    label: format!("dependências {dependency_name}"),
                    program: process.program.clone(),
                    args: vec!["pub".into(), "get".into()],
                    working_directory: process.working_directory.clone(),
                });
            }
        }
    }

    missing_programs.sort();
    missing_dependencies.sort();
    let databases = detect_database_requirements(&project.path)
        .into_iter()
        .map(|database| {
            let available = if database.engine == DatabaseEngine::Sqlite {
                probe_sqlite_database(&database, &project.path)
            } else {
                probe_local_tcp(&database)
            };
            // Only a server that answers is logged into; nothing to test on a closed port.
            let connection = (available == Some(true))
                .then(|| {
                    test_connection(
                        &database,
                        &read_credentials(&database),
                        DATABASE_LOGIN_TIMEOUT,
                    )
                })
                .flatten();
            let managed = managed_info(&database);
            DatabaseStatus {
                requirement: database,
                available,
                connection,
                managed,
            }
        })
        .collect();
    let missing_compiler = project_processes
        .iter()
        .any(|process| compiles_cpp(process))
        && !localcodepilot_runtime::build_languages::cpp_compiler_available(environment_path);
    if missing_compiler && cfg!(target_os = "macos") {
        // make comes with the Apple command line tools.
        missing_programs.retain(|program| program != "make");
    }
    ProjectEnvironment {
        command_count: project_processes.len(),
        missing_programs,
        missing_compiler,
        missing_dependencies,
        install_steps,
        runtime_requirements,
        missing_php_extensions,
        laravel_constraint,
        databases,
        manifest_errors: manifest_errors(&project.path),
        ambiguous_entry: localcodepilot_runtime::entry_languages::ambiguous_entries(project),
        pl_language_unclear: project.runtimes.contains(&RuntimeKind::Perl)
            && pl_language == Some(localcodepilot_runtime::entry_languages::PlLanguage::Unclear),
        pl_entry: pl_language.is_some(),
        detected_commands: project_processes
            .iter()
            .map(|process| {
                let folder = process
                    .working_directory
                    .strip_prefix(&project.path)
                    .ok()
                    .filter(|relative| !relative.as_os_str().is_empty())
                    .map_or_else(
                        || "pasta do projeto".to_owned(),
                        |relative| relative.display().to_string(),
                    );
                // Compile steps come first, as the confirmation shows them (T028.02).
                let command = process
                    .prepare
                    .iter()
                    .map(localcodepilot_core::processes::PrepareStep::command_line)
                    .chain(std::iter::once(process.command_line()))
                    .collect::<Vec<_>>()
                    .join(" → ");
                (process.name.clone(), command, folder)
            })
            .collect(),
    }
}

/// JSON manifests in the project folder that exist but are not valid JSON. Without this the
/// project only shows that nothing can be started, with no reason.
pub(super) fn manifest_errors(project_path: &Path) -> Vec<String> {
    ["package.json", "composer.json"]
        .into_iter()
        .filter_map(|name| {
            let contents = fs::read_to_string(project_path.join(name)).ok()?;
            let error = serde_json::from_str::<serde_json::Value>(&contents).err()?;
            Some(format!("{name} inválido (linha {})", error.line()))
        })
        .collect()
}

pub(super) fn inspect_php_extensions(environment_path: Option<&OsStr>) -> HashSet<String> {
    let args = vec!["-m".to_owned()];
    let Ok(output) = installation_command("php", &args, environment_path)
        .and_then(|mut command| command.output().map_err(|error| error.to_string()))
    else {
        return HashSet::new();
    };
    if !output.status.success() {
        return HashSet::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('['))
        .map(|line| line.to_ascii_lowercase().replace('-', "_"))
        .collect()
}

pub(super) fn runtime_requirement_status(
    requirement: &RuntimeRequirement,
    inventory: Option<&ProgramInventory>,
) -> RequirementStatus {
    match inventory {
        Some(inventory)
            if requirement.version.recommended
                || runtime_version_matches(&requirement.version.value, &inventory.version)
                    != Some(false) =>
        {
            RequirementStatus::Available {
                version: inventory.version.clone(),
                path: inventory.path.clone(),
            }
        }
        Some(inventory) => RequirementStatus::Incompatible {
            installed_version: inventory.version.clone(),
            required_version: requirement.version.value.clone(),
            path: inventory.path.clone(),
        },
        None => RequirementStatus::Missing,
    }
}

pub(super) fn read_laravel_constraint(directory: &Path) -> Option<String> {
    let contents = fs::read_to_string(directory.join("composer.json")).ok()?;
    let document: serde_json::Value = serde_json::from_str(&contents).ok()?;
    document
        .get("require")?
        .get("laravel/framework")?
        .as_str()
        .map(str::to_owned)
}

pub(super) fn laravel_major(constraint: &str) -> Option<u64> {
    constraint
        .split(|character: char| !character.is_ascii_digit())
        .find(|part| !part.is_empty())?
        .parse()
        .ok()
}

pub(super) fn node_project_needs_dependencies(directory: &Path) -> bool {
    let manifest = directory.join("package.json");
    if !manifest.is_file() {
        return false;
    }
    let Some(document) = fs::read_to_string(manifest)
        .ok()
        .and_then(|contents| serde_json::from_str::<serde_json::Value>(&contents).ok())
    else {
        return true;
    };
    document.get("workspaces").is_some()
        || [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ]
        .iter()
        .any(|key| {
            document
                .get(*key)
                .and_then(serde_json::Value::as_object)
                .is_some_and(|items| !items.is_empty())
        })
}

/// Whether a Mix project, or an app of its umbrella, declares a dependency `mix deps.get`
/// fetches. Dependencies between the apps of one umbrella are not fetched.
pub(super) fn mix_project_needs_dependencies(directory: &Path) -> bool {
    let declares = |manifest: &Path| {
        fs::read_to_string(manifest).is_ok_and(|contents| {
            contents.lines().any(|line| {
                let code = line.split('#').next().unwrap_or_default();
                code.contains("{:") && !code.contains("in_umbrella")
            })
        })
    };
    let manifest = directory.join("mix.exs");
    if !manifest.is_file() {
        return false;
    }
    declares(&manifest)
        || fs::read_dir(directory.join("apps")).is_ok_and(|apps| {
            apps.flatten()
                .any(|app| declares(&app.path().join("mix.exs")))
        })
}

pub(super) fn has_node_dependencies(directory: &Path, project_root: &Path) -> bool {
    has_dependency_directory(directory, project_root, "node_modules")
        || has_dependency_file(directory, project_root, ".pnp.cjs")
        || has_dependency_file(directory, project_root, ".pnp.js")
        || has_dependency_file(directory, project_root, ".yarn/install-state.gz")
}

pub(super) fn has_dependency_directory(directory: &Path, project_root: &Path, name: &str) -> bool {
    has_project_ancestor_entry(directory, project_root, name, Path::is_dir)
}

pub(super) fn has_dependency_file(directory: &Path, project_root: &Path, name: &str) -> bool {
    has_project_ancestor_entry(directory, project_root, name, Path::is_file)
}

pub(super) fn has_project_ancestor_entry(
    directory: &Path,
    project_root: &Path,
    name: &str,
    matches: impl Fn(&Path) -> bool,
) -> bool {
    let mut current = Some(directory);
    while let Some(path) = current {
        if !path.starts_with(project_root) {
            break;
        }
        if matches(&path.join(name)) {
            return true;
        }
        if path == project_root {
            break;
        }
        current = path.parent();
    }
    false
}

pub(super) fn is_localcodepilot_qa_project(path: &Path) -> bool {
    let normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    normalized.contains("/localcodepilot/qa/")
        || normalized.contains("/localcodepilot/tests/fixtures/")
}
