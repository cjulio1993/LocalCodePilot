//! Tests of `app.rs` (moved out of it in T042.01, unchanged).

use super::{
    DependencyInstall, DependencyInstallEvent, HttpHealthStatus, Page, ProjectEnvironment,
    classify_http_health, dependency_error_suggestion, find_executable, initials_from_username,
    inspect_project_environment, is_localcodepilot_qa_project, language_the_app_does_not_install,
    laravel_major, lowercase_hex, mix_project_needs_dependencies, nav_name,
    prepare_laravel_migration_files, probe_http_health, process_error_suggestion,
    process_exposes_application_url, process_matches_search, project_count_text,
    project_process_ids, resolve_environment_plan, resolve_environment_plan_with_tools_directory,
    run_dependency_installs, runtime_requirement_status, scan_roots_text, update_versions_line,
    words,
};
use super::{Notification, UPDATE_RESULT_NOTIFICATION_DURATION};
use super::{PROJECT_MANIFEST_SOURCE, plan_confirm_label, plan_window_title};

use localcodepilot_core::{
    environments::{
        InstallationPlan, InstallationStep, InstallationStepKind, RequirementSource,
        RequirementStatus, RuntimeRequirement, VersionConstraint,
    },
    ports::Port,
    processes::{ProcessState, ProjectProcess},
    projects::Project,
    runtimes::RuntimeKind,
    technologies::TechnologyKind,
};
use localcodepilot_platform::installations::ProgramInventory;

use std::{
    ffi::OsStr,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::SystemTime,
};

#[test]
fn a_found_port_prefers_the_printed_address_and_skips_debuggers() {
    let port = |value| Port::new(value).unwrap();
    let printed = localcodepilot_core::ports::extract_local_urls("ready at http://localhost:8080");
    assert_eq!(
        super::choose_listening_port(&[port(3000), port(8080)], &printed),
        Some(port(8080))
    );
    // Node inspector first, then the server.
    assert_eq!(
        super::choose_listening_port(&[port(3000), port(9229)], &[]),
        Some(port(3000))
    );
    assert_eq!(super::choose_listening_port(&[port(9229)], &[]), None);
    assert_eq!(super::choose_listening_port(&[], &printed), None);
}

#[test]
fn a_saved_tab_of_servicos_opens_projetos() {
    // Serviços left the sidebar (T038.04): its saved tabs open the start page.
    for key in ["processes", "containers", "databases"] {
        assert!(Page::from_key(key) == Page::Projects);
    }
}

#[test]
fn a_project_page_saved_on_close_opens_projetos() {
    // The project may be gone on the next start, so the saved page is the list.
    assert!(Page::from_key(Page::Project.key()) == Page::Projects);
}

#[test]
fn a_saved_plugins_page_opens_the_overview() {
    // Projetos is the start page: the old overview and unknown pages open it.
    assert!(Page::from_key("plugins") == Page::Projects);
    assert!(Page::from_key("overview") == Page::Projects);
    for page in [
        Page::Projects,
        Page::Environment,
        Page::Help,
        Page::Settings,
    ] {
        assert!(Page::from_key(page.key()) == page);
    }
}

#[test]
fn sidebar_and_projects_header_read_naturally() {
    assert_eq!(nav_name("Ajuda", None), "Ajuda");
    assert_eq!(nav_name("Projetos", Some(1)), "Projetos, 1 projeto");
    assert_eq!(nav_name("Projetos", Some(5)), "Projetos, 5 projetos");
    assert_eq!(project_count_text(1), "1 projeto");
    assert_eq!(project_count_text(0), "0 projetos");
    assert_eq!(scan_roots_text(1), "Ver 1 pasta de busca");
    assert_eq!(scan_roots_text(2), "Ver 2 pastas de busca");
}

#[test]
fn icon_buttons_are_announced_by_their_words() {
    use egui_phosphor::regular::{ARROW_SQUARE_OUT, PLUS};
    assert_eq!(
        words(&format!("{ARROW_SQUARE_OUT}  Abrir site")),
        "Abrir site"
    );
    assert_eq!(
        words(&format!("{PLUS}  Adicionar pasta")),
        "Adicionar pasta"
    );
    assert_eq!(words("Atualizar"), "Atualizar");
}

#[test]
fn the_port_counts_only_when_the_project_listens_on_it() {
    use super::{PortAvailability, PortListener, PortOwner, VerifiedListener, port_listener};
    let owner = |process_id| PortAvailability::Occupied {
        owner: Some(PortOwner {
            process_id,
            process_name: Some("node.exe".into()),
        }),
    };
    let child_of_10 = |process: u32, ancestor: u32| process == 11 && ancestor == 10;
    let started_at_100 = |_: u32| Some(100);
    assert_eq!(
        port_listener(owner(11), None, 10, child_of_10, started_at_100),
        PortListener::Project(Some(11))
    );
    assert!(matches!(
        port_listener(owner(99), None, 10, child_of_10, started_at_100),
        PortListener::Foreign(PortOwner { process_id: 99, .. })
    ));
    // A listener whose relationship to the project was rejected (for example, its
    // registered parent PID now belongs to the project but the project is newer) is
    // another program's: no Rodando, no address, no Abrir site.
    let relationship_rejected = |_: u32, _: u32| false;
    assert!(matches!(
        port_listener(owner(11), None, 10, relationship_rejected, started_at_100),
        PortListener::Foreign(PortOwner { process_id: 11, .. })
    ));
    // A listener confirmed earlier is reused only while it is the same process: same PID
    // and same start time.
    let verified = Some(VerifiedListener {
        process_id: 11,
        started_at: Some(100),
    });
    assert_eq!(
        port_listener(
            owner(11),
            verified,
            10,
            relationship_rejected,
            started_at_100
        ),
        PortListener::Project(Some(11))
    );
    // The confirmed listener exited and another program got its PID: it started later, so
    // the earlier confirmation does not count and the relationship is checked again.
    let started_later = |_: u32| Some(500);
    assert!(matches!(
        port_listener(
            owner(11),
            verified,
            10,
            relationship_rejected,
            started_later
        ),
        PortListener::Foreign(PortOwner { process_id: 11, .. })
    ));
    // Without a start time, the earlier confirmation is not reused either.
    let unknown_start = |_: u32| None;
    let verified_without_time = Some(VerifiedListener {
        process_id: 11,
        started_at: None,
    });
    assert!(matches!(
        port_listener(
            owner(11),
            verified_without_time,
            10,
            relationship_rejected,
            unknown_start
        ),
        PortListener::Foreign(PortOwner { process_id: 11, .. })
    ));
    assert_eq!(
        port_listener(
            PortAvailability::Available,
            verified,
            10,
            child_of_10,
            started_at_100
        ),
        PortListener::None
    );
    // Known limitation: without the owner (macOS, Linux, or netstat failing on Windows)
    // the port is attributed to the project without confirmation.
    assert_eq!(
        port_listener(
            PortAvailability::Occupied { owner: None },
            None,
            10,
            child_of_10,
            started_at_100
        ),
        PortListener::Project(None)
    );
}
#[test]
fn a_foreign_port_owner_is_named_only_in_the_log() {
    let port = localcodepilot_core::ports::Port::new(5173).unwrap();
    let owner = super::PortOwner {
        process_id: 1234,
        process_name: Some("node.exe".into()),
    };
    assert_eq!(
        super::port_owner_detail(port, &owner),
        "A porta 5173 está em uso por node.exe (PID 1234), que não pertence a este projeto."
    );
    let unnamed = super::PortOwner {
        process_name: None,
        ..owner
    };
    assert!(super::port_owner_detail(port, &unnamed).contains("pelo PID 1234"));
}

