use localcodepilot_core::{
    containers::{ContainerProject, ContainerService},
    languages,
};
use serde_yaml_ng::Value;
use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::Path,
};

pub const COMPOSE_FILES: &[&str] = &[
    "compose.yaml",
    "compose.yml",
    "docker-compose.yaml",
    "docker-compose.yml",
];

pub fn has_container_markers(directory: &Path) -> bool {
    ["Dockerfile", "Containerfile"]
        .iter()
        .chain(COMPOSE_FILES)
        .any(|file| directory.join(file).is_file())
}

/// Whether the WordPress site in `site` is meant to run through Compose: a Compose manifest
/// in the site folder or above it, in one of its subfolders (`docker/`, `infra/`), or anywhere
/// in the project when it declares a WordPress image. A Compose file for an unrelated sibling
/// service does not count.
pub fn wordpress_uses_compose(project_root: &Path, site: &Path) -> bool {
    detect_container_projects(project_root)
        .iter()
        .filter(|project| project.compose_file.is_some())
        .any(|project| {
            site.starts_with(&project.directory)
                || project.directory.starts_with(site)
                || project.services.iter().any(|service| {
                    service
                        .image
                        .as_deref()
                        .is_some_and(|image| image.to_ascii_lowercase().contains("wordpress"))
                })
        })
}

/// Whether a plain PHP site in `site` is meant to run through Compose. Unlike WordPress, a PHP
/// project often keeps only its database in Compose and serves the site with PHP on the
/// machine, so a Compose file counts only when it sits in the site folder, above it or in one
/// of its subfolders, and declares a service that serves the site: one that builds its own
/// image, or a PHP, WordPress or web server image.
pub fn php_site_uses_compose(project_root: &Path, site: &Path) -> bool {
    detect_container_projects(project_root)
        .iter()
        .filter(|project| project.compose_file.is_some())
        .filter(|project| {
            site.starts_with(&project.directory) || project.directory.starts_with(site)
        })
        .any(|project| project.services.iter().any(serves_a_php_site))
}

