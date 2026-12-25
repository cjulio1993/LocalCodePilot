//! Support for preparing a project: Laravel migration files, resolving and running the
//! installation plan, Composer, PHP extensions, compilers and dependency error hints.

use super::*;

pub(super) fn composer_security_advisory(details: &str) -> bool {
    let details = details.to_ascii_lowercase();
    details.contains("affected by security advisories")
        || details.contains("block-insecure")
        || (details.contains("security advisories") && details.contains("pksa-"))
}

pub(super) fn create_laravel_migration(
    project_path: &Path,
    project_name: String,
) -> Result<LaravelMigration, String> {
    let composer_path = project_path.join("composer.json");
    let contents = fs::read_to_string(&composer_path)
        .map_err(|error| format!("Não foi possível ler {}: {error}", composer_path.display()))?;
    let document: serde_json::Value = serde_json::from_str(&contents)
        .map_err(|error| format!("O composer.json é inválido: {error}"))?;
    let current_constraint = document
        .get("require")
        .and_then(|require| require.get("laravel/framework"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "laravel/framework não foi encontrado no composer.json".to_owned())?
        .to_owned();
    let (php_version, php_major, php_minor) = installed_php_version()?;
    let (target_major, phase) = if php_major > 8 || (php_major == 8 && php_minor >= 3) {
        (13, LaravelMigrationPhase::Confirm)
    } else if php_major == 8 && php_minor >= 2 {
        (12, LaravelMigrationPhase::Confirm)
    } else {
        (12, LaravelMigrationPhase::Unavailable)
    };

    Ok(LaravelMigration {
        project_path: project_path.to_path_buf(),
        project_name,
        current_constraint,
        target_constraint: format!("^{target_major}.0"),
        php_version,
        phase,
        receiver: None,
        logs: VecDeque::new(),
        preview: None,
        backup_path: None,
        error: None,
    })
}

pub(super) fn installed_php_version() -> Result<(String, u64, u64), String> {
    let mut command = Command::new("php");
    configure_background_command(&mut command);
    let output = command
        .args([
            "-r",
            "echo PHP_MAJOR_VERSION.'.'.PHP_MINOR_VERSION.'.'.PHP_RELEASE_VERSION;",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("Não foi possível consultar a versão do PHP: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Não foi possível consultar a versão do PHP: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let mut parts = version.split('.');
    let major = parts
        .next()
        .and_then(|part| part.parse().ok())
        .ok_or_else(|| format!("Versão do PHP não reconhecida: {version}"))?;
    let minor = parts
        .next()
        .and_then(|part| part.parse().ok())
        .ok_or_else(|| format!("Versão do PHP não reconhecida: {version}"))?;
    Ok((version, major, minor))
}

pub(super) fn prepare_laravel_migration_files(
    composer_json: &str,
    composer_lock: Option<Vec<u8>>,
    target_constraint: &str,
) -> Result<LaravelMigrationFiles, String> {
    let mut document: serde_json::Value = serde_json::from_str(composer_json)
        .map_err(|error| format!("O composer.json é inválido: {error}"))?;
    let require = document
        .get_mut("require")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| "A seção require não foi encontrada no composer.json".to_owned())?;
    let framework = require
        .get_mut("laravel/framework")
        .ok_or_else(|| "laravel/framework não foi encontrado no composer.json".to_owned())?;
    *framework = serde_json::Value::String(target_constraint.to_owned());
    let mut composer_json = serde_json::to_string_pretty(&document)
        .map_err(|error| format!("Não foi possível preparar o composer.json: {error}"))?;
    composer_json.push('\n');
    Ok(LaravelMigrationFiles {
        composer_json,
        composer_lock,
    })
}

pub(super) fn preview_laravel_migration(
    project_path: &Path,
    target_constraint: &str,
    sender: &mpsc::Sender<LaravelMigrationEvent>,
) -> Result<LaravelMigrationFiles, String> {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let preview_directory = std::env::temp_dir()
        .join("LocalCodePilot")
        .join(format!("laravel-preview-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&preview_directory)
        .map_err(|error| format!("Não foi possível criar a cópia temporária: {error}"))?;

    let result = (|| {
        let composer_json = fs::read_to_string(project_path.join("composer.json"))
            .map_err(|error| format!("Não foi possível ler composer.json: {error}"))?;
        let composer_lock = fs::read(project_path.join("composer.lock")).ok();
        let files =
            prepare_laravel_migration_files(&composer_json, composer_lock, target_constraint)?;
        fs::write(
            preview_directory.join("composer.json"),
            &files.composer_json,
        )
        .map_err(|error| format!("Não foi possível preparar composer.json: {error}"))?;
        if let Some(lock) = &files.composer_lock {
            fs::write(preview_directory.join("composer.lock"), lock)
                .map_err(|error| format!("Não foi possível copiar composer.lock: {error}"))?;
        }
        let _ = sender.send(LaravelMigrationEvent::Log(format!(
            "Simulando laravel/framework {target_constraint} em {}",
            preview_directory.display()
        )));
        run_laravel_migration_command(
            &preview_directory,
            &[
                "update",
                "laravel/framework",
                "--with-all-dependencies",
                "--no-install",
                "--no-plugins",
                "--no-scripts",
                "--no-interaction",
            ],
            sender,
        )?;
        let composer_json = fs::read_to_string(preview_directory.join("composer.json"))
            .map_err(|error| format!("Não foi possível ler o resultado da simulação: {error}"))?;
        let composer_lock = fs::read(preview_directory.join("composer.lock"))
            .map_err(|error| format!("O Composer não gerou composer.lock: {error}"))?;
        Ok(LaravelMigrationFiles {
            composer_json,
            composer_lock: Some(composer_lock),
        })
    })();

    if preview_directory.starts_with(std::env::temp_dir()) {
        let _ = fs::remove_dir_all(&preview_directory);
    }
    result
}

pub(super) fn apply_laravel_migration_files(
    project_path: &Path,
    files: &LaravelMigrationFiles,
    sender: &mpsc::Sender<LaravelMigrationEvent>,
) -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs();
    let backup_path = std::env::temp_dir()
        .join("LocalCodePilot")
        .join("backups")
        .join(format!("{}-{nonce}", std::process::id()));
    fs::create_dir_all(&backup_path)
        .map_err(|error| format!("Não foi possível criar o backup: {error}"))?;
    let composer_json_path = project_path.join("composer.json");
    let composer_lock_path = project_path.join("composer.lock");
    fs::copy(&composer_json_path, backup_path.join("composer.json"))
        .map_err(|error| format!("Não foi possível salvar o backup de composer.json: {error}"))?;
    let had_lock = composer_lock_path.is_file();
    if had_lock {
        fs::copy(&composer_lock_path, backup_path.join("composer.lock")).map_err(|error| {
            format!("Não foi possível salvar o backup de composer.lock: {error}")
        })?;
    }

    let apply_result = (|| {
        fs::write(&composer_json_path, &files.composer_json)
            .map_err(|error| format!("Não foi possível atualizar composer.json: {error}"))?;
        if let Some(lock) = &files.composer_lock {
            fs::write(&composer_lock_path, lock)
                .map_err(|error| format!("Não foi possível atualizar composer.lock: {error}"))?;
        }
        let _ = sender.send(LaravelMigrationEvent::Log(
            "Manifests aplicados. Instalando dependências sem executar scripts...".into(),
        ));
        run_laravel_migration_command(
            project_path,
            &["install", "--no-scripts", "--no-interaction"],
            sender,
        )
    })();

    if let Err(error) = apply_result {
        let _ = fs::copy(backup_path.join("composer.json"), &composer_json_path);
        if had_lock {
            let _ = fs::copy(backup_path.join("composer.lock"), &composer_lock_path);
        } else if composer_lock_path.is_file() {
            let _ = fs::remove_file(&composer_lock_path);
        }
        return Err(format!(
            "{error}. composer.json e composer.lock foram restaurados. Backup: {}",
            backup_path.display()
        ));
    }

    Ok(backup_path)
}

pub(super) fn run_laravel_migration_command(
    working_directory: &Path,
    args: &[&str],
    sender: &mpsc::Sender<LaravelMigrationEvent>,
) -> Result<(), String> {
    let _ = sender.send(LaravelMigrationEvent::Log(format!(
        "$ composer {}",
        args.join(" ")
    )));
    let process = ProjectProcess {
        id: "laravel-migration".into(),
        project_name: String::new(),
        project_path: working_directory.to_path_buf(),
        working_directory: working_directory.to_path_buf(),
        name: "Migração do Laravel".into(),
        program: "composer".into(),
        args: args.iter().map(|argument| (*argument).to_owned()).collect(),
        state: ProcessState::Starting,
        process_id: None,
        exit_code: None,
        expected_port: None,
        port_override: None,
        prepare: Vec::new(),
    };
    let mut child = process_command(&process)
        .current_dir(plain_path(working_directory))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Não foi possível executar o Composer: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .map(|stdout| spawn_laravel_migration_reader(stdout, sender.clone()));
    let stderr = child
        .stderr
        .take()
        .map(|stderr| spawn_laravel_migration_reader(stderr, sender.clone()));
    let status = child
        .wait()
        .map_err(|error| format!("Não foi possível aguardar o Composer: {error}"))?;
    if let Some(reader) = stdout {
        let _ = reader.join();
    }
    if let Some(reader) = stderr {
        let _ = reader.join();
    }
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "Composer encerrou com código {}",
            status
                .code()
                .map_or_else(|| "desconhecido".into(), |code| code.to_string())
        ))
    }
}

pub(super) fn spawn_laravel_migration_reader(
    reader: impl Read + Send + 'static,
    sender: mpsc::Sender<LaravelMigrationEvent>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            let line = strip_terminal_sequences(&line);
            if sender.send(LaravelMigrationEvent::Log(line)).is_err() {
                break;
            }
        }
    })
}