#[test]
fn restores_help_page_from_workspace_key() {
    assert_eq!(Page::from_key(Page::Help.key()), Page::Help);
}

#[test]
fn excludes_only_localcodepilot_test_projects_from_recents() {
    assert!(is_localcodepilot_qa_project(&PathBuf::from(
        r"C:\projects\LocalCodePilot\qa\manual-container-build"
    )));
    assert!(is_localcodepilot_qa_project(&PathBuf::from(
        r"C:\projects\LocalCodePilot\tests\fixtures\containers-smoke"
    )));
    assert!(!is_localcodepilot_qa_project(&PathBuf::from(
        r"C:\projects\client\qa\dashboard"
    )));
}

#[test]
fn encodes_checksum_bytes_as_lowercase_hex() {
    assert_eq!(lowercase_hex(&[0x00, 0x09, 0xaf, 0xff]), "0009afff");
}

#[test]
fn an_update_result_is_not_replaced_while_it_is_visible() {
    let result = Notification::update_result("LocalCodePilot atualizado para a versão 0.5.0.");
    assert!(result.blocks_replacement());
    assert!(result.duration > super::NOTIFICATION_DURATION);
    assert!(!Notification::new("Projetos e ambientes atualizados").blocks_replacement());

    let expired = Notification {
        created_at: std::time::Instant::now()
            .checked_sub(UPDATE_RESULT_NOTIFICATION_DURATION)
            .unwrap(),
        ..Notification::update_result("LocalCodePilot atualizado para a versão 0.5.0.")
    };
    assert!(!expired.blocks_replacement());
}

#[test]
fn the_update_notice_shows_the_current_and_the_new_version() {
    assert_eq!(
        update_versions_line("9.9.9"),
        format!(
            "Versão atual: {} · Nova versão: 9.9.9",
            env!("CARGO_PKG_VERSION")
        )
    );
}

#[test]
fn the_plan_title_says_whether_the_machine_changes_too() {
    let step = |source: Option<&str>| InstallationStep {
        label: "Instalar dependências Node.js".into(),
        detail: String::new(),
        source: source.map(str::to_owned),
        requires_elevation: false,
        kind: InstallationStepKind::RefreshEnvironment,
    };
    let mut plan = InstallationPlan {
        project_path: PathBuf::from("C:/projetos/loja"),
        title: String::new(),
        requirements: Vec::new(),
        steps: vec![step(Some(PROJECT_MANIFEST_SOURCE))],
    };
    assert_eq!(
        plan_window_title(&plan),
        "Instalar dependências deste projeto?"
    );
    assert_eq!(plan_confirm_label(&plan), "Instalar dependências");
    plan.steps.insert(0, step(Some("winget")));
    assert_eq!(plan_window_title(&plan), "Preparar este projeto?");
    assert_eq!(plan_confirm_label(&plan), "Preparar ambiente");
    plan.steps = vec![step(None), step(Some(PROJECT_MANIFEST_SOURCE))];
    assert_eq!(plan_window_title(&plan), "Preparar este projeto?");
}

/// T001: the card's verb is kept from the confirmation to the last notice.
#[test]
fn each_flow_keeps_the_card_verb_until_the_end() {
    use super::PlanVerb;
    let install = PlanVerb::InstallDependencies;
    let prepare = PlanVerb::PrepareEnvironment;
    assert_eq!(install.action(), "Instalar dependências");
    assert_eq!(prepare.action(), "Preparar ambiente");
    assert_eq!(
        install.cancel_button(),
        "Cancelar instalação de dependências"
    );
    assert_eq!(prepare.cancel_button(), "Cancelar preparação do ambiente");
    assert_eq!(
        install.cancelled_before_running(),
        "Instalação de dependências cancelada antes da execução."
    );
    assert_eq!(
        prepare.cancelled_before_running(),
        "Preparação do ambiente cancelada antes da execução."
    );
    assert_eq!(
        install.finished(true),
        "Dependências instaladas. O projeto está pronto."
    );
    assert_eq!(
        prepare.finished(true),
        "Ambiente preparado. O projeto está pronto."
    );
    assert_eq!(
        install.finished(false),
        "As dependências foram instaladas, mas o projeto ainda precisa de atenção."
    );
    assert_eq!(
        prepare.finished(false),
        "O ambiente foi preparado, mas o projeto ainda precisa de atenção."
    );
    for verb in [install, prepare] {
        let texts = [
            verb.action(),
            verb.started(),
            verb.cancel_button(),
            verb.cancelled_before_running(),
            verb.cancelled_while_running(),
            verb.finished(true),
            verb.finished(false),
        ];
        let (wanted, other) = match verb {
            PlanVerb::InstallDependencies => ("depend", "prepar"),
            PlanVerb::PrepareEnvironment => ("prepar", "depend"),
        };
        for text in texts {
            let lower = text.to_lowercase();
            assert!(lower.contains(wanted), "{text}");
            assert!(!lower.contains(other), "{text}");
        }
        assert!(verb.failed("x").to_lowercase().contains(wanted));
    }
}

#[test]
fn classifies_success_and_error_http_statuses() {
    assert_eq!(
        classify_http_health(204, 12),
        HttpHealthStatus::Healthy {
            status_code: 204,
            response_time_ms: 12,
        }
    );
    assert_eq!(
        classify_http_health(503, 25),
        HttpHealthStatus::Attention {
            status_code: 503,
            response_time_ms: 25,
        }
    );
}

#[test]
fn probes_a_local_http_service() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 1_024];
        let _ = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
    });

    let result = probe_http_health(format!("http://{address}"));
    server.join().unwrap();

    assert_eq!(result.url, format!("http://{address}"));
    assert!(matches!(
        result.status,
        HttpHealthStatus::Healthy {
            status_code: 204,
            ..
        }
    ));
}

#[test]
fn builds_a_dependency_only_plan_when_node_is_compatible() {
    let project_path = PathBuf::from("project");
    let environment = ProjectEnvironment {
        command_count: 1,
        install_steps: vec![DependencyInstall {
            label: "dependências Node.js com npm".into(),
            program: "npm".into(),
            args: vec!["install".into()],
            working_directory: project_path.clone(),
        }],
        runtime_requirements: vec![RuntimeRequirement {
            runtime: RuntimeKind::Node,
            command: "node".into(),
            version: VersionConstraint::declared(">=20"),
            source: RequirementSource::Recommended,
            status: RequirementStatus::Available {
                version: "v22.12.0".into(),
                path: PathBuf::from("node"),
            },
        }],
        ..ProjectEnvironment::default()
    };

    let plan = resolve_environment_plan(&project_path, &environment).unwrap();

    assert_eq!(plan.steps.len(), 1);
    assert!(matches!(
        &plan.steps[0].kind,
        InstallationStepKind::Command { program, args, .. }
            if program == "npm" && args == &["install"]
    ));
}