fn serves_a_php_site(service: &ContainerService) -> bool {
    if service.builds_image {
        return true;
    }
    let Some(image) = service.image.as_deref() else {
        return false;
    };
    // `docker.io/library/nginx:alpine` -> `nginx`.
    let name = image
        .rsplit('/')
        .next()
        .unwrap_or(image)
        .split([':', '@'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    // phpMyAdmin only manages the database.
    if name.contains("phpmyadmin") {
        return false;
    }
    ["php", "wordpress", "httpd", "apache", "nginx", "caddy"]
        .iter()
        .any(|server| name.contains(server))
}

pub fn detect_container_projects(root: &Path) -> Vec<ContainerProject> {
    let mut projects = Vec::new();
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([(root.to_path_buf(), 0)]);
    while let Some((directory, depth)) = queue.pop_front() {
        if !seen.insert(directory.clone()) {
            continue;
        }
        if has_container_markers(&directory) {
            let mut project = ContainerProject {
                dockerfile: ["Dockerfile", "Containerfile"]
                    .iter()
                    .map(|file| directory.join(file))
                    .find(|file| file.is_file()),
                compose_file: COMPOSE_FILES
                    .iter()
                    .map(|file| directory.join(file))
                    .find(|file| file.is_file()),
                compose_overrides: [
                    "compose.override.yaml",
                    "compose.override.yml",
                    "docker-compose.override.yaml",
                    "docker-compose.override.yml",
                ]
                .iter()
                .map(|file| directory.join(file))
                .filter(|file| file.is_file())
                .collect(),
                directory: directory.clone(),
                ..ContainerProject::default()
            };
            // `COMPOSE_FILE` in the folder's .env chooses the files, as Compose itself does.
            if let Some(files) = compose_files_from_env(&directory) {
                project.compose_file = files.first().cloned();
                project.compose_overrides = files.iter().skip(1).cloned().collect();
                project.compose_files_from_env = true;
            }
            if let Some(dockerfile) = &project.dockerfile {
                project.base_images = fs::read_to_string(dockerfile)
                    .map(|contents| languages::dockerfile_base_images(&contents))
                    .unwrap_or_default();
            }
            if let Some(file) = &project.compose_file {
                match parse_compose(file) {
                    Ok((services, warnings)) => {
                        project.services = services;
                        project.warnings = warnings;
                    }
                    Err(error) => project.error = Some(error),
                }
                // The overrides add services, profiles, builds and mounts (T067).
                for file in &project.compose_overrides {
                    match parse_compose(file) {
                        Ok((services, warnings)) => {
                            merge_services(&mut project.services, services);
                            project.warnings.extend(warnings);
                        }
                        Err(error) => project.warnings.push(format!(
                            "{}: {error}",
                            file.file_name().unwrap_or_default().to_string_lossy()
                        )),
                    }
                }
                if COMPOSE_FILES
                    .iter()
                    .filter(|name| directory.join(name).is_file())
                    .count()
                    > 1
                {
                    project.warnings.push(
                        "Há mais de um manifesto Compose; a prévia usa o arquivo indicado.".into(),
                    );
                }
                if !project.compose_overrides.is_empty() {
                    project.warnings.push("Arquivo de override encontrado. A prévia junta os serviços dos arquivos; a validação e a execução enviam os arquivos ao Compose na ordem exibida.".into());
                }
                project.warnings.push("Prévia das declarações do arquivo: variáveis, perfis e referências externas não foram resolvidos. Valide a configuração efetiva com Compose antes de iniciar.".into());
            }
            projects.push(project);
        }
        if depth >= 8 {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&directory) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if entry
                    .file_type()
                    .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
                    && !name.starts_with('.')
                    && !super::IGNORED_DIRECTORIES
                        .iter()
                        .any(|ignored| name.eq_ignore_ascii_case(ignored))
                    && !entry.path().join(".localcodepilot-ignore").is_file()
                {
                    queue.push_back((entry.path(), depth + 1));
                }
            }
        }
    }
    // A file that another Compose file includes is part of that environment, not one of its
    // own: started alone, it would get a name of its own (T067).
    let mut included = HashSet::new();
    for project in &projects {
        for file in project
            .compose_file
            .iter()
            .chain(&project.compose_overrides)
        {
            collect_includes(file, 0, &mut included);
        }
    }
    projects.retain(|project| {
        project.compose_file.as_ref().is_none_or(|file| {
            !included.contains(&fs::canonicalize(file).unwrap_or_else(|_| file.clone()))
        })
    });
    projects.sort_by(|a, b| a.directory.cmp(&b.directory));
    projects
}

/// The files a Compose file includes, and those they include in turn.
fn collect_includes(file: &Path, depth: usize, out: &mut HashSet<std::path::PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(contents) = fs::read_to_string(file) else {
        return;
    };
    let Ok(document) = serde_yaml_ng::from_str::<Value>(contents.trim_start_matches('\u{feff}'))
    else {
        return;
    };
    let base = file.parent().unwrap_or(Path::new("."));
    for path in included_files(&document) {
        let target = base.join(path);
        let resolved = fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
        if out.insert(resolved) {
            collect_includes(&target, depth + 1, out);
        }
    }
}

/// The files `COMPOSE_FILE` names in the folder's .env, when they exist.
fn compose_files_from_env(directory: &Path) -> Option<Vec<std::path::PathBuf>> {
    let contents = fs::read_to_string(directory.join(".env")).ok()?;
    let value = crate::database_connection::dotenv_value(&contents, "COMPOSE_FILE")?;
    let separator = crate::database_connection::dotenv_value(&contents, "COMPOSE_PATH_SEPARATOR")
        .unwrap_or_else(|| {
            if cfg!(windows) {
                ";".into()
            } else {
                ":".into()
            }
        });
    let files: Vec<_> = value
        .split(separator.as_str())
        .map(str::trim)
        .filter(|file| !file.is_empty())
        .map(|file| directory.join(file))
        .collect();
    (!files.is_empty() && files.iter().all(|file| file.is_file())).then_some(files)
}

