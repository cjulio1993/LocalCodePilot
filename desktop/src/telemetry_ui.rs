//! Settings > Privacidade: the opt-in usage statistics (T043), and the few places of the app
//! that report an event. The section exists only when the build has a collection endpoint;
//! release builds have none, so nothing here shows or runs for them (founder, 2026-12-10).

use super::*;
use crate::telemetry::{Event, Outcome, UpdateFailureCategory};
use ring::rand::SystemRandom;

const EXPLANATION: &str = "Ajude a melhorar o LocalCodePilot compartilhando estatísticas básicas de uso, como versão, sistema operacional e funcionalidades utilizadas. Não coletamos seu código, projetos, credenciais ou conteúdo dos arquivos.";
const DATA_COLLECTED: &str = "Quando ativado, o app registra eventos de abertura, atualização e uso de funções selecionadas, com versão do app, sistema operacional e horário. Não inclui nomes de projetos, caminhos, comandos, logs ou conteúdo dos arquivos.";
const TURNING_OFF: &str = "Desativar interrompe a coleta e descarta os eventos pendentes. A exclusão de dados já enviados será uma ação separada quando o serviço de coleta estiver disponível.";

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
                        reset = ui.button("Redefinir identificador").clicked();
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