#[test]
fn accepts_an_installed_runtime_when_the_version_is_only_recommended() {
    let requirement = RuntimeRequirement {
        runtime: RuntimeKind::Python,
        command: "python".into(),
        version: VersionConstraint::recommended("3.14"),
        source: RequirementSource::Recommended,
        status: RequirementStatus::Pending,
    };
    let inventory = ProgramInventory {
        command: "python".into(),
        path: PathBuf::from("python.exe"),
        version: "Python 3.13.5".into(),
    };

    assert!(matches!(
        runtime_requirement_status(&requirement, Some(&inventory)),
        RequirementStatus::Available { .. }
    ));
}

#[test]
fn a_missing_cmake_or_meson_is_prepared_with_the_environment() {
    let environment = ProjectEnvironment {
        command_count: 1,
        missing_programs: vec!["cmake".into()],
        ..ProjectEnvironment::default()
    };
    assert!(environment.needs_environment_preparation());
    assert_eq!(
        environment.can_prepare_environment(),
        cfg!(target_os = "windows")
    );
    assert!(super::is_build_tool("cmake") && super::is_build_tool("meson"));
    assert!(!super::is_build_tool("gcc"));
    let packages = localcodepilot_platform::installations::BUILD_TOOL_PACKAGES;
    assert!(packages.contains(&("cmake", "Kitware.CMake", "CMake")));
    assert!(packages.contains(&("meson", "mesonbuild.meson", "Meson")));
}

#[test]
fn a_missing_cpp_compiler_is_prepared_where_the_system_allows() {
    use localcodepilot_core::processes::PrepareStep;
    let process = |program: &str, args: &[&str], prepare: &[&str]| ProjectProcess {
        id: "p".into(),
        project_name: "loja".into(),
        project_path: PathBuf::from("loja"),
        working_directory: PathBuf::from("loja"),
        name: "loja".into(),
        program: program.into(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        state: ProcessState::Stopped,
        process_id: None,
        exit_code: None,
        expected_port: None,
        port_override: None,
        prepare: prepare
            .iter()
            .map(|program| PrepareStep {
                program: (*program).into(),
                args: vec![],
                skip_if_exists: None,
            })
            .collect(),
    };
    // What compiles C/C++: CMake, Meson, MSBuild (any path), or make run.
    assert!(super::compiles_cpp(&process(
        "B/bin/loja.exe",
        &[],
        &["cmake", "cmake"]
    )));
    assert!(super::compiles_cpp(&process(
        "B/loja",
        &[],
        &["meson", "meson"]
    )));
    assert!(super::compiles_cpp(&process(
        "B/bin/loja.exe",
        &[],
        &[r"C:\VS\MSBuild\Current\Bin\MSBuild.exe"]
    )));
    assert!(super::compiles_cpp(&process("make", &["run"], &[])));
    assert!(!super::compiles_cpp(&process("make", &["test"], &[])));
    assert!(!super::compiles_cpp(&process("npm", &["run", "dev"], &[])));
    assert!(super::is_msbuild(r"C:\VS\MSBuild\Current\Bin\MSBuild.exe"));

    // The card: stopped, not a problem, with the action this system allows.
    let environment = ProjectEnvironment {
        command_count: 1,
        missing_compiler: true,
        ..ProjectEnvironment::default()
    };
    assert!(!environment.is_ready());
    assert_eq!(
        environment.can_prepare_environment(),
        cfg!(any(target_os = "windows", target_os = "macos"))
    );
    let reason = environment.problem_details().unwrap();
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        assert_eq!(
            reason,
            "Falta um compilador C/C++ para este projeto. Use Preparar ambiente."
        );
    } else {
        assert!(reason.starts_with("Falta um compilador C/C++. Instale o pacote "));
        assert!(!reason.contains("Preparar ambiente"));
    }
    // On macOS the Apple installer prepares only the compiler: with CMake missing too,
    // the app does not offer a preparation it cannot finish.
    let with_cmake = ProjectEnvironment {
        missing_programs: vec!["cmake".into()],
        ..environment.clone()
    };
    assert_eq!(
        with_cmake.can_prepare_environment(),
        cfg!(target_os = "windows")
    );

    // The plan: install, then verify, before anything else. Linux has none.
    if !cfg!(any(target_os = "windows", target_os = "macos")) {
        return;
    }
    let plan = super::resolve_environment_plan_with_tools_directory(
        std::path::Path::new("loja"),
        &environment,
        None,
    )
    .unwrap();
    assert!(super::prepares_compiler(&plan));
    let commands = plan
        .steps
        .iter()
        .map(super::installation_step_command)
        .collect::<Vec<_>>();
    if cfg!(target_os = "macos") {
        assert_eq!(commands[0], "xcode-select --install");
        assert!(!plan.requires_elevation());
        assert!(matches!(
            plan.steps[1].kind,
            InstallationStepKind::VerifyCppCompiler { wait: true }
        ));
        assert!(
            super::compiler_notice(&plan)
                .unwrap()
                .contains("instalador do macOS")
        );
    } else {
        // A Build Tools 2022 without C++ gets the workload from its own installer;
        // otherwise winget installs it with the workload.
        if localcodepilot_runtime::build_languages::build_tools_without_cpp().is_some() {
            assert!(commands[0].starts_with("powershell -NoProfile -NonInteractive -Command"));
            assert!(commands[0].contains("Start-Process -Verb RunAs"));
            assert!(commands[0].contains(
                    "--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --passive --norestart"
                ));
        } else {
            assert!(commands[0].starts_with(
                "winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --source winget"
            ));
            assert!(commands[0].ends_with(
                    "--override \"--wait --passive --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended\""
                ));
        }
        assert!(plan.requires_elevation());
        assert_eq!(plan.steps[0].label, "Instalar ferramentas C/C++");
        assert_eq!(plan.steps[1].label, "Verificar compilador");
        assert!(matches!(
            plan.steps[1].kind,
            InstallationStepKind::VerifyCppCompiler { wait: false }
        ));
        assert_eq!(
            super::compiler_notice(&plan),
            Some(super::COMPILER_NOTICE_WINDOWS)
        );
    }
}

#[test]
fn the_workload_is_added_by_the_installer_running_as_administrator() {
    let command = super::elevated_installer_command(
        std::path::Path::new(r"C:\VS\Installer\setup.exe"),
        std::path::Path::new(r"C:\Program Files (x86)\Equipe d'Ana\BuildTools"),
    );
    assert_eq!(
        command,
        r#"$p = Start-Process -Verb RunAs -Wait -PassThru -FilePath 'C:\VS\Installer\setup.exe' -ArgumentList 'modify --installPath "C:\Program Files (x86)\Equipe d''Ana\BuildTools" --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --passive --norestart'; exit $p.ExitCode"#
    );
}

#[test]
fn the_linux_card_names_the_package_of_the_distribution() {
    assert_eq!(
        super::linux_compiler_sentence(Some("build-essential")),
        "Falta um compilador C/C++. Instale o pacote build-essential da sua distribuição e use Atualizar."
    );
    assert_eq!(
        super::linux_compiler_sentence(None),
        "Falta um compilador C/C++. Instale o pacote de desenvolvimento da sua distribuição (por exemplo, build-essential ou gcc) e use Atualizar."
    );
}

