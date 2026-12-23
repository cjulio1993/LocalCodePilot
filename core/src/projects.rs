use crate::{runtimes::RuntimeKind, technologies::TechnologyKind};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub path: PathBuf,
    pub runtimes: Vec<RuntimeKind>,
    pub technologies: Vec<TechnologyKind>,
    pub modified_at: Option<SystemTime>,
}

impl Project {
    pub fn new(path: PathBuf, runtimes: Vec<RuntimeKind>) -> Self {
        let path = path.canonicalize().unwrap_or(path);
        let modified_at = latest_modified_at(&path);
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("Novo projeto")
            .to_owned();
        Self {
            name,
            path,
            runtimes,
            technologies: Vec::new(),
            modified_at,
        }
    }

    pub fn with_technologies(mut self, technologies: Vec<TechnologyKind>) -> Self {
        self.technologies = technologies;
        self
    }

    pub fn shows_runtime(&self, runtime: RuntimeKind) -> bool {
        match runtime {
            RuntimeKind::Node | RuntimeKind::Python
                if self.technologies.contains(&TechnologyKind::StaticSite) =>
            {
                false
            }
            RuntimeKind::Node => !self
                .technologies
                .iter()
                .any(|technology| technology.uses_node_tooling()),
            RuntimeKind::Flutter => !self.technologies.contains(&TechnologyKind::Flutter),
            _ => true,
        }
    }

    /// Technologies shown to the user. WordPress is still detected, because it decides how
    /// the site starts and where the database is, but it is presented as the PHP project it is.
    pub fn shown_technologies(&self) -> impl Iterator<Item = TechnologyKind> + '_ {
        self.technologies
            .iter()
            .copied()
            .filter(|technology| *technology != TechnologyKind::WordPress)
    }

    pub fn display_stack(&self) -> String {
        let labels = self
            .shown_technologies()
            .map(|technology| technology.to_string())
            .chain(
                self.runtimes
                    .iter()
                    .copied()
                    .filter(|runtime| self.shows_runtime(*runtime))
                    .map(|runtime| runtime.to_string()),
            )
            .collect::<Vec<_>>();
        if labels.is_empty() {
            "Projeto local".into()
        } else {
            labels.join(" + ")
        }
    }
}

fn latest_modified_at(root: &Path) -> Option<SystemTime> {
    let mut latest = root
        .metadata()
        .and_then(|metadata| metadata.modified())
        .ok();
    let Ok(entries) = fs::read_dir(root) else {
        return latest;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_file()
            && let Ok(modified) = entry.metadata().and_then(|metadata| metadata.modified())
        {
            latest = Some(latest.map_or(modified, |current| current.max(modified)));
        }
    }

    latest
}

#[derive(Debug, Default)]
pub struct ProjectCatalog {
    projects: Vec<Project>,
    /// The resolved folder of each project, so adding one is a lookup, not a comparison with
    /// every earlier project (that was quadratic, with two `canonicalize` calls per pair,
    /// and made the search take 17 s with 3,000 projects: T066, #234).
    seen: HashSet<PathBuf>,
}

impl ProjectCatalog {
    pub fn projects(&self) -> &[Project] {
        &self.projects
    }

    pub fn into_projects(self) -> Vec<Project> {
        self.projects
    }

    pub fn add(&mut self, project: Project) -> bool {
        let key = resolved(&project.path);
        if !self.seen.insert(key) {
            return false;
        }
        self.projects.push(project);
        true
    }

    pub fn search(&self, query: &str) -> Vec<&Project> {
        let query = query.trim().to_lowercase();
        self.projects
            .iter()
            .filter(|project| {
                query.is_empty()
                    || project.name.to_lowercase().contains(&query)
                    || project
                        .path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
            })
            .collect()
    }
}

fn resolved(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::technologies::TechnologyKind;

    #[test]
    fn a_folder_that_cannot_be_resolved_is_still_added_once() {
        let missing = std::env::temp_dir().join("lcp-t066-pasta-que-nao-existe");
        let mut catalog = ProjectCatalog::default();
        assert!(catalog.add(Project::new(missing.clone(), vec![])));
        assert!(!catalog.add(Project::new(missing.clone(), vec![])));
        assert!(catalog.add(Project::new(missing.join("outra"), vec![])));
        assert_eq!(catalog.projects().len(), 2);
    }

    #[test]
    fn catalog_rejects_duplicate_paths() {
        let mut catalog = ProjectCatalog::default();
        let project = Project::new(PathBuf::from("project"), vec![RuntimeKind::Rust]);
        assert!(catalog.add(project.clone()));
        assert!(!catalog.add(project));
    }

    #[test]
    fn wordpress_is_presented_as_php() {
        let project = Project::new(PathBuf::from("blog"), vec![RuntimeKind::Php])
            .with_technologies(vec![TechnologyKind::WordPress, TechnologyKind::Containers]);
        assert_eq!(project.display_stack(), "Containers + PHP");
        assert!(project.technologies.contains(&TechnologyKind::WordPress));
    }

    #[test]
    fn display_stack_prefers_detected_technologies_over_node() {
        let project = Project::new(PathBuf::from("project"), vec![RuntimeKind::Node])
            .with_technologies(vec![TechnologyKind::Vue, TechnologyKind::TypeScript]);

        assert_eq!(project.display_stack(), "Vue + TypeScript");
    }
}