pub(super) fn resolve_environment_plan(
    project_path: &Path,
    environment: &ProjectEnvironment,
) -> Result<InstallationPlan, String> {
    resolve_environment_plan_with_tools_directory(
        project_path,
        environment,
        managed_bin_directory(),
    )
}

pub(super) fn resolve_environment_plan_with_tools_directory(
    project_path: &Path,
    environment: &ProjectEnvironment,
    tools_directory: Option<PathBuf>,
) -> Result<InstallationPlan, String> {
    let mut steps = Vec::new();
    if environment.missing_compiler {
        steps.extend(compiler_steps(project_path));
    }
    let node_constraints = environment
        .runtime_requirements
        .iter()
        .filter(|requirement| requirement.runtime == RuntimeKind::Node)
        .map(|requirement| requirement.version.value.clone())
        .collect::<Vec<_>>();
    let needs_node = environment.runtime_requirements.iter().any(|requirement| {
        requirement.runtime == RuntimeKind::Node
            && matches!(
                requirement.status,
                RequirementStatus::Missing | RequirementStatus::Incompatible { .. }
            )
    });

    if needs_node {
        let constraint_label = node_constraints.join(" e ");
        let provider = WindowsWingetProvider;
        let install_step =
            provider.resolve_node_installation(
                &constraint_label,
                project_path,
                |_, candidate| {
                    Some(node_constraints.iter().all(|constraint| {
                        node_version_matches(constraint, candidate) != Some(false)
                    }))
                },
            )?;
        let selected_version = command_argument_after(&install_step, "--version")
            .ok_or_else(|| "O plano do Node.js não informou a versão selecionada".to_owned())?;
        steps.push(install_step);
        steps.push(InstallationStep {
            label: "Atualizar o ambiente do LocalCodePilot".into(),
            detail: "Recarregar o PATH de usuário e de sistema".into(),
            source: Some("Windows".into()),
            requires_elevation: false,
            kind: InstallationStepKind::RefreshEnvironment,
        });
        steps.push(InstallationStep {
            label: "Validar Node.js".into(),
            detail: format!("Confirmar a versão instalada ({selected_version})"),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: "node".into(),
                args: vec!["--version".into()],
                version_constraint: Some(selected_version),
            },
        });
        steps.push(InstallationStep {
            label: "Validar npm".into(),
            detail: "Confirmar o gerenciador de pacotes incluído no Node.js".into(),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: "npm".into(),
                args: vec!["--version".into()],
                version_constraint: None,
            },
        });
    }

    for runtime in [
        RuntimeKind::Python,
        RuntimeKind::Java,
        RuntimeKind::Php,
        RuntimeKind::Go,
        RuntimeKind::Dart,
        RuntimeKind::Clojure,
        RuntimeKind::Haskell,
        RuntimeKind::Zig,
    ] {
        let requirements = environment
            .runtime_requirements
            .iter()
            .filter(|requirement| requirement.runtime == runtime)
            .collect::<Vec<_>>();
        if !requirements.iter().any(|requirement| {
            matches!(
                requirement.status,
                RequirementStatus::Missing | RequirementStatus::Incompatible { .. }
            )
        }) {
            continue;
        }
        let constraints = requirements
            .iter()
            .map(|requirement| requirement.version.value.clone())
            .collect::<Vec<_>>();
        let constraint_label = constraints.join(" e ");
        let provider = WindowsWingetProvider;
        let matches_all =
            |_: &str, candidate: &str| {
                Some(constraints.iter().all(|constraint| {
                    runtime_version_matches(constraint, candidate) != Some(false)
                }))
            };
        let install_step = match runtime {
            RuntimeKind::Python => provider.resolve_python_installation(
                &constraint_label,
                project_path,
                matches_all,
            )?,
            RuntimeKind::Java => {
                provider.resolve_java_installation(&constraint_label, project_path, matches_all)?
            }
            RuntimeKind::Php => {
                provider.resolve_php_installation(&constraint_label, project_path, matches_all)?
            }
            RuntimeKind::Go => {
                provider.resolve_go_installation(&constraint_label, project_path, matches_all)?
            }
            RuntimeKind::Dart => {
                provider.resolve_dart_installation(&constraint_label, project_path, matches_all)?
            }
            RuntimeKind::Clojure => provider.resolve_babashka_installation(
                &constraint_label,
                project_path,
                matches_all,
            )?,
            RuntimeKind::Haskell => {
                provider.resolve_stack_installation(&constraint_label, project_path, matches_all)?
            }
            RuntimeKind::Zig => {
                provider.resolve_zig_installation(&constraint_label, project_path, matches_all)?
            }
            // Not installed by the app: Rust, Node and Flutter have their own installers, and
            // the other languages are only recognized for now.
            _ => continue,
        };
        let selected_version = command_argument_after(&install_step, "--version")
            .ok_or_else(|| format!("O plano de {runtime} não informou a versão selecionada"))?;
        steps.push(install_step);
        steps.push(InstallationStep {
            label: "Atualizar o ambiente do LocalCodePilot".into(),
            detail: format!("Recarregar o PATH depois da instalação de {runtime}"),
            source: Some("Windows".into()),
            requires_elevation: false,
            kind: InstallationStepKind::RefreshEnvironment,
        });
        let (program, args) = match runtime {
            RuntimeKind::Python => ("python", vec!["--version".into()]),
            RuntimeKind::Java => ("java", vec!["-version".into()]),
            RuntimeKind::Php => (
                "php",
                vec!["-r".into(), "echo PHP_VERSION, PHP_EOL;".into()],
            ),
            RuntimeKind::Go => ("go", vec!["version".into()]),
            RuntimeKind::Dart => ("dart", vec!["--version".into()]),
            RuntimeKind::Clojure => ("bb", vec!["--version".into()]),
            RuntimeKind::Haskell => ("stack", vec!["--version".into()]),
            RuntimeKind::Zig => ("zig", vec!["version".into()]),
            _ => continue,
        };
        steps.push(InstallationStep {
            label: format!("Validar {runtime}"),
            detail: format!("Confirmar a versão instalada ({selected_version})"),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: program.into(),
                args,
                version_constraint: Some(constraint_label.clone()),
            },
        });
        if runtime == RuntimeKind::Java {
            steps.push(InstallationStep {
                label: "Validar compilador Java".into(),
                detail: "Confirmar o javac fornecido pelo JDK".into(),
                source: None,
                requires_elevation: false,
                kind: InstallationStepKind::VerifyCommand {
                    program: "javac".into(),
                    args: vec!["-version".into()],
                    version_constraint: Some(constraint_label),
                },
            });
        }
    }

    // CMake or Meson for a C/C++ project that compiles before it runs (T028.02).
    for program in environment
        .missing_programs
        .iter()
        .filter(|program| is_build_tool(program))
    {
        steps.push(WindowsWingetProvider.resolve_build_tool_installation(program, project_path)?);
        steps.push(InstallationStep {
            label: "Atualizar o ambiente do LocalCodePilot".into(),
            detail: format!("Recarregar o PATH depois da instalação de {program}"),
            source: Some("Windows".into()),
            requires_elevation: false,
            kind: InstallationStepKind::RefreshEnvironment,
        });
        steps.push(InstallationStep {
            label: format!("Validar {program}"),
            detail: "Confirmar que o programa responde".into(),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: program.clone(),
                args: vec!["--version".into()],
                version_constraint: None,
            },
        });
    }

    // Languages installed from the program the project starts with (T085): one entry per
    // language, even when several of its programs are missing (mix and elixir).
    let mut languages = Vec::new();
    for program in &environment.missing_programs {
        if let Some(package) = language_package_for(program)
            && !languages.contains(&package)
        {
            languages.push(package);
        }
    }
    for package in languages {
        steps.extend(WindowsWingetProvider.resolve_language_installation(package, project_path)?);
        steps.push(InstallationStep {
            label: "Atualizar o ambiente do LocalCodePilot".into(),
            detail: format!(
                "Recarregar o PATH depois da instalação de {}",
                package.language
            ),
            source: Some("Windows".into()),
            requires_elevation: false,
            kind: InstallationStepKind::RefreshEnvironment,
        });
        let (program, args) = package.verify;
        steps.push(InstallationStep {
            label: format!("Validar {}", package.language),
            detail: format!("Confirmar que {program} responde"),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: program.into(),
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                version_constraint: None,
            },
        });
        // The GCC that links Assembly comes with it and must answer too (T086).
        for program in package.brings {
            steps.push(InstallationStep {
                label: format!("Validar {program}"),
                detail: format!("Confirmar que {program} responde"),
                source: None,
                requires_elevation: false,
                kind: InstallationStepKind::VerifyCommand {
                    program: (*program).into(),
                    args: vec!["--version".into()],
                    version_constraint: None,
                },
            });
        }
    }

    if environment
        .missing_programs
        .iter()
        .any(|program| program == "composer")
    {
        let install_directory = tools_directory.clone().ok_or_else(|| {
            "Não foi possível localizar a pasta local de ferramentas do usuário".to_owned()
        })?;
        steps.push(InstallationStep {
            label: "Instalar Composer".into(),
            detail: "Validar o SHA-384 do instalador oficial antes de executá-lo".into(),
            source: Some("getcomposer.org".into()),
            requires_elevation: false,
            kind: InstallationStepKind::InstallComposer { install_directory },
        });
        steps.push(InstallationStep {
            label: "Atualizar o ambiente do LocalCodePilot".into(),
            detail: "Adicionar a pasta gerenciada de ferramentas ao ambiente dos processos".into(),
            source: Some("LocalCodePilot".into()),
            requires_elevation: false,
            kind: InstallationStepKind::RefreshEnvironment,
        });
        steps.push(InstallationStep {
            label: "Validar Composer".into(),
            detail: "Confirmar a instalação do gerenciador de dependências PHP".into(),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: "composer".into(),
                args: vec!["--version".into()],
                version_constraint: None,
            },
        });
    }

    for extension in &environment.missing_php_extensions {
        if !supported_php_extension(extension) {
            return Err(format!(
                "A extensão PHP ext-{extension} requer instalação manual porque ainda não está na lista controlada do LocalCodePilot"
            ));
        }
        steps.push(InstallationStep {
            label: format!("Habilitar extensão PHP {extension}"),
            detail: "Criar backup do php.ini e habilitar somente a extensão declarada".into(),
            source: Some("composer.json".into()),
            requires_elevation: false,
            kind: InstallationStepKind::ConfigurePhpExtension {
                extension: extension.clone(),
            },
        });
        steps.push(InstallationStep {
            label: format!("Validar extensão PHP {extension}"),
            detail: "Confirmar que a extensão foi carregada pelo PHP".into(),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: "php".into(),
                args: vec![
                    "-r".into(),
                    format!(
                        "if (!extension_loaded('{extension}')) {{ exit(1); }} echo PHP_VERSION, PHP_EOL;"
                    ),
                ],
                version_constraint: None,
            },
        });
    }

    let mut package_managers = environment
        .install_steps
        .iter()
        .filter(|step| matches!(step.program.as_str(), "pnpm" | "yarn" | "bun"))
        .map(|step| {
            (
                step.program.clone(),
                node_package_manager_spec(&step.working_directory),
                step.working_directory.clone(),
            )
        })
        .collect::<Vec<_>>();
    // A project without dependencies has no install step, but its start (`pnpm run dev`)
    // still needs the manager: prepare it in the project folder too.
    for manager in ["pnpm", "yarn", "bun"] {
        if environment
            .missing_programs
            .iter()
            .any(|program| program == manager)
            && !package_managers.iter().any(|(name, _, _)| name == manager)
        {
            package_managers.push((
                manager.to_owned(),
                node_package_manager_spec(project_path),
                project_path.to_path_buf(),
            ));
        }
    }
    package_managers.sort();
    package_managers.dedup_by(|left, right| left.0 == right.0 && left.1 == right.1);

    for (manager, spec, working_directory) in package_managers {
        if !environment
            .missing_programs
            .iter()
            .any(|program| program == &manager)
        {
            continue;
        }
        if manager == "bun" {
            let constraint = spec.split_once('@').map_or("latest", |(_, value)| value);
            let provider = WindowsWingetProvider;
            steps.push(provider.resolve_bun_installation(constraint, &working_directory)?);
            steps.push(InstallationStep {
                label: "Atualizar o ambiente do LocalCodePilot".into(),
                detail: "Recarregar o PATH depois da instalação do Bun".into(),
                source: Some("Windows".into()),
                requires_elevation: false,
                kind: InstallationStepKind::RefreshEnvironment,
            });
        } else {
            steps.push(InstallationStep {
                label: "Validar Corepack".into(),
                detail: "Confirmar o gerenciador de ferramentas incluído no Node.js LTS".into(),
                source: None,
                requires_elevation: false,
                kind: InstallationStepKind::VerifyCommand {
                    program: "corepack".into(),
                    args: vec!["--version".into()],
                    version_constraint: None,
                },
            });
            steps.push(InstallationStep {
                label: format!("Preparar {spec}"),
                detail: "Baixar e ativar a versão declarada pelo projeto".into(),
                source: Some("Node.js Corepack".into()),
                requires_elevation: false,
                kind: InstallationStepKind::Command {
                    program: "corepack".into(),
                    args: vec!["install".into(), "--global".into(), spec],
                    working_directory: working_directory.clone(),
                },
            });
            let install_directory = tools_directory.clone().ok_or_else(|| {
                "Não foi possível localizar a pasta local de ferramentas do usuário".to_owned()
            })?;
            steps.push(InstallationStep {
                label: format!("Criar comando {manager}"),
                detail:
                    "Disponibilizar um atalho gerenciado sem alterar a instalação global do Node.js"
                        .into(),
                source: Some("LocalCodePilot".into()),
                requires_elevation: false,
                kind: InstallationStepKind::CreateCorepackShim {
                    manager: manager.clone(),
                    install_directory,
                },
            });
            steps.push(InstallationStep {
                label: "Atualizar o ambiente do LocalCodePilot".into(),
                detail: "Adicionar a pasta gerenciada ao ambiente dos processos".into(),
                source: Some("LocalCodePilot".into()),
                requires_elevation: false,
                kind: InstallationStepKind::RefreshEnvironment,
            });
        }
        steps.push(InstallationStep {
            label: format!("Validar {manager}"),
            detail: "Confirmar o gerenciador usado pelo projeto".into(),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: manager,
                args: vec!["--version".into()],
                version_constraint: None,
            },
        });
    }

    steps.extend(
        environment
            .install_steps
            .iter()
            .map(|step| InstallationStep {
                // Labels that already start with a verb ("Criar", "Gerar") are kept.
                label: if step.label.starts_with(char::is_uppercase) {
                    step.label.clone()
                } else {
                    format!("Instalar {}", step.label)
                },
                detail: format!(
                    "Executar no projeto: {} {}",
                    shown_program(&step.program),
                    step.args.join(" ")
                ),
                source: Some(PROJECT_MANIFEST_SOURCE.into()),
                requires_elevation: false,
                kind: InstallationStepKind::Command {
                    program: step.program.clone(),
                    args: step.args.clone(),
                    working_directory: step.working_directory.clone(),
                },
            }),
    );

    if steps.is_empty() {
        return Err("Não há etapas de preparação para este projeto".into());
    }
    Ok(InstallationPlan {
        project_path: project_path.to_path_buf(),
        title: "Revise as etapas antes de continuar".into(),
        requirements: environment.runtime_requirements.clone(),
        steps,
    })
}