#[test]
fn prepares_the_manager_a_project_starts_with_even_without_dependencies() {
    // `pnpm run dev` with nothing to install: "Preparar ambiente" used to find no step.
    let project_path = PathBuf::from("project");
    for manager in ["pnpm", "yarn"] {
        let environment = ProjectEnvironment {
            command_count: 1,
            missing_programs: vec![manager.into()],
            ..ProjectEnvironment::default()
        };
        let tools_directory = project_path.join("managed-tools");
        let plan = resolve_environment_plan_with_tools_directory(
            &project_path,
            &environment,
            Some(tools_directory.clone()),
        )
        .unwrap();
        assert!(
            plan.steps.iter().any(|step| matches!(
                &step.kind,
                InstallationStepKind::CreateCorepackShim { manager: name, .. } if name == manager
            )),
            "{manager}: {:?}",
            plan.steps
                .iter()
                .map(|step| &step.label)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn prepares_pnpm_with_corepack_before_dependencies() {
    let project_path = PathBuf::from("project");
    let environment = ProjectEnvironment {
        command_count: 1,
        missing_programs: vec!["pnpm".into()],
        install_steps: vec![DependencyInstall {
            label: "dependências Node.js com pnpm".into(),
            program: "pnpm".into(),
            args: vec!["install".into()],
            working_directory: project_path.clone(),
        }],
        runtime_requirements: vec![RuntimeRequirement {
            runtime: RuntimeKind::Node,
            command: "node".into(),
            version: VersionConstraint::declared("22"),
            source: RequirementSource::Recommended,
            status: RequirementStatus::Available {
                version: "v22.12.0".into(),
                path: PathBuf::from("node"),
            },
        }],
        ..ProjectEnvironment::default()
    };

    let tools_directory = project_path.join("managed-tools");
    let plan = resolve_environment_plan_with_tools_directory(
        &project_path,
        &environment,
        Some(tools_directory.clone()),
    )
    .unwrap();
    assert!(
        resolve_environment_plan_with_tools_directory(&project_path, &environment, None,)
            .unwrap_err()
            .contains("pasta local de ferramentas")
    );
    assert!(plan.steps.iter().any(|step| matches!(
        &step.kind,
        InstallationStepKind::CreateCorepackShim { manager, install_directory }
            if manager == "pnpm" && install_directory == &tools_directory
    )));
    assert!(matches!(
        &plan.steps.last().unwrap().kind,
        InstallationStepKind::Command { program, .. } if program == "pnpm"
    ));
}

#[test]
fn creates_a_controlled_php_extension_plan() {
    let environment = ProjectEnvironment {
        command_count: 1,
        missing_php_extensions: vec!["mbstring".into()],
        runtime_requirements: vec![RuntimeRequirement {
            runtime: RuntimeKind::Php,
            command: "php".into(),
            version: VersionConstraint::declared("^8.2"),
            source: RequirementSource::Recommended,
            status: RequirementStatus::Available {
                version: "8.2.20".into(),
                path: PathBuf::from("php"),
            },
        }],
        ..ProjectEnvironment::default()
    };
    let plan = resolve_environment_plan(PathBuf::from("project").as_path(), &environment).unwrap();
    assert!(matches!(
        &plan.steps[0].kind,
        InstallationStepKind::ConfigurePhpExtension { extension } if extension == "mbstring"
    ));
}

#[test]
fn reports_a_missing_node_runtime_with_an_empty_path() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("localcodepilot-node-status-{nonce}"));
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("package.json"), r#"{"engines":{"node":"22"}}"#).unwrap();
    let project = Project::new(path.clone(), vec![RuntimeKind::Node]);
    let process = ProjectProcess {
        id: "node-status".into(),
        project_name: project.name.clone(),
        project_path: path.clone(),
        working_directory: path.clone(),
        name: "Frontend".into(),
        program: "npm".into(),
        args: vec!["run".into(), "dev".into()],
        state: ProcessState::Stopped,
        process_id: None,
        exit_code: None,
        expected_port: None,
        port_override: None,
        prepare: Vec::new(),
    };

    let environment = inspect_project_environment(&project, &[process], Some(OsStr::new("")));

    assert!(environment.needs_environment_preparation());
    assert_eq!(
        environment.can_prepare_environment(),
        cfg!(target_os = "windows")
    );
    assert!(matches!(
        environment.runtime_requirements[0].status,
        RequirementStatus::Missing
    ));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn finds_an_executable_by_its_full_path() {
    let current_executable = std::env::current_exe().expect("current executable should exist");

    assert!(find_executable(&current_executable.to_string_lossy(), None).is_some());
}

#[test]
fn rejects_a_program_that_does_not_exist() {
    assert!(find_executable("localcodepilot-program-that-does-not-exist-7d2bcfd8", None).is_none());
}

#[test]
fn creates_initials_from_the_computer_username() {
    assert_eq!(initials_from_username("Julio Cesar"), "JC");
    assert_eq!(initials_from_username("marcos"), "MA");
    assert_eq!(initials_from_username("  "), "?");
}

#[test]
fn suggests_corrections_from_process_logs() {
    assert!(
        process_error_suggestion(&["Error: Cannot find module 'vite'".into()], false)
            .unwrap()
            .contains("dependência")
    );
    assert!(
        process_error_suggestion(
            &["[LocalCodePilot] Falha: a porta 5173 deixou de responder por 6 segundos.".into()],
            false
        )
        .unwrap()
        .contains("parou de escutar")
    );
    assert!(process_error_suggestion(&[], false).is_none());
}

#[test]
fn only_a_command_the_app_can_move_is_told_to_try_again_on_a_port_in_use() {
    // #234, problem 3 (T062): the same log, two commands.
    let logs = ["Error: listen EADDRINUSE: address already in use :::3000".to_owned()];
    assert_eq!(
        process_error_suggestion(&logs, true).as_deref(),
        Some(
            "Outra aplicação ocupou a porta durante a inicialização. Tente novamente para o LocalCodePilot selecionar uma nova porta."
        )
    );
    assert_eq!(
        process_error_suggestion(&logs, false).as_deref(),
        Some(
            "A porta está em uso. O LocalCodePilot não consegue trocar a porta deste comando. Pare o programa que ocupa a porta ou altere a porta usada pelo projeto, por exemplo na variável PORT, se ele a utilizar, ou no comando de início. Depois, tente de novo."
        )
    );
}

#[test]
fn reports_missing_runtime_and_dependencies_before_starting() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("localcodepilot-readiness-{nonce}"));
    fs::create_dir(&path).unwrap();
    fs::write(path.join("package.json"), "{}").unwrap();
    let project = Project::new(path.clone(), vec![RuntimeKind::Node]);
    let process = ProjectProcess {
        id: "frontend".into(),
        project_name: project.name.clone(),
        project_path: project.path.clone(),
        working_directory: project.path.clone(),
        name: "Frontend".into(),
        program: "localcodepilot-missing-runtime-427".into(),
        args: Vec::new(),
        state: ProcessState::Stopped,
        process_id: None,
        exit_code: None,
        expected_port: None,
        port_override: None,
        prepare: Vec::new(),
    };
    let missing_runtime = inspect_project_environment(&project, &[process], None);
    assert_eq!(
        missing_runtime.missing_programs,
        ["localcodepilot-missing-runtime-427"]
    );

    let node_process = ProjectProcess {
        id: "frontend".into(),
        project_name: project.name.clone(),
        project_path: project.path.clone(),
        working_directory: project.path.clone(),
        name: "Frontend".into(),
        program: "npm".into(),
        args: vec!["run".into(), "dev".into()],
        state: ProcessState::Stopped,
        process_id: None,
        exit_code: None,
        expected_port: Some(Port::new(5173).unwrap()),
        port_override: None,
        prepare: Vec::new(),
    };
    let no_dependencies =
        inspect_project_environment(&project, std::slice::from_ref(&node_process), None);
    assert!(no_dependencies.missing_dependencies.is_empty());
    assert!(no_dependencies.install_steps.is_empty());
    fs::write(
        path.join("package.json"),
        r#"{"devDependencies":{"vite":"^6.0.0"}}"#,
    )
    .unwrap();
    let missing_dependencies =
        inspect_project_environment(&project, std::slice::from_ref(&node_process), None);
    assert_eq!(missing_dependencies.missing_dependencies, ["Node.js"]);
    assert_eq!(missing_dependencies.install_steps.len(), 1);
    assert_eq!(missing_dependencies.install_steps[0].program, "npm");
    assert_eq!(missing_dependencies.install_steps[0].args, ["install"]);

    fs::create_dir(path.join("node_modules")).unwrap();
    let installed = inspect_project_environment(&project, &[node_process], None);
    assert!(installed.missing_dependencies.is_empty());
    assert!(installed.install_steps.is_empty());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn runs_a_dependency_install_step_in_the_project_directory() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("localcodepilot-install-{nonce}"));
    fs::create_dir(&path).unwrap();

    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe".to_owned(),
        vec!["/D".into(), "/C".into(), "mkdir node_modules".into()],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh".to_owned(),
        vec!["-c".into(), "mkdir node_modules".into()],
    );
    let step = DependencyInstall {
        label: "dependências de teste".into(),
        program,
        args,
        working_directory: path.clone(),
    };

    let (sender, receiver) = mpsc::channel();
    run_dependency_installs(&[step], &sender).unwrap();
    drop(sender);
    let logs = receiver
        .into_iter()
        .filter_map(|event| match event {
            DependencyInstallEvent::Log(line) => Some(line),
            DependencyInstallEvent::Finished(_) => None,
        })
        .collect::<Vec<_>>();

    assert!(path.join("node_modules").is_dir());
    assert!(logs.iter().any(|line| line.starts_with('$')));
    assert!(logs.iter().any(|line| line.starts_with("[concluído]")));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn a_plan_that_does_not_find_the_language_after_installing_fails_at_validation() {
    // winget may answer that the package is already installed (or that an MSI has another
    // version): the plan goes on, and the validation must still fail when no program answers.
    use super::preparation_support::run_installation_plan;
    use localcodepilot_core::environments::{
        InstallationPlan, InstallationStep, InstallationStepKind,
    };
    use std::sync::atomic::AtomicBool;

    let plan = InstallationPlan {
        project_path: PathBuf::new(),
        title: "Preparar ambiente".into(),
        requirements: Vec::new(),
        steps: vec![InstallationStep {
            label: "Validar Linguagem".into(),
            detail: String::new(),
            source: None,
            requires_elevation: false,
            kind: InstallationStepKind::VerifyCommand {
                program: "lcp-programa-que-nao-existe".into(),
                args: vec!["--version".into()],
                version_constraint: None,
            },
        }],
    };
    let (sender, _receiver) = mpsc::channel();
    let Err(error) = run_installation_plan(&plan, &sender, &AtomicBool::new(false)) else {
        panic!("the validation passed without the program");
    };

    assert_eq!(
        error,
        "lcp-programa-que-nao-existe não foi encontrado depois da instalação"
    );
}