/// Adds the services of another file: a service already known takes its image, build,
/// ports, profiles and mounts (T067).
fn merge_services(services: &mut Vec<ContainerService>, extra: Vec<ContainerService>) {
    for service in extra {
        let Some(known) = services.iter_mut().find(|known| known.name == service.name) else {
            services.push(service);
            continue;
        };
        if service.image.is_some() {
            known.image = service.image;
        }
        if service.builds_image {
            known.builds_image = true;
            known.build_context = service.build_context;
            known.build_key = service.build_key;
        }
        for port in service.ports {
            if !known.ports.contains(&port) {
                known.ports.push(port);
            }
        }
        for profile in service.profiles {
            if !known.profiles.contains(&profile) {
                known.profiles.push(profile);
            }
        }
        known.binds.extend(service.binds);
    }
    services.sort_by(|a, b| a.name.cmp(&b.name));
}

fn parse_compose(file: &Path) -> Result<(Vec<ContainerService>, Vec<String>), String> {
    parse_compose_at(file, 0)
}

/// `include:` entries, as paths relative to the including file.
fn included_files(document: &Value) -> Vec<String> {
    let Some(entries) = document.get("include").and_then(Value::as_sequence) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries {
        match entry {
            Value::String(path) => files.push(path.clone()),
            other => match other.get("path") {
                Some(Value::String(path)) => files.push(path.clone()),
                Some(Value::Sequence(paths)) => {
                    files.extend(paths.iter().filter_map(Value::as_str).map(str::to_owned));
                }
                _ => {}
            },
        }
    }
    files
}

/// A folder of the machine, as a path relative to `base` or absolute; variables are left out.
fn host_folder(base: &Path, value: &str) -> Option<std::path::PathBuf> {
    let value = value.trim();
    if value.is_empty() || value.contains('$') {
        return None;
    }
    let path = Path::new(value);
    if value.starts_with('.') || path.is_absolute() {
        Some(base.join(path))
    } else {
        None
    }
}

/// The host side of a short volume (`./src:/app:ro`); a Windows drive letter is kept.
fn short_volume_source(volume: &str) -> &str {
    let bytes = volume.as_bytes();
    let start = if bytes.len() > 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        2
    } else {
        0
    };
    match volume[start..].find(':') {
        Some(index) => &volume[..start + index],
        None => volume,
    }
}

