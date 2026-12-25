//! Perl or Prolog for a project's `.pl` entry file (T088). The content tells most of the time
//! (`localcodepilot_runtime::entry_languages::pl_language`); otherwise the card asks once,
//! the choice is saved per project, wins over a later detection and can be changed in
//! Detalhes.

use super::*;
use crate::config::PlLanguageChoice;

pub(super) const PL_CHOICE_REASON: &str =
    "Este arquivo .pl pode ser Perl ou Prolog. Escolha a linguagem para iniciar.";

/// The language the person chose for the project's `.pl` file replaces the detected one.
pub(super) fn apply_pl_choice(project: &mut Project, choices: &[PlLanguageChoice]) {
    let Some(choice) = choices.iter().find(|choice| choice.project == project.path) else {
        return;
    };
    let chosen = choice.runtime();
    for runtime in &mut project.runtimes {
        if matches!(runtime, RuntimeKind::Perl | RuntimeKind::Prolog) {
            *runtime = chosen;
        }
    }
}

impl LocalCodePilot {
    /// The language saved for the project's `.pl` file, if the person chose one.
    pub(super) fn pl_choice(&self, project: &Path) -> Option<RuntimeKind> {
        self.workspace_state
            .pl_languages
            .iter()
            .find(|choice| choice.project == project)
            .map(PlLanguageChoice::runtime)
    }

    pub(super) fn open_pl_language_dialog(&mut self, project: &Path) {
        if self.managed.project_is_running(project) {
            self.notify("Pare o projeto antes de trocar a linguagem.");
            return;
        }
        self.pl_language_dialog = Some(project.to_path_buf());
    }

    fn save_pl_choice(&mut self, project_path: &Path, runtime: RuntimeKind) {
        self.workspace_state
            .pl_languages
            .retain(|choice| choice.project != project_path);
        self.workspace_state
            .pl_languages
            .push(PlLanguageChoice::new(project_path, runtime));
        self.workspace_dirty = true;
        self.persist_workspace_state(true);
        let Some(index) = self
            .projects
            .iter()
            .position(|project| project.path == project_path)
        else {
            return;
        };
        apply_pl_choice(
            &mut self.projects[index],
            &self.workspace_state.pl_languages,
        );
        let project = self.projects[index].clone();
        let processes = project_processes(&project, &self.workspace_state.custom_commands);
        self.managed
            .processes
            .retain(|process| process.project_path != project_path);
        self.managed.processes.extend(processes);
        let environment = inspect_project_environment(
            &project,
            &self.managed.processes,
            self.environment_path.as_deref(),
        );
        self.project_environments
            .insert(project_path.to_path_buf(), environment);
        // The card shows the next step: Iniciar, an installation or a start command.
        self.notify(format!("Linguagem do arquivo .pl: {runtime}."));
    }

    pub(super) fn pl_language_dialog(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pl_language_dialog.clone() else {
            return;
        };
        let current = self.pl_choice(&path);
        let mut chosen = None;
        let mut cancel = false;
        egui::Window::new("Linguagem do arquivo .pl")
            .id(egui::Id::unique("pl-language-dialog"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 48.0).clamp(260.0, 480.0));
                ui.label(PL_CHOICE_REASON);
                ui.label(
                    RichText::new(
                        "A escolha fica salva para este projeto e pode ser trocada em Detalhes.",
                    )
                    .color(theme::MUTED),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    for runtime in [RuntimeKind::Perl, RuntimeKind::Prolog] {
                        let label = if current == Some(runtime) {
                            format!("{runtime} (atual)")
                        } else {
                            runtime.to_string()
                        };
                        if ui.button(label).clicked() {
                            chosen = Some(runtime);
                        }
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel = true;
                    }
                });
            });
        if let Some(runtime) = chosen {
            self.pl_language_dialog = None;
            self.save_pl_choice(&path, runtime);
        } else if cancel || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.pl_language_dialog = None;
        }
    }
}