/// Source of the plan steps that install the project's own dependencies.
pub(super) const PROJECT_MANIFEST_SOURCE: &str = "Manifesto do projeto";

/// Error returned when the person cancels a running plan.
pub(super) const PLAN_CANCELLED: &str = "A preparação foi cancelada";

/// The verb of a preparation flow (T001): the card's action ("Instalar dependências" or
/// "Preparar ambiente") names the confirmation, the progress window, the cancel button and
/// every notice, from the first click to the result. It comes from the plan itself: only
/// the project's manifest installs dependencies; anything that changes the machine prepares
/// the environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlanVerb {
    InstallDependencies,
    PrepareEnvironment,
}

impl PlanVerb {
    pub(super) fn of(plan: &InstallationPlan) -> Self {
        if installs_only_dependencies(plan) {
            Self::InstallDependencies
        } else {
            Self::PrepareEnvironment
        }
    }

    /// Title of the confirmation (#101, LCP-SEC-001).
    pub(super) fn confirmation_title(self) -> &'static str {
        match self {
            Self::InstallDependencies => "Instalar dependências deste projeto?",
            Self::PrepareEnvironment => "Preparar este projeto?",
        }
    }

    /// The confirm button and the progress window use the card's action.
    pub(super) fn action(self) -> &'static str {
        match self {
            Self::InstallDependencies => "Instalar dependências",
            Self::PrepareEnvironment => "Preparar ambiente",
        }
    }

    pub(super) fn started(self) -> &'static str {
        match self {
            Self::InstallDependencies => "Instalando dependências em segundo plano...",
            Self::PrepareEnvironment => "Preparando o ambiente em segundo plano...",
        }
    }

    pub(super) fn cancel_button(self) -> &'static str {
        match self {
            Self::InstallDependencies => "Cancelar instalação de dependências",
            Self::PrepareEnvironment => "Cancelar preparação do ambiente",
        }
    }

    pub(super) fn cancelled_before_running(self) -> &'static str {
        match self {
            Self::InstallDependencies => "Instalação de dependências cancelada antes da execução.",
            Self::PrepareEnvironment => "Preparação do ambiente cancelada antes da execução.",
        }
    }

    pub(super) fn cancelled_while_running(self) -> &'static str {
        match self {
            Self::InstallDependencies => "Instalação de dependências cancelada.",
            Self::PrepareEnvironment => "Preparação do ambiente cancelada.",
        }
    }

    pub(super) fn finished(self, ready: bool) -> &'static str {
        match (self, ready) {
            (Self::InstallDependencies, true) => "Dependências instaladas. O projeto está pronto.",
            (Self::PrepareEnvironment, true) => "Ambiente preparado. O projeto está pronto.",
            (Self::InstallDependencies, false) => {
                "As dependências foram instaladas, mas o projeto ainda precisa de atenção."
            }
            (Self::PrepareEnvironment, false) => {
                "O ambiente foi preparado, mas o projeto ainda precisa de atenção."
            }
        }
    }

    pub(super) fn failed(self, error: &str) -> String {
        match self {
            Self::InstallDependencies => {
                format!("Não foi possível instalar as dependências: {error}")
            }
            Self::PrepareEnvironment => format!("Não foi possível preparar o ambiente: {error}"),
        }
    }
}