fn parse_compose_at(
    file: &Path,
    depth: usize,
) -> Result<(Vec<ContainerService>, Vec<String>), String> {
    if fs::metadata(file)
        .map_err(|_| "Não foi possível ler o manifesto Compose")?
        .len()
        > 1_048_576
    {
        return Err("O manifesto excede o limite de 1 MiB desta prévia".into());
    }
    let contents =
        fs::read_to_string(file).map_err(|_| "Não foi possível ler o manifesto Compose")?;
    let contents = contents.trim_start_matches('\u{feff}');
    let document: Value = serde_yaml_ng::from_str(contents).map_err(|error| {
        error.location().map_or_else(
            || "YAML inválido no manifesto Compose".into(),
            |location| {
                format!(
                    "YAML inválido na linha {}, coluna {}",
                    location.line(),
                    location.column()
                )
            },
        )
    })?;
    let base = file.parent().unwrap_or(Path::new("."));
    let mut warnings = Vec::new();
    // `include:` brings the services of other files, each read from its own folder (T067).
    let mut included = Vec::new();
    for path in included_files(&document) {
        let target = base.join(&path);
        let parsed = if depth < 4 {
            parse_compose_at(&target, depth + 1)
        } else {
            Err("include aninhado demais".into())
        };
        match parsed {
            Ok((services, more)) => {
                merge_services(&mut included, services);
                warnings.extend(more);
            }
            Err(error) => warnings.push(format!(
                "O arquivo include {path} não foi carregado nesta prévia: {error}."
            )),
        }
    }
    let empty = serde_yaml_ng::Mapping::new();
    let services = match document.get("services").and_then(Value::as_mapping) {
        Some(services) if !services.is_empty() => services,
        _ if !included.is_empty() => &empty,
        _ => return Err("Nenhum mapa services válido no arquivo base. Serviços externos não são resolvidos nesta prévia.".into()),
    };
    let mut result = Vec::new();
    for (name, service) in services {
        let name = name
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or("Nome de serviço inválido")?;
        if service.as_mapping().is_none() {
            return Err(format!("A declaração de {name} deve ser um mapa"));
        }
        if service.get("extends").is_some() || service.get("<<").is_some() {
            warnings.push(format!(
                "{name}: extends ou fragmentos herdados não foram resolvidos."
            ));
        }
        let ports = service
            .get("ports")
            .and_then(Value::as_sequence)
            .map(|ports| ports.iter().filter_map(port_label).collect())
            .unwrap_or_default();
        let profiles = service
            .get("profiles")
            .and_then(Value::as_sequence)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let build = service.get("build");
        let (context, dockerfile, args, target) = match build {
            Some(Value::String(context)) => {
                (Some(context.clone()), None, String::new(), String::new())
            }
            Some(build) => {
                let args = match build.get("args") {
                    Some(Value::Mapping(map)) => {
                        let mut pairs: Vec<String> = map
                            .iter()
                            .map(|(key, value)| {
                                format!(
                                    "{}={}",
                                    key.as_str().unwrap_or_default(),
                                    scalar(value).unwrap_or_default()
                                )
                            })
                            .collect();
                        pairs.sort();
                        pairs.join(",")
                    }
                    Some(Value::Sequence(items)) => {
                        let mut pairs: Vec<String> = items.iter().filter_map(scalar).collect();
                        pairs.sort();
                        pairs.join(",")
                    }
                    _ => String::new(),
                };
                (
                    Some(
                        build
                            .get("context")
                            .and_then(Value::as_str)
                            .unwrap_or(".")
                            .to_owned(),
                    ),
                    build
                        .get("dockerfile")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    args,
                    // Another stage of the same Dockerfile is another image (T069).
                    build
                        .get("target")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                )
            }
            None => (None, None, String::new(), String::new()),
        };
        let build_context = context
            .as_deref()
            .and_then(|context| host_folder(base, context).or_else(|| Some(base.join(context))));
        let build_key = build_context.as_ref().map(|context| {
            format!(
                "{}|{}|{args}|{target}",
                context.display(),
                dockerfile.as_deref().unwrap_or("Dockerfile")
            )
        });
        let binds = service
            .get("volumes")
            .and_then(Value::as_sequence)
            .map(|volumes| {
                volumes
                    .iter()
                    .filter_map(|volume| match volume {
                        Value::String(short) => host_folder(base, short_volume_source(short)),
                        long => long
                            .get("source")
                            .and_then(Value::as_str)
                            .filter(|_| {
                                long.get("type").and_then(Value::as_str).unwrap_or("bind") == "bind"
                            })
                            .and_then(|source| host_folder(base, source)),
                    })
                    .collect()
            })
            .unwrap_or_default();
        result.push(ContainerService {
            name: name.into(),
            image: service
                .get("image")
                .and_then(Value::as_str)
                .map(str::to_owned),
            builds_image: build.is_some(),
            ports,
            profiles,
            build_context,
            build_key,
            binds,
        });
    }
    merge_services(&mut included, result);
    Ok((included, warnings))
}

fn scalar(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|value| value.to_string()))
}