#[test]
fn a_missing_language_with_a_winget_package_is_prepared_with_the_environment() {
    use localcodepilot_platform::installations::{LANGUAGE_PACKAGES, language_package_for};
    for program in [
        "julia", "ruby", "perl", "Rscript", "lua", "deno", "mix", "swift", "sbt",
    ] {
        let environment = ProjectEnvironment {
            command_count: 1,
            missing_programs: vec![program.into()],
            ..ProjectEnvironment::default()
        };
        assert!(environment.needs_environment_preparation(), "{program}");
        assert_eq!(
            environment.can_prepare_environment(),
            cfg!(target_os = "windows"),
            "{program}"
        );
        // Windows: the card names the language and offers Preparar ambiente; elsewhere it
        // says the app does not install it yet.
        let reason = environment.problem_details().unwrap();
        if cfg!(target_os = "windows") {
            assert!(reason.starts_with("Instale "), "{reason}");
        } else {
            assert!(reason.contains("ainda não instala"), "{reason}");
        }
    }
    // Erlang comes before Elixir; Kotlin and the Scala CLI are not installed (yet).
    let elixir = language_package_for("elixir").unwrap();
    assert_eq!(elixir.packages[0].0, "Erlang.ErlangOTP");
    assert_eq!(elixir.packages[1].0, "Elixir.Elixir");
    assert!(language_package_for("kotlinc").is_none() && language_package_for("scala").is_none());
    assert_eq!(LANGUAGE_PACKAGES.len(), 21);
    assert_eq!(
        language_package_for("swipl").unwrap().packages[0].0,
        "SWI-Prolog.SWI-Prolog"
    );
    // The language the person chose for a .pl file wins and is saved by name (T088).
    let mut project = Project::new(PathBuf::from("projeto-pl"), vec![RuntimeKind::Perl]);
    let choice = crate::config::PlLanguageChoice::new(&project.path, RuntimeKind::Prolog);
    super::pl_language_ui::apply_pl_choice(&mut project, std::slice::from_ref(&choice));
    assert_eq!(project.runtimes, [RuntimeKind::Prolog]);
    let saved = serde_json::to_string(&choice).unwrap();
    assert!(saved.contains("\"linguagem\":\"prolog\""), "{saved}");
    // T087: winget and MSYS2; Groovy brings its Java first.
    for program in [
        "sbcl", "dmd", "nim", "ocaml", "gnatmake", "escript", "erl", "groovy",
    ] {
        assert!(language_package_for(program).is_some(), "{program}");
    }
    assert_eq!(
        language_package_for("groovy").unwrap().packages[0].0,
        "Microsoft.OpenJDK.21"
    );
    assert!(language_package_for("racket").is_none());
    assert_eq!(
        super::missing_language(&["racket".to_owned()]),
        Some(("Racket", false))
    );
    // The old languages of T086: GnuCOBOL, gfortran and NASM come from MSYS2 with pacman.
    for program in ["cobc", "gfortran", "nasm"] {
        let package = language_package_for(program).unwrap();
        assert_eq!(package.packages[0].0, "MSYS2.MSYS2");
        assert!(package.pacman.is_some());
    }
    assert_eq!(
        language_package_for("fpc").unwrap().packages[0].0,
        "FreePascal.FreePascalCompiler"
    );
    // GCC alone is not a call for Assembly; with NASM it is part of it.
    assert!(language_package_for("gcc").is_none());
    let missing = |programs: &[&str]| {
        super::missing_language(&programs.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>())
    };
    assert_eq!(missing(&["gcc", "nasm"]), Some(("Assembly", true)));
    assert_eq!(missing(&["cobc"]), Some(("COBOL", true)));
    assert_eq!(missing(&["gcc"]), None);
    assert_eq!(missing(&["cobc", "nasm"]), None);
}