pub(super) fn plan_window_title(plan: &InstallationPlan) -> &'static str {
    PlanVerb::of(plan).confirmation_title()
}

pub(super) fn plan_confirm_label(plan: &InstallationPlan) -> &'static str {
    PlanVerb::of(plan).action()
}

pub(super) fn installs_only_dependencies(plan: &InstallationPlan) -> bool {
    plan.steps
        .iter()
        .all(|step| step.source.as_deref() == Some(PROJECT_MANIFEST_SOURCE))
}

pub(super) fn command_argument_after(step: &InstallationStep, argument: &str) -> Option<String> {
    let InstallationStepKind::Command { args, .. } = &step.kind else {
        return None;
    };
    args.windows(2)
        .find(|values| values[0] == argument)
        .map(|values| values[1].clone())
}

/// A requirement in the plan's confirmation. A version the project does not declare is not
/// shown as a requirement: only what is installed, "Python 3.13.5 (instalado)" (O-1, T055).
pub(super) fn requirement_line(requirement: &RuntimeRequirement) -> String {
    if requirement.source == localcodepilot_core::environments::RequirementSource::Recommended
        && let RequirementStatus::Available { version, .. } = &requirement.status
    {
        let runtime = requirement.runtime.to_string();
        return if version.starts_with(&runtime) {
            format!("{version} (instalado)")
        } else {
            format!("{runtime} {version} (instalado)")
        };
    }
    let status = match &requirement.status {
        RequirementStatus::Available { version, .. } => format!("instalado: {version}"),
        RequirementStatus::Missing => "não encontrado".into(),
        RequirementStatus::Incompatible {
            installed_version, ..
        } => format!("incompatível: {installed_version}"),
        RequirementStatus::Pending => "verificando".into(),
    };
    format!(
        "{} {} · {status}",
        requirement.runtime, requirement.version.value
    )
}

/// A program path as people read it: without Windows' `\\?\` prefix (O-2, T055). Only for
/// display; the command still runs with the path as it is.
fn shown_program(program: &str) -> String {
    display_path(Path::new(program))
}

