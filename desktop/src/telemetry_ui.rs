//! Settings > Privacidade: the opt-in usage statistics (T043), and the few places of the app
//! that report an event. The section exists only when the build has a collection endpoint;
//! release builds have none, so nothing here shows or runs for them (founder, 2026-12-10).

use super::*;
use crate::telemetry::{DeletionResult, Event, Outcome, UpdateFailureCategory};
use ring::rand::SystemRandom;

const EXPLANATION: &str = "Se você ativar, o LocalCodePilot enviará estatísticas básicas de uso, como versão, sistema operacional e funcionalidades utilizadas. Não enviamos seu código, nomes de projetos, caminhos, comandos, logs, credenciais nem conteúdo dos arquivos. Você pode desativar a qualquer momento.";
const DATA_COLLECTED: &str = "Quando ativado, o app envia eventos de abertura, atualização, falha de atualização e início ou parada de projetos. Cada evento inclui a versão do app, o sistema operacional, o horário e um identificador aleatório desta instalação. O serviço registra também o horário de recebimento.";
const TURNING_OFF: &str = "Desativar interrompe a coleta e descarta os eventos pendentes. Para apagar os dados desta instalação que o serviço já recebeu, use Excluir dados enviados.";
const DELETE_ACTION: &str = "Excluir dados enviados";
const DELETE_CONSEQUENCE: &str = "Excluir os dados enviados por esta instalação? A coleta continuará desativada até você ativá-la novamente. Esta ação não pode ser desfeita.";
const DELETED: &str = "Dados desta instalação excluídos do serviço.";
const DELETE_FAILED: &str =
    "Não foi possível confirmar a exclusão. Seus dados podem continuar no serviço. Tente de novo.";

impl LocalCodePilot {
    pub(super) fn telemetry_settings(&mut self, ui: &mut egui::Ui) {
        if !self.telemetry.available() {
            return;
        }
        ui.add_space(24.0);
        ui.heading("Privacidade");
        ui.add_space(8.0);
        let mut enabled = self.telemetry.enabled();
        let changed =
            components::settings_row(ui, "Compartilhar estatísticas de uso", EXPLANATION, |ui| {
                // The word says the state too, so it never depends on color alone.
                let label = if enabled { "Ativado" } else { "Desativado" };
                ui.checkbox(&mut enabled, label).changed()
            });
        if changed {
            let result = if enabled {
                self.telemetry.enable(&SystemRandom::new())
            } else {
                self.telemetry.disable()
            };
            if let Err(error) = result {
                self.notify(format!("Não foi possível salvar a escolha: {error}"));
            }
        }
        let mut reset = false;
        egui::CollapsingHeader::new("Ver dados coletados")
            .id_salt("telemetry-data")
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Dados coletados nesta instalação")
                        .strong()
                        .size(theme::TEXT_BODY),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(DATA_COLLECTED)
                            .color(theme::MUTED)
                            .size(theme::TEXT_DETAIL),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                match self.telemetry.installation_id() {
                    Some(id) => {
                        ui.label(
                            RichText::new(format!("Identificador da instalação: {id}"))
                                .monospace()
                                .size(theme::TEXT_DETAIL),
                        );
                        ui.horizontal_wrapped(|ui| {
                            let idle = !self.telemetry.deleting();
                            reset = ui
                                .add_enabled(idle, egui::Button::new("Redefinir identificador"))
                                .clicked();
                            if ui
                                .add_enabled(idle, egui::Button::new(DELETE_ACTION))
                                .clicked()
                            {
                                self.confirm_telemetry_deletion = true;
                            }
                            if !idle {
                                ui.spinner();
                            }
                        });
                    }
                    None => {
                        ui.label(
                            RichText::new("Identificador da instalação: ainda não criado")
                                .color(theme::MUTED)
                                .size(theme::TEXT_DETAIL),
                        );
                    }
                }
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(TURNING_OFF)
                            .color(theme::MUTED)
                            .size(theme::TEXT_DETAIL),
                    )
                    .wrap(),
                );
            });
        if reset && let Err(error) = self.telemetry.reset_identifier(&SystemRandom::new()) {
            self.notify(format!(
                "Não foi possível redefinir o identificador: {error}"
            ));
        }
    }

    /// Asks before deleting what this installation sent; the result comes in a notification
    /// (a live region), only after the service answers.
    pub(super) fn show_telemetry_deletion_confirmation(&mut self, root_ui: &mut egui::Ui) {
        if !self.confirm_telemetry_deletion {
            return;
        }
        let choice = components::Confirmation {
            id: "telemetry-deletion",
            title: "Excluir dados enviados?",
            consequence: DELETE_CONSEQUENCE,
            confirm: DELETE_ACTION,
            destructive: true,
        }
        .show(root_ui.ctx(), |_| {});
        match choice {
            Some(components::Choice::Confirm) => {
                self.confirm_telemetry_deletion = false;
                if let Err(error) = self.telemetry.request_deletion() {
                    self.notify(format!("Não foi possível excluir: {error}"));
                }
            }
            Some(components::Choice::Cancel) => self.confirm_telemetry_deletion = false,
            None => {}
        }
    }

    /// Queues a usage event; does nothing unless the person turned the option on.
    pub(super) fn record_usage(&mut self, event: Event) {
        self.telemetry.record(event, &SystemRandom::new());
    }

    /// Once per frame: reports a new update failure (its category only) and lets the queue
    /// send when it is time. Never blocks.
    pub(super) fn poll_telemetry(&mut self) {
        let failure = self
            .update_session
            .install_error
            .as_ref()
            .map(|error| update_failure_category(&error.kind));
        match failure {
            Some(category) if !self.telemetry_update_failure_reported => {
                self.telemetry_update_failure_reported = true;
                self.record_usage(Event::UpdateFailed(category));
            }
            None => self.telemetry_update_failure_reported = false,
            Some(_) => {}
        }
        self.telemetry.tick(Instant::now());
        match self.telemetry.take_deletion_result() {
            Some(DeletionResult::Deleted) => self.notify_important(DELETED),
            Some(DeletionResult::Failed) => self.notify_important(DELETE_FAILED),
            None => {}
        }
        if self.telemetry.deleting() {
            self.repaint
                .request_repaint_after(Duration::from_millis(100));
        }
    }
}

fn update_failure_category(kind: &updates::UpdateFailureKind) -> UpdateFailureCategory {
    match kind {
        updates::UpdateFailureKind::NoConnection => UpdateFailureCategory::NoConnection,
        updates::UpdateFailureKind::InvalidResponse => UpdateFailureCategory::InvalidResponse,
        updates::UpdateFailureKind::Download => UpdateFailureCategory::Download,
        updates::UpdateFailureKind::Verification => UpdateFailureCategory::Verification,
        updates::UpdateFailureKind::Local => UpdateFailureCategory::Local,
        updates::UpdateFailureKind::Installer => UpdateFailureCategory::Installer,
    }
}

pub(super) fn started(outcome: bool) -> Event {
    Event::ProjectStarted(if outcome {
        Outcome::Success
    } else {
        Outcome::Failure
    })
}