#[test]
fn a_language_the_app_does_not_install_is_named_with_what_to_do() {
    assert_eq!(language_the_app_does_not_install("julia"), Some("Julia"));
    assert_eq!(language_the_app_does_not_install("Rscript"), Some("R"));
    assert_eq!(language_the_app_does_not_install("mix"), Some("Elixir"));
    // A tool that is not a language keeps the program's name.
    assert_eq!(language_the_app_does_not_install("cargo"), None);
}

#[test]
fn suggests_corrections_from_dependency_install_errors() {
    assert!(
            dependency_error_suggestion(
                "laravel/framework was not loaded because it is affected by security advisories (PKSA-test)",
                "composer install failed",
            )
            .contains("Laravel 12 requer PHP 8.2")
        );
    assert!(
        dependency_error_suggestion("npm ERR! code ERESOLVE", "installation failed")
            .contains("versões de pacotes incompatíveis")
    );
    assert!(
        dependency_error_suggestion("request failed: ENOTFOUND registry", "failed")
            .contains("conexão")
    );
    assert!(
        dependency_error_suggestion("Your PHP version does not satisfy that requirement", "")
            .contains("versão do runtime")
    );
    assert!(
        dependency_error_suggestion("EACCES: permission denied", "failed")
            .contains("permissão de escrita")
    );
    // Corepack without network, and a company proxy that inspects HTTPS.
    assert!(
        dependency_error_suggestion(
            "Internal Error: Error when performing the request to https://registry.npmjs.org/pnpm",
            "Preparar pnpm@9 falhou com código de saída 1"
        )
        .contains("conexão")
    );
    assert!(
        dependency_error_suggestion(
            "npm ERR! code UNABLE_TO_GET_ISSUER_CERT_LOCALLY\nnpm ERR! unable to get local issuer certificate",
            "failed"
        )
        .contains("certificado")
    );
}

#[test]
fn prepares_laravel_migration_without_changing_unrelated_dependencies() {
    let source = r#"{
    "name": "example/app",
    "require": {
        "php": "^8.3",
        "laravel/framework": "^10.0",
        "laravel/tinker": "^2.8"
    }
}"#;
    let lock = vec![1, 2, 3];

    let files = prepare_laravel_migration_files(source, Some(lock.clone()), "^13.0").unwrap();
    let document: serde_json::Value = serde_json::from_str(&files.composer_json).unwrap();

    assert_eq!(document["require"]["laravel/framework"], "^13.0");
    assert_eq!(document["require"]["laravel/tinker"], "^2.8");
    assert_eq!(files.composer_lock, Some(lock));
}

#[test]
fn recognizes_legacy_laravel_constraints_without_waiting_for_composer_to_fail() {
    assert_eq!(laravel_major("^10.0"), Some(10));
    assert_eq!(laravel_major(">=11.0 <12.0"), Some(11));
    assert_eq!(laravel_major("dev-main"), None);

    let legacy = ProjectEnvironment {
        laravel_constraint: Some("^10.0".into()),
        ..ProjectEnvironment::default()
    };
    let supported = ProjectEnvironment {
        laravel_constraint: Some("^12.0".into()),
        ..ProjectEnvironment::default()
    };

    assert_eq!(legacy.legacy_laravel_constraint(), Some("^10.0"));
    assert_eq!(supported.legacy_laravel_constraint(), None);
}

#[test]
fn selects_all_stopped_or_active_processes_for_a_project() {
    let project_path = PathBuf::from("app-gestao");
    let other_path = PathBuf::from("outro-projeto");
    let process = |id: &str, path: &PathBuf, state| ProjectProcess {
        id: id.into(),
        project_name: "Projeto".into(),
        project_path: path.clone(),
        working_directory: path.clone(),
        name: id.into(),
        program: "program".into(),
        args: Vec::new(),
        state,
        process_id: None,
        exit_code: None,
        expected_port: None,
        port_override: None,
        prepare: Vec::new(),
    };
    let processes = vec![
        process("backend", &project_path, ProcessState::Stopped),
        process("frontend", &project_path, ProcessState::Running),
        process("outro", &other_path, ProcessState::Stopped),
    ];

    assert_eq!(
        project_process_ids(&processes, &project_path, false),
        ["backend"]
    );
    assert_eq!(
        project_process_ids(&processes, &project_path, true),
        ["frontend"]
    );
}

#[test]
fn searches_processes_by_project_technology_and_command() {
    let project = Project::new(PathBuf::from("app-gestao"), vec![RuntimeKind::Php])
        .with_technologies(vec![TechnologyKind::Laravel, TechnologyKind::Vue]);
    let process = ProjectProcess {
        id: "app-gestao::npm run dev".into(),
        project_name: project.name.clone(),
        project_path: project.path.clone(),
        working_directory: project.path.clone(),
        name: "Desenvolvimento".into(),
        program: "npm".into(),
        args: vec!["run".into(), "dev".into()],
        state: ProcessState::Stopped,
        process_id: None,
        exit_code: None,
        expected_port: Some(Port::new(5173).unwrap()),
        port_override: None,
        prepare: Vec::new(),
    };

    assert!(process_matches_search(&process, Some(&project), "laravel"));
    assert!(process_matches_search(&process, Some(&project), "npm run"));
    assert!(process_matches_search(
        &process,
        Some(&project),
        "app-gestao"
    ));
    assert!(!process_matches_search(&process, Some(&project), "django"));
}

#[test]
fn exposes_only_the_backend_url_for_laravel_and_lumen() {
    let project = Project::new(PathBuf::from("app-gestao"), vec![RuntimeKind::Php])
        .with_technologies(vec![TechnologyKind::Laravel, TechnologyKind::Vue]);
    let mut process = ProjectProcess {
        id: "app-gestao::npm run dev".into(),
        project_name: project.name.clone(),
        project_path: project.path.clone(),
        working_directory: project.path.clone(),
        name: "Frontend".into(),
        program: "npm".into(),
        args: vec!["run".into(), "dev".into()],
        state: ProcessState::Running,
        process_id: Some(123),
        exit_code: None,
        expected_port: Some(Port::new(5173).unwrap()),
        port_override: None,
        prepare: Vec::new(),
    };

    assert!(!process_exposes_application_url(&project, &process));

    process.program = "php".into();
    process.args = vec!["artisan".into(), "serve".into()];
    assert!(process_exposes_application_url(&project, &process));

    let lumen = Project::new(PathBuf::from("lumen-api"), vec![RuntimeKind::Php])
        .with_technologies(vec![TechnologyKind::Lumen]);
    process.args = vec![
        "-S".into(),
        "localhost:8000".into(),
        "-t".into(),
        "public".into(),
    ];
    assert!(process_exposes_application_url(&lumen, &process));

    process.program = "npm".into();
    process.args = vec!["run".into(), "dev".into()];
    assert!(!process_exposes_application_url(&lumen, &process));

    // Flutter: the web server is a site; a desktop app is a window.
    let flutter = Project::new(PathBuf::from("app"), vec![RuntimeKind::Flutter]);
    process.program = "flutter".into();
    process.args = ["run", "-d", "web-server", "--web-port", "4180"]
        .map(String::from)
        .to_vec();
    assert!(process_exposes_application_url(&flutter, &process));
    process.args = ["run", "-d", "windows"].map(String::from).to_vec();
    assert!(!process_exposes_application_url(&flutter, &process));
}