pub(super) fn installation_step_command(step: &InstallationStep) -> String {
    match &step.kind {
        // An argument with spaces is quoted, as typed in a terminal (`--override "--wait …"`).
        InstallationStepKind::Command { program, args, .. } => {
            std::iter::once(shown_program(program))
                .chain(args.iter().map(|arg| {
                    if arg.contains(' ') {
                        format!("\"{arg}\"")
                    } else {
                        arg.clone()
                    }
                }))
                .collect::<Vec<_>>()
                .join(" ")
        }
        InstallationStepKind::RefreshEnvironment => "Atualizar PATH".into(),
        InstallationStepKind::VerifyCommand { program, args, .. } => {
            std::iter::once(program.as_str())
                .chain(args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ")
        }
        InstallationStepKind::InstallComposer { install_directory } => format!(
            "baixar e validar https://getcomposer.org/installer em {}",
            install_directory.display()
        ),
        InstallationStepKind::ConfigurePhpExtension { extension } => {
            format!("habilitar ext-{extension} no php.ini")
        }
        InstallationStepKind::VerifyCppCompiler { .. } => {
            if cfg!(windows) {
                format!(
                    "vswhere -latest -products * -requires {}",
                    localcodepilot_runtime::build_languages::MSVC_COMPONENT
                )
            } else if cfg!(target_os = "macos") {
                "xcode-select -p".into()
            } else {
                "cc --version".into()
            }
        }
        InstallationStepKind::CreateCorepackShim {
            manager,
            install_directory,
        } => format!(
            "criar {} em {}",
            if cfg!(windows) {
                format!("{manager}.cmd")
            } else {
                manager.clone()
            },
            install_directory.display()
        ),
    }
}

pub(super) fn run_installation_plan(
    plan: &InstallationPlan,
    sender: &mpsc::Sender<DependencyInstallEvent>,
    cancel: &AtomicBool,
) -> Result<InstallationOutcome, String> {
    // The current PATH plus the language install folders, like the processes the app starts.
    let mut environment_path = refreshed_environment_path().ok();
    for (index, step) in plan.steps.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(PLAN_CANCELLED.into());
        }
        let _ = sender.send(DependencyInstallEvent::Log(format!(
            "[etapa {}/{}] {}",
            index + 1,
            plan.steps.len(),
            step.label
        )));
        let _ = sender.send(DependencyInstallEvent::Log(format!(
            "$ {}",
            installation_step_command(step)
        )));

        match &step.kind {
            InstallationStepKind::RefreshEnvironment => {
                environment_path = Some(refreshed_environment_path()?);
            }
            InstallationStepKind::VerifyCommand {
                program,
                args,
                version_constraint,
            } => {
                let args = args.iter().map(String::as_str).collect::<Vec<_>>();
                let inventory = inspect_program(program, &args, environment_path.as_deref())
                    .ok_or_else(|| format!("{program} não foi encontrado depois da instalação"))?;
                if let Some(constraint) = version_constraint
                    && runtime_version_matches(constraint, &inventory.version) == Some(false)
                {
                    return Err(format!(
                        "{} foi encontrado, mas a versão esperada é {constraint}",
                        inventory.version,
                    ));
                }
                let _ = sender.send(DependencyInstallEvent::Log(format!(
                    "[verificado] {} em {}",
                    inventory.version,
                    inventory.path.display()
                )));
            }
            InstallationStepKind::InstallComposer { install_directory } => {
                install_composer(
                    install_directory,
                    environment_path.as_deref(),
                    sender,
                    cancel,
                )?;
            }
            InstallationStepKind::ConfigurePhpExtension { extension } => {
                configure_php_extension(extension, environment_path.as_deref(), sender)?;
            }
            InstallationStepKind::CreateCorepackShim {
                manager,
                install_directory,
            } => create_corepack_shim(manager, install_directory)?,
            InstallationStepKind::VerifyCppCompiler { wait } => {
                verify_cpp_compiler(*wait, environment_path.as_deref(), sender, cancel)?;
            }
            InstallationStepKind::Command {
                program,
                args,
                working_directory,
            } => {
                let command_line = installation_step_command(step);
                let mut command = installation_command(program, args, environment_path.as_deref())?;
                let mut child = command
                    .current_dir(plain_path(working_directory))
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|error| {
                        format!(
                            "Não foi possível executar {command_line}: {}",
                            spawn_error(&error, working_directory)
                        )
                    })?;
                let stdout_reader = child
                    .stdout
                    .take()
                    .map(|stdout| spawn_dependency_output_reader(stdout, sender.clone()));
                let stderr_reader = child
                    .stderr
                    .take()
                    .map(|stderr| spawn_dependency_output_reader(stderr, sender.clone()));
                let step_started = Instant::now();
                let step_timeout = if args.iter().any(|arg| {
                    arg == localcodepilot_runtime::build_languages::BUILD_TOOLS_PACKAGE
                        || arg == localcodepilot_runtime::build_languages::BUILD_TOOLS_WORKLOAD
                }) {
                    COMPILER_STEP_TIMEOUT
                } else {
                    INSTALLATION_STEP_TIMEOUT
                };
                let status = loop {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(PLAN_CANCELLED.into());
                    }
                    if step_started.elapsed() >= step_timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!(
                            "{} excedeu o limite de {} minutos",
                            step.label,
                            step_timeout.as_secs() / 60
                        ));
                    }
                    match child.try_wait() {
                        Ok(Some(status)) => break status,
                        Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                        Err(error) => {
                            return Err(format!(
                                "Não foi possível aguardar {command_line}: {error}"
                            ));
                        }
                    }
                };
                if let Some(reader) = stdout_reader {
                    let _ = reader.join();
                }
                if let Some(reader) = stderr_reader {
                    let _ = reader.join();
                }
                // WinGet reports an installed package with no applicable update as nonzero, and an
                // MSI says so when another version is installed (1638). Continue only to refresh
                // the environment and validate the actual runtime.
                if program == "winget"
                    && args.first().is_some_and(|arg| arg == "install")
                    && matches!(status.code(), Some(-1978335189 | -1978335135 | -1978334963))
                {
                    environment_path = Some(refreshed_environment_path()?);
                    let _ = sender.send(DependencyInstallEvent::Log(
                        "[informação] Pacote já instalado; a versão será validada nas próximas etapas".into(),
                    ));
                } else if program == "xcode-select" {
                    // It only opens the Apple installer; whether the tools arrive is what the
                    // next step checks (it also answers nonzero when they are being installed).
                    let _ = sender.send(DependencyInstallEvent::Log(
                        "[informação] Conclua a instalação na janela da Apple".into(),
                    ));
                } else if !status.success() {
                    let error = format!(
                        "{} falhou com código de saída {}",
                        step.label,
                        status
                            .code()
                            .map_or_else(|| "desconhecido".into(), |code| code.to_string())
                    );
                    let _ = sender.send(DependencyInstallEvent::Log(format!("[erro] {error}")));
                    return Err(error);
                }
            }
        }
        let _ = sender.send(DependencyInstallEvent::Log(format!(
            "[concluído] {}",
            step.label
        )));
    }
    Ok(InstallationOutcome { environment_path })
}