fn port_label(value: &Value) -> Option<String> {
    if let Some(short) = scalar(value) {
        return Some(short);
    }
    let target = scalar(value.get("target")?)?;
    let published = value.get("published").and_then(scalar);
    let host = value.get("host_ip").and_then(Value::as_str);
    let protocol = value
        .get("protocol")
        .and_then(Value::as_str)
        .unwrap_or("tcp");
    Some(match (host, published) {
        (Some(host), Some(port)) => format!("{host}:{port}:{target}/{protocol}"),
        (None, Some(port)) => format!("{port}:{target}/{protocol}"),
        (_, None) => format!("porta dinâmica → {target}/{protocol}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_build_stage_is_another_image() {
        let root = fixture("estagios");
        fs::write(
            root.join("compose.yaml"),
            "services:
  api:
    build:
      context: .
      target: app
  worker:
    build:
      context: .
      target: app
  tests:
    build:
      context: .
      target: tests
",
        )
        .unwrap();
        let projects = detect_container_projects(&root);
        let key = |name: &str| {
            projects[0]
                .services
                .iter()
                .find(|service| service.name == name)
                .and_then(|service| service.build_key.clone())
        };
        assert_eq!(key("api"), key("worker"));
        assert_ne!(key("api"), key("tests"));
    }

    #[test]
    fn reads_included_files_builds_mounts_and_profiles() {
        let root = fixture("monorepo");
        fs::create_dir_all(root.join("modulos").join("pedidos")).unwrap();
        fs::write(
            root.join("compose.yaml"),
            "include:\n  - modulos/pedidos/compose.yaml\nservices:\n  api:\n    build:\n      context: .\n      dockerfile: docker/Dockerfile\n      args:\n        SERVICE: api\n    profiles: [services]\n  worker:\n    build:\n      context: .\n      dockerfile: docker/Dockerfile\n      args: [SERVICE=api]\n    volumes: ['./services/api:/var/www', 'dados:/data']\n",
        )
        .unwrap();
        fs::write(
            root.join("modulos").join("pedidos").join("compose.yaml"),
            "services:\n  pedidos:\n    build: .\n",
        )
        .unwrap();
        let projects = detect_container_projects(&root);
        // The included file is part of the root environment, not one of its own.
        assert_eq!(projects.len(), 1, "{projects:?}");
        let services = &projects[0].services;
        let names: Vec<_> = services
            .iter()
            .map(|service| service.name.as_str())
            .collect();
        assert_eq!(names, ["api", "pedidos", "worker"]);
        let api = &services[0];
        let worker = &services[2];
        assert_eq!(api.profiles, ["services"]);
        assert_eq!(
            api.build_key, worker.build_key,
            "same image for the API and its worker"
        );
        assert_eq!(worker.binds, [root.join("./services/api")]);
        assert_eq!(
            services[1].build_context,
            Some(root.join("modulos").join("pedidos").join("."))
        );
        assert!(projects[0].error.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn compose_file_in_dotenv_chooses_the_files() {
        let root = fixture("compose-file-env");
        fs::write(
            root.join("compose.yaml"),
            "services:\n  app:\n    image: busybox\n",
        )
        .unwrap();
        fs::write(
            root.join("compose.dev.yaml"),
            "services:\n  tools:\n    image: busybox\n",
        )
        .unwrap();
        let separator = if cfg!(windows) { ";" } else { ":" };
        fs::write(
            root.join(".env"),
            format!("COMPOSE_FILE=compose.yaml{separator}compose.dev.yaml\n"),
        )
        .unwrap();
        let projects = detect_container_projects(&root);
        assert!(projects[0].compose_files_from_env);
        assert!(projects[0].compose_file_arguments().is_empty());
        let names: Vec<_> = projects[0]
            .services
            .iter()
            .map(|service| service.name.as_str())
            .collect();
        assert_eq!(names, ["app", "tools"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn classifies_container_projects_and_retains_native_stack() {
        let root = fixture("classification");
        fs::write(root.join("Dockerfile"), "FROM scratch").unwrap();
        assert_eq!(
            crate::detect_technologies(&root),
            [localcodepilot_core::technologies::TechnologyKind::Containers]
        );
        fs::write(root.join("package.json"), "{}").unwrap();
        let technologies = crate::detect_technologies(&root);
        assert!(
            technologies.contains(&localcodepilot_core::technologies::TechnologyKind::Containers)
        );
        assert!(
            technologies.contains(&localcodepilot_core::technologies::TechnologyKind::JavaScript)
        );
        assert!(crate::detect(&root).contains(&localcodepilot_core::runtimes::RuntimeKind::Node));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn flags_overrides_includes_and_external_references_as_unresolved() {
        let root = fixture("references");
        fs::write(root.join("compose.yaml"), "include: [other.yaml]\nservices:\n  web:\n    extends:\n      file: base.yaml\n      service: web\n").unwrap();
        fs::write(root.join("compose.override.yaml"), "services: {}\n").unwrap();
        let projects = detect_container_projects(&root);
        assert!(
            projects[0]
                .warnings
                .iter()
                .any(|message| message.contains("override"))
        );
        assert!(
            projects[0]
                .warnings
                .iter()
                .any(|message| message.contains("include"))
        );
        assert!(
            projects[0]
                .warnings
                .iter()
                .any(|message| message.contains("extends"))
        );
        fs::remove_dir_all(root).unwrap();
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("lcp-containers-{name}-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn reads_a_compose_file_saved_with_a_bom() {
        let directory = std::env::temp_dir().join(format!(
            "lcp-compose-bom-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&directory).unwrap();
        let file = directory.join("compose.yaml");
        fs::write(&file, "\u{feff}services:\n  web:\n    image: nginx\n").unwrap();
        let (services, _) = parse_compose(&file).unwrap();
        assert_eq!(services.len(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn parses_base_services_profiles_and_both_port_forms_without_secrets() {
        let root = fixture("compose");
        fs::write(root.join("compose.yaml"), "services:\n  web:\n    image: nginx:alpine\n    ports: [\"${PORT:-8080}:80\"]\n    environment:\n      PASSWORD: private-token\n  worker:\n    build: .\n    profiles: [jobs]\n    ports:\n      - target: 9000\n        published: \"9001\"\n        host_ip: 127.0.0.1\n        protocol: udp\n").unwrap();
        fs::write(root.join("docker-compose.yml"), "invalid: [").unwrap();
        let projects = detect_container_projects(&root);
        let project = &projects[0];
        assert!(project.error.is_none());
        assert_eq!(project.services.len(), 2);
        assert_eq!(project.services[0].ports, ["${PORT:-8080}:80"]);
        assert_eq!(project.services[1].ports, ["127.0.0.1:9001:9000/udp"]);
        assert_eq!(project.services[1].profiles, ["jobs"]);
        assert!(project.services[1].builds_image);
        assert!(!format!("{project:?}").contains("private-token"));
        assert!(
            project
                .compose_file
                .as_ref()
                .unwrap()
                .ends_with("compose.yaml")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn diagnoses_invalid_yaml_without_offering_commands() {
        let root = fixture("invalid");
        fs::write(root.join("compose.yml"), "services: [").unwrap();
        let projects = detect_container_projects(&root);
        assert!(
            projects[0]
                .error
                .as_ref()
                .unwrap()
                .contains("YAML inválido")
        );
        assert!(
            projects[0]
                .proposed_commands(localcodepilot_core::containers::ContainerEngine::Docker)
                .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_dockerfile_and_skips_ignored_fixtures_and_dependencies() {
        let root = fixture("scan");
        for directory in ["app", "qa/sample", "node_modules/dependency"] {
            fs::create_dir_all(root.join(directory)).unwrap();
            fs::write(root.join(directory).join("Dockerfile"), "FROM scratch").unwrap();
        }
        fs::write(root.join("qa/.localcodepilot-ignore"), "").unwrap();
        let projects = detect_container_projects(&root);
        assert_eq!(projects.len(), 1);
        assert!(projects[0].directory.ends_with("app"));
        assert_eq!(
            projects[0].proposed_commands(localcodepilot_core::containers::ContainerEngine::Podman)
                [0]
            .args[0],
            "build"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