#[test]
fn a_version_the_project_does_not_declare_is_shown_as_installed_only() {
    // O-1 (T055, CA-1 and CA-2).
    use super::requirement_line;
    let recommended = |version: &str| RuntimeRequirement {
        runtime: RuntimeKind::Python,
        command: "python".into(),
        version: VersionConstraint::recommended("3.14"),
        source: RequirementSource::Recommended,
        status: RequirementStatus::Available {
            version: version.into(),
            path: PathBuf::from("python.exe"),
        },
    };
    assert_eq!(
        requirement_line(&recommended("Python 3.13.5")),
        "Python 3.13.5 (instalado)"
    );
    assert_eq!(
        requirement_line(&recommended("3.12.1")),
        "Python 3.12.1 (instalado)"
    );
    // A version from the project's own files stays a requirement, compatible or not.
    let declared = RuntimeRequirement {
        runtime: RuntimeKind::Python,
        command: "python".into(),
        version: VersionConstraint::declared("3.11"),
        source: RequirementSource::VersionFile(PathBuf::from(".python-version")),
        status: RequirementStatus::Incompatible {
            installed_version: "Python 3.13.5".into(),
            required_version: "3.11".into(),
            path: PathBuf::from("python.exe"),
        },
    };
    assert_eq!(
        requirement_line(&declared),
        "Python 3.11 · incompatível: Python 3.13.5"
    );
}

#[test]
fn step_commands_are_shown_without_the_verbatim_prefix() {
    // O-2 (T055, CA-3 and CA-4): only the text changes; the step keeps its path.
    use super::installation_step_command;
    let program = r"\\?\C:\projetos\api\.venv\Scripts\python.exe".to_owned();
    let step = InstallationStep {
        label: "Instalar dependências Python na .venv".into(),
        detail: String::new(),
        source: None,
        requires_elevation: false,
        kind: InstallationStepKind::Command {
            program: program.clone(),
            args: vec!["-m".into(), "pip".into(), "install".into()],
            working_directory: PathBuf::from(r"C:\projetos\api"),
        },
    };
    assert_eq!(
        installation_step_command(&step),
        r"C:\projetos\api\.venv\Scripts\python.exe -m pip install"
    );
    assert!(matches!(
        &step.kind,
        InstallationStepKind::Command { program: kept, .. } if *kept == program
    ));
}

#[test]
fn a_first_compilation_is_not_cut_short_by_the_start_wait() {
    use std::time::Duration;
    // T073: `go run .` was killed after 30 s while it compiled, before any log line.
    use super::{
        PROCESS_START_CEILING, PROCESS_START_TIMEOUT, compiles_before_running, start_wait_is_over,
    };
    let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
    for (program, arguments) in [
        ("go", &["run", "."][..]),
        ("cargo", &["run"][..]),
        ("dotnet", &["watch"][..]),
        ("proj/mvnw.cmd", &["spring-boot:run"][..]),
        ("gradlew", &["bootRun"][..]),
        ("sbt", &["run"][..]),
        ("swift", &["run"][..]),
        ("zig", &["build", "run"][..]),
        ("java", &["Main.java"][..]),
    ] {
        assert!(
            compiles_before_running(program, &args(arguments)),
            "{program}"
        );
    }
    for (program, arguments) in [
        ("node", &["index.js"][..]),
        ("npm", &["run", "dev"][..]),
        ("php", &["-S", "localhost:8000"][..]),
        ("go", &["version"][..]),
        ("python", &["main.py"][..]),
    ] {
        assert!(
            !compiles_before_running(program, &args(arguments)),
            "{program}"
        );
    }

    let minute = Duration::from_secs(60);
    // A compiling command waits, silent, until the ceiling counted from Iniciar.
    assert!(!start_wait_is_over(
        5 * minute,
        5 * minute,
        true,
        false,
        false
    ));
    assert!(start_wait_is_over(
        PROCESS_START_CEILING,
        PROCESS_START_CEILING,
        true,
        false,
        false
    ));
    // Any other command fails after 30 s of silence, as before...
    assert!(start_wait_is_over(
        PROCESS_START_TIMEOUT,
        PROCESS_START_TIMEOUT,
        false,
        false,
        false
    ));
    // ...but keeps waiting while it writes to the log, never past the ceiling.
    assert!(!start_wait_is_over(
        3 * minute,
        Duration::from_secs(2),
        false,
        false,
        false
    ));
    assert!(start_wait_is_over(
        PROCESS_START_CEILING,
        Duration::from_secs(1),
        false,
        false,
        false
    ));
    // Another program on the reserved port is told after 30 s, compiling or not...
    assert!(start_wait_is_over(
        PROCESS_START_TIMEOUT,
        Duration::ZERO,
        true,
        true,
        false
    ));
    // ...and at once when the project already listens next to it (Windows shares the port
    // between `::` and 127.0.0.1).
    assert!(start_wait_is_over(
        Duration::from_secs(2),
        Duration::ZERO,
        false,
        true,
        true
    ));
}

#[test]
fn a_start_that_waited_minutes_says_how_long() {
    use super::process_state::ProcessFailure;
    use localcodepilot_core::ports::Port;
    use std::time::Duration;
    let port = Port::new(3103).unwrap();
    let quick = ProcessFailure::NoResponse {
        port,
        waited: Duration::from_secs(30),
    };
    assert_eq!(
        quick.sentence(),
        "O servidor não respondeu na porta 3103 a tempo. Veja os logs para investigar."
    );
    let long = ProcessFailure::NoResponse {
        port,
        waited: Duration::from_secs(600),
    };
    assert_eq!(
        long.sentence(),
        "O servidor não respondeu na porta 3103 após 10 minutos. Veja os logs para investigar."
    );
    assert_eq!(long.details(), ["Tempo de espera pela porta: 600 segundos"]);
}