/// Confirms the C/C++ compiler; with `wait`, checks again every few seconds until the Apple
/// installer finishes, the person cancels, or the step's time runs out.
pub(super) fn verify_cpp_compiler(
    wait: bool,
    environment_path: Option<&OsStr>,
    sender: &mpsc::Sender<DependencyInstallEvent>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let started = Instant::now();
    let mut announced = false;
    loop {
        if localcodepilot_runtime::build_languages::cpp_compiler_available(environment_path) {
            let _ = sender.send(DependencyInstallEvent::Log(
                "[verificado] compilador C/C++ encontrado".into(),
            ));
            return Ok(());
        }
        if !wait {
            return Err("o compilador C/C++ não foi encontrado depois da instalação".into());
        }
        if !announced {
            announced = true;
            let _ = sender.send(DependencyInstallEvent::Log(
                "[aguardando] instalador da Apple; o LocalCodePilot confere a cada poucos segundos"
                    .into(),
            ));
        }
        if started.elapsed() >= INSTALLATION_STEP_TIMEOUT {
            return Err(format!(
                "o compilador não apareceu em {} minutos; conclua o instalador da Apple e use Preparar ambiente de novo",
                INSTALLATION_STEP_TIMEOUT.as_secs() / 60
            ));
        }
        for _ in 0..30 {
            if cancel.load(Ordering::Relaxed) {
                return Err(PLAN_CANCELLED.into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

pub(super) fn install_composer(
    install_directory: &Path,
    environment_path: Option<&OsStr>,
    sender: &mpsc::Sender<DependencyInstallEvent>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    const SIGNATURE_URL: &str = "https://composer.github.io/installer.sig";
    const INSTALLER_URL: &str = "https://getcomposer.org/installer";
    if cancel.load(Ordering::Relaxed) {
        return Err(PLAN_CANCELLED.into());
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .build();
    let agent: ureq::Agent = config.into();
    let expected = agent
        .get(SIGNATURE_URL)
        .header("User-Agent", "LocalCodePilot-Environment-Preparer")
        .call()
        .map_err(|error| format!("Não foi possível obter a assinatura do Composer: {error}"))?
        .body_mut()
        .read_to_string()
        .map_err(|error| format!("A assinatura do Composer é inválida: {error}"))?;
    let installer = agent
        .get(INSTALLER_URL)
        .header("User-Agent", "LocalCodePilot-Environment-Preparer")
        .call()
        .map_err(|error| format!("Não foi possível baixar o Composer: {error}"))?
        .body_mut()
        .read_to_vec()
        .map_err(|error| format!("Não foi possível ler o instalador do Composer: {error}"))?;
    let actual = lowercase_hex(&Sha384::digest(&installer));
    if !actual.eq_ignore_ascii_case(expected.trim()) {
        return Err("A assinatura SHA-384 do instalador do Composer não confere".into());
    }
    let _ = sender.send(DependencyInstallEvent::Log(
        "[verificado] assinatura SHA-384 do instalador do Composer".into(),
    ));
    fs::create_dir_all(install_directory).map_err(|error| {
        format!(
            "Não foi possível criar {}: {error}",
            install_directory.display()
        )
    })?;
    let setup_path = install_directory.join("composer-setup.php");
    fs::write(&setup_path, installer)
        .map_err(|error| format!("Não foi possível salvar o instalador: {error}"))?;
    let args = vec![
        setup_path.display().to_string(),
        "--install-dir".into(),
        install_directory.display().to_string(),
        "--filename".into(),
        "composer.phar".into(),
    ];
    let output = installation_command("php", &args, environment_path)?
        .current_dir(plain_path(install_directory))
        .output()
        .map_err(|error| format!("Não foi possível executar o instalador do Composer: {error}"));
    let _ = fs::remove_file(&setup_path);
    let output = output?;
    for line in String::from_utf8_lossy(&output.stdout)
        .lines()
        .chain(String::from_utf8_lossy(&output.stderr).lines())
    {
        let _ = sender.send(DependencyInstallEvent::Log(strip_terminal_sequences(line)));
    }
    if !output.status.success() {
        return Err(format!(
            "O instalador oficial do Composer encerrou com código {}",
            output
                .status
                .code()
                .map_or_else(|| "desconhecido".into(), |code| code.to_string())
        ));
    }
    #[cfg(target_os = "windows")]
    fs::write(
        install_directory.join("composer.cmd"),
        "@echo off\r\nphp \"%~dp0composer.phar\" %*\r\n",
    )
    .map_err(|error| format!("Não foi possível criar o comando Composer: {error}"))?;
    Ok(())
}

pub(super) fn lowercase_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(DIGITS[usize::from(byte >> 4)] as char);
        encoded.push(DIGITS[usize::from(byte & 0x0f)] as char);
    }
    encoded
}

pub(super) fn supported_php_extension(extension: &str) -> bool {
    matches!(
        extension,
        "curl"
            | "exif"
            | "fileinfo"
            | "gd"
            | "intl"
            | "mbstring"
            | "mysqli"
            | "openssl"
            | "pdo_mysql"
            | "sodium"
            | "zip"
    )
}

pub(super) fn create_corepack_shim(manager: &str, install_directory: &Path) -> Result<(), String> {
    if !matches!(manager, "pnpm" | "yarn") {
        return Err(format!("O gerenciador {manager} não é permitido"));
    }
    fs::create_dir_all(install_directory).map_err(|error| {
        format!(
            "Não foi possível criar {}: {error}",
            install_directory.display()
        )
    })?;
    #[cfg(target_os = "windows")]
    {
        let path = install_directory.join(format!("{manager}.cmd"));
        fs::write(&path, format!("@echo off\r\ncorepack {manager} %*\r\n"))
            .map_err(|error| format!("Não foi possível criar {}: {error}", path.display()))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = install_directory.join(manager);
        fs::write(
            &path,
            format!("#!/bin/sh\nexec corepack {manager} \"$@\"\n"),
        )
        .map_err(|error| format!("Não foi possível criar {}: {error}", path.display()))?;
        let mut permissions = fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub(super) fn configure_php_extension(
    extension: &str,
    environment_path: Option<&OsStr>,
    sender: &mpsc::Sender<DependencyInstallEvent>,
) -> Result<(), String> {
    if !supported_php_extension(extension) {
        return Err(format!("A extensão PHP ext-{extension} não é permitida"));
    }
    let check_args = vec![
        "-r".into(),
        format!("exit(extension_loaded('{extension}') ? 0 : 1);"),
    ];
    if installation_command("php", &check_args, environment_path)
        .and_then(|mut command| command.status().map_err(|error| error.to_string()))
        .is_ok_and(|status| status.success())
    {
        let _ = sender.send(DependencyInstallEvent::Log(format!(
            "[verificado] ext-{extension} já está ativa"
        )));
        return Ok(());
    }

    let ini_args = vec!["-r".into(), "echo php_ini_loaded_file(), PHP_EOL;".into()];
    let output = installation_command("php", &ini_args, environment_path)?
        .output()
        .map_err(|error| format!("Não foi possível localizar o php.ini: {error}"))?;
    let loaded_path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let php_executable = find_executable("php", environment_path)
        .ok_or_else(|| "O PHP não foi encontrado para configurar extensões".to_owned())?;
    let php_directory = php_executable
        .parent()
        .ok_or_else(|| "A pasta da instalação do PHP não foi encontrada".to_owned())?;
    let ini_path = if loaded_path.is_empty() {
        let target = php_directory.join("php.ini");
        let template = ["php.ini-development", "php.ini-production"]
            .iter()
            .map(|name| php_directory.join(name))
            .find(|path| path.is_file())
            .ok_or_else(|| {
                "O PHP não possui php.ini nem um modelo de configuração utilizável".to_owned()
            })?;
        fs::copy(&template, &target)
            .map_err(|error| format!("Não foi possível criar {}: {error}", target.display()))?;
        target
    } else {
        PathBuf::from(loaded_path)
    };
    let dll_name = format!("php_{extension}.dll");
    if cfg!(windows) && !php_directory.join("ext").join(&dll_name).is_file() {
        return Err(format!(
            "A instalação atual do PHP não fornece ext/{dll_name}"
        ));
    }
    let contents = fs::read_to_string(&ini_path)
        .map_err(|error| format!("Não foi possível ler {}: {error}", ini_path.display()))?;
    let backup_path = ini_path.with_extension("ini.localcodepilot.bak");
    if !backup_path.is_file() {
        fs::copy(&ini_path, &backup_path).map_err(|error| {
            format!(
                "Não foi possível criar o backup {}: {error}",
                backup_path.display()
            )
        })?;
    }
    let mut found = false;
    let mut updated = Vec::new();
    for line in contents.lines() {
        let normalized = line.trim().trim_start_matches(';').trim();
        let enables_extension = normalized.eq_ignore_ascii_case(&format!("extension={extension}"))
            || normalized.eq_ignore_ascii_case(&format!("extension={dll_name}"));
        if enables_extension {
            updated.push(format!("extension={extension}"));
            found = true;
        } else {
            updated.push(line.to_owned());
        }
    }
    if !found {
        updated.push(format!("extension={extension}"));
    }
    let mut updated = updated.join("\n");
    updated.push('\n');
    fs::write(&ini_path, updated)
        .map_err(|error| format!("Não foi possível atualizar {}: {error}", ini_path.display()))?;
    let _ = sender.send(DependencyInstallEvent::Log(format!(
        "[configurado] ext-{extension} em {}; backup em {}",
        ini_path.display(),
        backup_path.display()
    )));
    Ok(())
}

pub(super) fn installation_command(
    program: &str,
    args: &[String],
    environment_path: Option<&OsStr>,
) -> Result<Command, String> {
    let executable = find_executable(program, environment_path)
        .ok_or_else(|| format!("O comando {program} não foi encontrado"))?;
    // Batch files included: the standard library runs them through cmd.exe and quotes them.
    let mut command = Command::new(plain_path(&executable));
    command.args(args);
    if let Some(path) = environment_path {
        command.env("PATH", path);
    }
    localcodepilot_platform::toolchains::apply(&mut command, program, environment_path);
    configure_background_command(&mut command);
    Ok(command)
}

#[cfg(test)]
pub(super) fn run_dependency_installs(
    steps: &[DependencyInstall],
    sender: &mpsc::Sender<DependencyInstallEvent>,
) -> Result<(), String> {
    let plan = InstallationPlan {
        project_path: PathBuf::new(),
        title: "Instalação de dependências".into(),
        requirements: Vec::new(),
        steps: steps
            .iter()
            .map(|step| InstallationStep {
                label: step.label.clone(),
                detail: String::new(),
                source: None,
                requires_elevation: false,
                kind: InstallationStepKind::Command {
                    program: step.program.clone(),
                    args: step.args.clone(),
                    working_directory: step.working_directory.clone(),
                },
            })
            .collect(),
    };
    run_installation_plan(&plan, sender, &AtomicBool::new(false)).map(|_| ())
}

pub(super) fn spawn_dependency_output_reader(
    reader: impl Read + Send + 'static,
    sender: mpsc::Sender<DependencyInstallEvent>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            let line = strip_terminal_sequences(&line);
            if sender.send(DependencyInstallEvent::Log(line)).is_err() {
                break;
            }
        }
    })
}

pub(super) fn dependency_error_suggestion(logs: &str, error: &str) -> String {
    let details = format!("{logs}\n{error}").to_ascii_lowercase();
    if is_path_too_long(&details) {
        PATH_TOO_LONG.into()
    } else if composer_security_advisory(&details) {
        "O Composer bloqueou versões vulneráveis. 1. Recomendado: atualize laravel/framework para uma versão ainda suportada e compatível com seu PHP — Laravel 12 requer PHP 8.2 ou superior; Laravel 13 requer PHP 8.3 ou superior. 2. Revise também as outras dependências no composer.json antes de tentar novamente. 3. Se um advisory não afetar este projeto, ignore somente o código PKSA específico e documente o motivo. Evite desativar globalmente o bloqueio de segurança. Como não existe composer.lock, gere e versione o arquivo após uma instalação segura."
            .into()
    } else if [
        "enotfound",
        "eai_again",
        "timed out",
        "timeout",
        "could not resolve",
        "failed to download",
        "network error",
        "econnrefused",
        "econnreset",
        "getaddrinfo",
        "error when performing the request",
        "socket hang up",
    ]
    .iter()
    .any(|pattern| details.contains(pattern))
    {
        "Verifique a conexão, o proxy e o endereço do registro de pacotes. Depois tente novamente."
            .into()
    } else if [
        "eacces",
        "eperm",
        "permission denied",
        "access is denied",
        "acesso negado",
    ]
    .iter()
    .any(|pattern| details.contains(pattern))
    {
        "Feche programas que estejam usando essa pasta e confira se sua conta possui permissão de escrita no projeto."
            .into()
    } else if ["enospc", "no space left", "espaço insuficiente"]
        .iter()
        .any(|pattern| details.contains(pattern))
    {
        "Libere espaço no disco usado pelo projeto e execute a instalação novamente.".into()
    } else if [
        "unable to get local issuer certificate",
        "self signed certificate in certificate chain",
        "self-signed certificate in certificate chain",
        "unable_to_get_issuer_cert",
        "self_signed_cert_in_chain",
        "certificate verify failed",
    ]
    .iter()
    .any(|pattern| details.contains(pattern))
    {
        // Common on company networks whose proxy or antivirus inspects HTTPS.
        "A rede recusou o certificado do download, o que é comum em redes de empresa com proxy ou antivírus que inspecionam a conexão. Peça ao suporte o certificado da empresa (no Node.js, NODE_EXTRA_CA_CERTS) e tente novamente."
            .into()
    } else if ["eresolve", "peer dependency", "conflicting peer"]
        .iter()
        .any(|pattern| details.contains(pattern))
    {
        "Há versões de pacotes incompatíveis. Revise as dependências indicadas no primeiro erro e alinhe suas versões no arquivo do projeto."
            .into()
    } else if [
        "unsupported engine",
        "ebadengine",
        "requires node",
        "your php version",
        "does not satisfy that requirement",
    ]
    .iter()
    .any(|pattern| details.contains(pattern))
    {
        "A versão do runtime não atende ao projeto. Instale ou selecione a versão de Node.js ou PHP indicada nos logs."
            .into()
    } else if ["unauthorized", "authentication", "401", "403"]
        .iter()
        .any(|pattern| details.contains(pattern))
    {
        "O registro recusou o acesso. Autentique sua conta ou confira o token configurado para dependências privadas."
            .into()
    } else if ["integrity", "checksum", "lockfile", "frozen lockfile"]
        .iter()
        .any(|pattern| details.contains(pattern))
    {
        "O cache ou o lockfile pode estar inconsistente. Limpe o cache do gerenciador e regenere o lockfile somente após revisar as alterações."
            .into()
    } else if ["404", "not found", "could not find package"]
        .iter()
        .any(|pattern| details.contains(pattern))
    {
        "Confira o nome e a versão do pacote, além do registro configurado no projeto.".into()
    } else if details.contains("package.json")
        && ["parse", "json", "unexpected token"]
            .iter()
            .any(|pattern| details.contains(pattern))
    {
        "O package.json parece inválido. Corrija o JSON indicado nos logs e tente novamente.".into()
    } else if details.contains("ext-")
        && ["missing", "requires", "enable"]
            .iter()
            .any(|pattern| details.contains(pattern))
    {
        "Uma extensão do PHP está ausente. Habilite a extensão indicada nos logs na instalação do PHP."
            .into()
    } else {
        "Leia a primeira mensagem de erro nos logs, corrija o arquivo ou requisito indicado e tente novamente."
            .into()
    }
}

/// The program's name without folder or extension, lowercased. Both separators count, so a
/// Windows path saved in the workspace reads the same on any system.
pub(super) fn program_stem(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_lowercase()
}

pub(super) fn is_msbuild(program: &str) -> bool {
    program_stem(program) == "msbuild"
}

/// The process compiles C/C++ before it runs: CMake, Meson or MSBuild steps, or `make run`.
pub(super) fn compiles_cpp(process: &ProjectProcess) -> bool {
    process.prepare.iter().any(|step| {
        matches!(
            program_stem(&step.program).as_str(),
            "cmake" | "meson" | "msbuild"
        )
    }) || (matches!(program_stem(&process.program).as_str(), "make" | "gmake")
        && process.args == ["run"])
}

/// What the card says when the compiler is missing, for this system (T033.03).
pub(super) fn missing_compiler_sentence() -> String {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        return "Falta um compilador C/C++ para este projeto. Use Preparar ambiente.".into();
    }
    let package = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| localcodepilot_runtime::build_languages::linux_compiler_package(&text));
    linux_compiler_sentence(package)
}

pub(super) fn linux_compiler_sentence(package: Option<&str>) -> String {
    match package {
        Some(package) => format!(
            "Falta um compilador C/C++. Instale o pacote {package} da sua distribuição e use Atualizar."
        ),
        None => "Falta um compilador C/C++. Instale o pacote de desenvolvimento da sua distribuição (por exemplo, build-essential ou gcc) e use Atualizar.".into(),
    }
}

/// The steps that install the C/C++ compiler (T033.03): the Microsoft Build Tools with the
/// C++ workload on Windows; on macOS, the Apple installer, then a wait for it to finish.
pub(super) fn compiler_steps(project_path: &Path) -> Vec<InstallationStep> {
    use localcodepilot_runtime::build_languages::{BUILD_TOOLS_PACKAGE, BUILD_TOOLS_WORKLOAD};
    if cfg!(target_os = "macos") {
        return vec![
            InstallationStep {
                label: "Abrir o instalador da Apple".into(),
                detail: "As ferramentas de linha de comando da Apple são instaladas pela janela do macOS".into(),
                source: Some("Apple · xcode-select".into()),
                requires_elevation: false,
                kind: InstallationStepKind::Command {
                    program: "xcode-select".into(),
                    args: vec!["--install".into()],
                    working_directory: project_path.to_path_buf(),
                },
            },
            InstallationStep {
                label: "Verificar compilador".into(),
                detail: "Aguardar a conclusão no instalador da Apple e confirmar o compilador".into(),
                source: None,
                requires_elevation: false,
                kind: InstallationStepKind::VerifyCppCompiler { wait: true },
            },
        ];
    }
    if !cfg!(target_os = "windows") {
        // Linux: the card explains the package; the app does not install with sudo.
        return Vec::new();
    }
    let verify = InstallationStep {
        label: "Verificar compilador".into(),
        detail: "Confirmar o compilador C/C++ instalado".into(),
        source: None,
        requires_elevation: false,
        kind: InstallationStepKind::VerifyCppCompiler { wait: false },
    };
    // A Build Tools 2022 without C++: its own installer adds the workload.
    if let (Some(installation), Some(installer)) = (
        localcodepilot_runtime::build_languages::build_tools_without_cpp(),
        localcodepilot_runtime::build_languages::visual_studio_installer(),
    ) {
        return vec![
            InstallationStep {
                label: "Instalar ferramentas C/C++".into(),
                detail: "Adicionar o compilador C/C++ da Microsoft (MSVC) e o SDK do Windows ao Visual Studio Build Tools 2022 já instalado".into(),
                source: Some("Microsoft · Visual Studio Installer".into()),
                requires_elevation: true,
                // The Visual Studio Installer does not ask for elevation itself (it answers
                // 5007): Windows asks for it through Start-Process -Verb RunAs, and the exit
                // code of the installer is the step's.
                kind: InstallationStepKind::Command {
                    program: "powershell".into(),
                    args: vec![
                        "-NoProfile".into(),
                        "-NonInteractive".into(),
                        "-Command".into(),
                        elevated_installer_command(&installer, &installation),
                    ],
                    working_directory: project_path.to_path_buf(),
                },
            },
            verify,
        ];
    }
    vec![
        InstallationStep {
            label: "Instalar ferramentas C/C++".into(),
            detail: "Baixar e instalar o Visual Studio Build Tools 2022 com o compilador C/C++ da Microsoft (MSVC) e o SDK do Windows".into(),
            source: Some(format!("Microsoft · winget · {BUILD_TOOLS_PACKAGE}")),
            requires_elevation: true,
            kind: InstallationStepKind::Command {
                program: "winget".into(),
                args: vec![
                    "install".into(),
                    "--id".into(),
                    BUILD_TOOLS_PACKAGE.into(),
                    "--exact".into(),
                    "--source".into(),
                    "winget".into(),
                    "--accept-package-agreements".into(),
                    "--accept-source-agreements".into(),
                    "--disable-interactivity".into(),
                    "--override".into(),
                    format!(
                        "--wait --passive --norestart --add {BUILD_TOOLS_WORKLOAD} --includeRecommended"
                    ),
                ],
                working_directory: project_path.to_path_buf(),
            },
        },
        verify,
    ]
}

/// PowerShell that runs the Visual Studio Installer as administrator to add the C++ workload
/// to an installation, and exits with the installer's code.
pub(super) fn elevated_installer_command(installer: &Path, installation: &Path) -> String {
    use localcodepilot_runtime::build_languages::BUILD_TOOLS_WORKLOAD;
    // Single-quoted PowerShell strings: a quote inside a path is doubled.
    let quote = |path: &Path| path.to_string_lossy().replace('\'', "''");
    format!(
        "$p = Start-Process -Verb RunAs -Wait -PassThru -FilePath '{}' -ArgumentList 'modify --installPath \"{}\" --add {BUILD_TOOLS_WORKLOAD} --includeRecommended --passive --norestart'; exit $p.ExitCode",
        quote(installer),
        quote(installation)
    )
}

/// The plan installs the C/C++ compiler.
pub(super) fn prepares_compiler(plan: &InstallationPlan) -> bool {
    plan.steps
        .iter()
        .any(|step| matches!(step.kind, InstallationStepKind::VerifyCppCompiler { .. }))
}

/// The sentence of the confirmation of a plan that installs the compiler.
pub(super) fn compiler_notice(plan: &InstallationPlan) -> Option<&'static str> {
    plan.steps.iter().find_map(|step| match step.kind {
        InstallationStepKind::VerifyCppCompiler { wait: true } => Some(
            "Instalar as ferramentas de linha de comando da Apple? O instalador do macOS será aberto. Siga as etapas nele e volte ao LocalCodePilot para verificar o compilador.",
        ),
        InstallationStepKind::VerifyCppCompiler { wait: false } => Some(COMPILER_NOTICE_WINDOWS),
        _ => None,
    })
}

pub(super) const COMPILER_NOTICE_WINDOWS: &str = "Instalar as ferramentas C/C++ da Microsoft? A instalação ocupa cerca de 5 GB (medido numa instalação de teste; o tamanho do download depende do que já está instalado), e o instalador da Microsoft mostra o andamento. O Windows pode pedir permissão de administrador. Depois, o LocalCodePilot verificará o compilador.";

/// A plan that installs the compiler failed or was not concluded.
pub(super) const COMPILER_FAILED: &str =
    "Não foi possível preparar o compilador C/C++. Confira o motivo em Ver logs e tente novamente.";

/// The Build Tools download and install can take longer than other packages.
pub(super) const COMPILER_STEP_TIMEOUT: Duration = Duration::from_secs(90 * 60);

pub(super) fn is_build_tool(program: &str) -> bool {
    localcodepilot_platform::installations::BUILD_TOOL_PACKAGES
        .iter()
        .any(|(name, ..)| *name == program)
}