#[test]
fn a_new_search_keeps_the_projects_that_run() {
    // T075: a search replaced the processes, so folders could not change while one ran.
    use super::process_state::merge_processes;
    use localcodepilot_core::processes::ProcessState;
    use std::collections::HashSet;
    let process = |id: &str, state: ProcessState, pid: Option<u32>| ProjectProcess {
        id: id.into(),
        project_name: id.into(),
        project_path: PathBuf::from(id),
        working_directory: PathBuf::from(id),
        name: "Servidor".into(),
        program: "node".into(),
        args: vec![],
        state,
        process_id: pid,
        exit_code: None,
        expected_port: None,
        port_override: None,
        prepare: vec![],
    };
    let previous = vec![
        process("loja", ProcessState::Running, Some(10)),
        process("api", ProcessState::Running, Some(11)),
        process("blog", ProcessState::Failed, None),
    ];
    // The new search finds loja and blog (fresh, stopped) and a new project; api's folder
    // left the search.
    let found = vec![
        process("blog", ProcessState::Stopped, None),
        process("loja", ProcessState::Stopped, None),
        process("novo", ProcessState::Stopped, None),
    ];
    let active = HashSet::from(["loja".to_owned(), "api".to_owned()]);
    let merged = merge_processes(previous, found, &active);
    let summary = merged
        .iter()
        .map(|process| (process.id.as_str(), process.state, process.process_id))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [
            // An inactive one comes from the search, its failure forgotten.
            ("blog", ProcessState::Stopped, None),
            // The running one keeps its state and PID.
            ("loja", ProcessState::Running, Some(10)),
            ("novo", ProcessState::Stopped, None),
            // Still running though the search no longer finds it.
            ("api", ProcessState::Running, Some(11)),
        ]
    );
}

#[test]
fn closing_with_projects_running_names_them() {
    let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    assert_eq!(
        super::close_consequence(&names(&["loja"])),
        "O projeto loja vai parar ao fechar o LocalCodePilot."
    );
    assert_eq!(
        super::close_consequence(&names(&["api", "loja"])),
        "Os projetos api e loja vão parar ao fechar o LocalCodePilot."
    );
    assert_eq!(
        super::close_consequence(&names(&["a", "b", "c", "d", "e"])),
        "Os projetos a, b, c e mais 2 vão parar ao fechar o LocalCodePilot."
    );
}

// P-3: "Iniciar" of one process in O que roda, in a project with a database, goes through the
// project's checks and then starts only that process.
#[test]
fn one_process_of_a_project_with_a_database_waits_for_its_checks() {
    use super::process_runtime::{one_process_needs_project_checks, processes_to_start};
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let with_database = std::env::temp_dir().join(format!("localcodepilot-p3-db-{nonce}"));
    let without = std::env::temp_dir().join(format!("localcodepilot-p3-plain-{nonce}"));
    fs::create_dir_all(&with_database).unwrap();
    fs::create_dir_all(&without).unwrap();
    fs::write(with_database.join("artisan"), "<?php\n").unwrap();
    fs::write(
        with_database.join(".env"),
        "DB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3306\nDB_DATABASE=loja\nDB_USERNAME=root\nDB_PASSWORD=\n",
    )
    .unwrap();
    fs::write(without.join("package.json"), "{}").unwrap();
    assert!(one_process_needs_project_checks(&with_database));
    assert!(!one_process_needs_project_checks(&without));

    let process = |id: &str| ProjectProcess {
        id: id.into(),
        project_name: "loja".into(),
        project_path: with_database.clone(),
        working_directory: with_database.clone(),
        name: id.into(),
        program: "php".into(),
        args: Vec::new(),
        state: ProcessState::Stopped,
        process_id: None,
        exit_code: None,
        expected_port: None,
        port_override: None,
        prepare: Vec::new(),
    };
    let processes = [process("servidor"), process("fila")];
    let only = "fila".to_owned();
    assert_eq!(
        processes_to_start(&processes, &with_database, Some(&only)),
        vec!["fila".to_owned()]
    );
    assert_eq!(
        processes_to_start(&processes, &with_database, None),
        vec!["servidor".to_owned(), "fila".to_owned()]
    );
    fs::remove_dir_all(with_database).unwrap();
    fs::remove_dir_all(without).unwrap();
}

#[test]
fn r_with_a_temporary_folder_with_spaces_says_what_to_do() {
    let suggestion =
        process_error_suggestion(&["Erro fatal: 'R_TempDir' contains space".into()], false)
            .expect("a suggestion");
    assert!(suggestion.starts_with("O R não conseguiu usar uma pasta temporária sem espaços."));
}

#[test]
fn a_folder_too_long_for_windows_says_to_move_the_project() {
    let invalid = || std::io::Error::from_raw_os_error(267);
    let long = PathBuf::from(format!(r"C:\dev\{}\app", "pasta-longa-".repeat(22)));
    let short = PathBuf::from(r"C:\dev\app");
    let long_error = super::spawn_error(&invalid(), &long);
    assert!(long_error.contains("caracteres)"));
    // The same code with a short folder (one that does not exist, say) keeps its own text.
    let short_error = super::spawn_error(&invalid(), &short);
    assert!(!short_error.contains("caracteres)"));
    let error = format!("Não foi possível executar python -m venv .venv: {long_error}");
    assert_eq!(
        dependency_error_suggestion("", &error),
        super::PATH_TOO_LONG
    );
    assert_ne!(
        dependency_error_suggestion("", &format!("Não foi possível executar x: {short_error}")),
        super::PATH_TOO_LONG
    );
    assert_eq!(
        super::ProcessFailure::SpawnFailed(long_error).sentence(),
        super::PATH_TOO_LONG
    );
    assert_eq!(
        super::ProcessFailure::SpawnFailed(short_error).sentence(),
        "Não foi possível iniciar o processo."
    );
    // Other errors keep their own text.
    assert_eq!(
        super::ProcessFailure::SpawnFailed("Acesso negado. (os error 5)".into()).sentence(),
        "Não foi possível iniciar o processo."
    );
}

#[test]
fn an_elixir_project_without_dependencies_does_not_ask_to_fetch_them() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("localcodepilot-mix-{nonce}"));
    let write = |path: &std::path::Path, contents: &str| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    };

    // What `mix new` creates: the example dependencies are comments.
    let fresh = root.join("fresh");
    write(
        &fresh.join("mix.exs"),
        "defmodule App.MixProject do\n  def project, do: [app: :app, deps: deps()]\n  def application, do: [mod: {App.Application, []}]\n  defp deps do\n    [\n      # {:dep_from_hexpm, \"~> 0.3.0\"},\n    ]\n  end\nend\n",
    );
    assert!(!mix_project_needs_dependencies(&fresh));

    let with_hex = root.join("with-hex");
    write(
        &with_hex.join("mix.exs"),
        "defp deps, do: [{:jason, \"~> 1.4\"}]\n",
    );
    assert!(mix_project_needs_dependencies(&with_hex));

    // An umbrella fetches what its apps declare, not the links between them.
    let umbrella = root.join("umbrella");
    write(
        &umbrella.join("mix.exs"),
        "def project, do: [apps_path: \"apps\"]\n",
    );
    write(
        &umbrella.join("apps").join("web").join("mix.exs"),
        "defp deps, do: [{:core, in_umbrella: true}]\n",
    );
    assert!(!mix_project_needs_dependencies(&umbrella));
    write(
        &umbrella.join("apps").join("core").join("mix.exs"),
        "defp deps, do: [{:plug, \"~> 1.16\"}]\n",
    );
    assert!(mix_project_needs_dependencies(&umbrella));

    assert!(!mix_project_needs_dependencies(&root.join("missing")));
    let _ = fs::remove_dir_all(root);
}
