//! The app's frame: the update check, banner and confirmation, the sidebar and top bar,
//! notifications and the Settings page.

use super::*;

impl LocalCodePilot {
    pub(super) fn poll_update_check(&mut self) {
        let now = unix_timestamp();
        if let Some(outcome) = self
            .update_session
            .poll_check(now, self.workspace_state.update_remind_after)
        {
            self.workspace_state.last_update_check = now;
            self.workspace_state.cached_update = outcome.cached_update;
            self.workspace_dirty = true;
        }
    }

    /// "Atualizar agora": with projects running, ask first (CA-5); otherwise download.
    pub(super) fn request_update_install(&mut self, update: &UpdateInfo, ctx: egui::Context) {
        let active = self.managed.active_runs();
        self.update_session.request_install(update, &active, ctx);
    }

    pub(super) fn launch_update(
        &mut self,
        prepared: &updates::PreparedUpdate,
        ctx: &egui::Context,
    ) {
        self.persist_workspace_state(true);
        match updates::launch_prepared_update(prepared) {
            Ok(()) => self
                .update_session
                .launched(updates::test_close_delay(), ctx),
            Err(error) => self.update_session.launch_failed(error),
        }
    }

    pub(super) fn poll_update_install(&mut self, ctx: &egui::Context) {
        let active = self.managed.active_runs();
        if let Some(prepared) = self.update_session.poll_install(&active, ctx) {
            self.launch_update(&prepared, ctx);
        }
    }

    pub(super) fn show_update_banner(&mut self, ui: &mut egui::Ui) {
        let Some(update) = self.update_session.available.clone() else {
            return;
        };
        let automatic_update = updates::automatic_update_available(&update);
        let refused = self.update_session.refused_for_safety();
        let installing = self.update_session.in_progress();
        let progress = self.update_session.progress();
        let mut remind_later = false;
        let mut start_install = false;
        Frame::new()
            .fill(theme::PRIMARY.gamma_multiply(0.12))
            .stroke(Stroke::new(1.0, theme::PRIMARY.gamma_multiply(0.65)))
            .corner_radius(10)
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Nova versão do LocalCodePilot disponível")
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.label(
                            RichText::new(update_versions_line(&update.version))
                                .color(theme::MUTED)
                                .size(10.0),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(updates::summary_line(&update)).size(11.0),
                            )
                            .wrap(),
                        );
                        if !automatic_update {
                            ui.label(
                                RichText::new(updates::manual_download_note(&update))
                                    .color(theme::MUTED)
                                    .size(10.0),
                            );
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(!installing, egui::Button::new("Lembrar depois"))
                            .clicked()
                        {
                            remind_later = true;
                        }
                        if automatic_update {
                            // Depois de uma recusa por segurança, "Atualizar agora" seria só
                            // tentar de novo o mesmo arquivo: a ação passa a ser a página oficial.
                            if !refused
                                && ui
                                    .add_enabled(
                                        !installing,
                                        egui::Button::new("Atualizar agora")
                                            .fill(theme::PRIMARY_FILL),
                                    )
                                    .clicked()
                            {
                                start_install = true;
                            }
                        } else if ui
                            .add(egui::Button::new("Baixar atualização").fill(theme::PRIMARY_FILL))
                            .clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(
                                updates::manual_download_url(&update),
                            ));
                        }
                        if ui.link("Ver novidades").clicked() {
                            ui.ctx()
                                .open_url(egui::OpenUrl::new_tab(&update.release_url));
                        }
                    });
                });
                if installing {
                    ui.add_space(8.0);
                    update_progress_ui::show(ui, &progress);
                }
                if let Some(error) = &self.update_session.install_error {
                    ui.add_space(8.0);
                    if update_failure_panel(ui, error, Some(&update.release_url), "banner") {
                        start_install = true;
                    }
                }
            });
        ui.add_space(14.0);
        if start_install {
            self.request_update_install(&update, ui.ctx().clone());
        }
        if remind_later {
            self.workspace_state.update_remind_after =
                unix_timestamp().saturating_add(updates::CHECK_INTERVAL_SECONDS);
            self.update_session.available = None;
            self.workspace_dirty = true;
            self.notify("O lembrete de atualização voltará amanhã");
        }
    }

    pub(super) fn show_notification(&mut self, root_ui: &mut egui::Ui) {
        let Some(notification) = &self.notification else {
            return;
        };
        let elapsed = notification.created_at.elapsed();
        if elapsed >= notification.duration {
            self.notification = None;
            return;
        }

        let fade_start = notification.duration.saturating_sub(NOTIFICATION_FADE);
        let opacity = if elapsed < fade_start {
            1.0
        } else {
            let fade_elapsed = elapsed - fade_start;
            1.0 - fade_elapsed.as_secs_f32() / NOTIFICATION_FADE.as_secs_f32()
        };
        let message = notification.message.clone();
        let root_ui_width = root_ui.ctx().content_rect().width();
        root_ui
            .ctx()
            .request_repaint_after(Duration::from_millis(50));

        egui::Area::new(egui::Id::unique("notification"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-24.0, -24.0])
            .show(root_ui, |ui| {
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(
                        26,
                        29,
                        38,
                        (220.0 * opacity) as u8,
                    ))
                    .stroke(Stroke::new(1.0, theme::BORDER.gamma_multiply(opacity)))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        // Long messages (an update result, for example) wrap inside the
                        // window instead of growing past its left edge.
                        let width = NOTIFICATION_MAX_WIDTH
                            .min(root_ui_width - 48.0 - 28.0)
                            .max(160.0);
                        ui.set_max_width(width);
                        notification_line(ui, &message, opacity);
                    });
            });
    }

    /// When the keyboard moves the focus to a widget out of view (Tab, zoom), the page
    /// scrolls to it, so the focus is always seen (T039.04, CA-10). A click focuses what is
    /// already visible, so nothing moves.
    pub(super) fn reveal_focus(&mut self, ui: &egui::Ui) {
        let focused = ui.ctx().memory(|memory| memory.focused());
        if focused == self.last_focus {
            return;
        }
        self.last_focus = focused;
        if let Some(rect) = focused
            .and_then(|id| ui.ctx().read_response(id))
            .map(|response| response.rect)
            .filter(|rect| !ui.clip_rect().contains_rect(*rect))
        {
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
    }

    pub(super) fn sidebar(&mut self, root_ui: &mut egui::Ui) {
        self.sidebar_narrow = root_ui.available_width() < SIDEBAR_FOLD_WIDTH;
        let collapsed = self.workspace_state.sidebar_collapsed || self.sidebar_narrow;
        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(if collapsed { 68.0 } else { 248.0 })
            .frame(
                Frame::new()
                    .fill(theme::SIDEBAR)
                    .inner_margin(Margin::same(14))
                    .stroke(Stroke::new(1.0_f32, theme::BORDER)),
            )
            .show(root_ui, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if !collapsed {
                        ui.add(
                            egui::Image::new(&self.logo_texture)
                                .fit_to_exact_size(egui::vec2(36.0, 36.0))
                                .alt_text("Logo do LocalCodePilot"),
                        );
                        ui.label(RichText::new("LocalCodePilot").strong().size(14.0));
                    }
                    // In a narrow window the sidebar stays folded: no toggle to offer.
                    let narrow = self.sidebar_narrow;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if narrow {
                            return;
                        }
                        let (icon, name) = if collapsed {
                            (CARET_DOUBLE_RIGHT, "Expandir menu")
                        } else {
                            (CARET_DOUBLE_LEFT, "Recolher menu")
                        };
                        let toggle = ui
                            .add(
                                egui::Button::new(
                                    RichText::new(icon).color(theme::MUTED).size(16.0),
                                )
                                .frame(false)
                                .min_size(egui::vec2(36.0, 36.0)),
                            )
                            .on_hover_text(name);
                        toggle.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
                        });
                        if toggle.clicked() {
                            self.workspace_state.sidebar_collapsed = !collapsed;
                            self.workspace_dirty = true;
                        }
                    });
                });
                ui.add_space(18.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        nav_group(ui, collapsed, "Trabalho");
                        self.nav_button(
                            ui,
                            Page::Projects,
                            FOLDER_OPEN,
                            "Projetos",
                            Some(self.projects.len()),
                        );
                        self.nav_button(
                            ui,
                            Page::Environment,
                            egui_phosphor::regular::DESKTOP,
                            "Ambiente",
                            None,
                        );
                        ui.add_space(14.0);
                        nav_group(ui, collapsed, "Aplicativo");
                        self.nav_button(ui, Page::Help, BOOK_OPEN, "Ajuda", None);
                        self.nav_button(ui, Page::Settings, GEAR, "Configurações", None);
                    });
            });
    }

    /// One page in the sidebar: a real button, so it takes keyboard focus, activates with
    /// Enter and tells assistive technologies its name and whether it is the current page.
    pub(super) fn nav_button(
        &mut self,
        ui: &mut egui::Ui,
        page: Page,
        icon: &str,
        label: &str,
        projects: Option<usize>,
    ) {
        let collapsed = self.workspace_state.sidebar_collapsed || self.sidebar_narrow;
        // A project's page belongs to Projetos.
        let selected = if page == Page::Projects {
            matches!(self.page, Page::Projects | Page::Project)
        } else {
            self.page == page
        };
        let color = if selected {
            Color32::WHITE
        } else {
            theme::MUTED
        };
        let name = nav_name(label, projects);
        let size = egui::vec2(ui.available_width(), 38.0);
        let mut button = if collapsed {
            egui::Button::selectable(selected, RichText::new(icon).color(color).size(18.0))
        } else {
            egui::Button::selectable(
                selected,
                RichText::new(format!("{icon}   {label}"))
                    .color(color)
                    .size(13.0),
            )
            .right_text(
                RichText::new(projects.map(|count| count.to_string()).unwrap_or_default())
                    .color(theme::MUTED)
                    .size(11.0),
            )
        }
        .min_size(size)
        .corner_radius(8);
        if selected {
            button = button.fill(theme::PRIMARY.gamma_multiply(0.13));
        }
        let mut response = ui.add(button);
        // The visible text starts with an icon glyph; give assistive technologies plain words.
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &name));
        if collapsed {
            if let Some(count) = projects {
                ui.painter().text(
                    // Bottom right, inside the button: at the top corner the number touched the border
                    // of the selected item (T052).
                    response.rect.right_bottom() + egui::vec2(-6.0, -4.0),
                    egui::Align2::RIGHT_BOTTOM,
                    count.to_string(),
                    egui::FontId::proportional(10.0),
                    theme::MUTED,
                );
            }
            response = response.on_hover_text(&name);
        }
        if response.clicked() {
            self.page = page;
        }
    }

    pub(super) fn topbar(&mut self, root_ui: &mut egui::Ui) {
        egui::Panel::top("topbar")
            .exact_size(52.0)
            .frame(
                Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(Margin::symmetric(26, 9))
                    .stroke(Stroke::new(1.0_f32, theme::BORDER)),
            )
            .show(root_ui, |ui| {
                // No page name here: every page already starts with its title (T052).
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        Frame::new()
                            .fill(Color32::from_rgb(38, 53, 82))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 81, 123)))
                            .corner_radius(9)
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.label(RichText::new(&self.user_initials).strong().size(10.0));
                            })
                            .response
                            .on_hover_text(&self.username);
                    });
                });
            });
    }

    /// CA-5: updating closes the app and ends the processes it manages. Containers started
    /// by Compose run detached and keep running, so the text speaks only of processes.
    pub(super) fn show_update_confirmation(&mut self, root_ui: &mut egui::Ui) {
        if self.update_session.confirmation.is_none() {
            return;
        }
        let runs: Vec<(String, &'static str)> = self
            .managed
            .processes
            .iter()
            .filter(|process| {
                matches!(
                    process.state,
                    ProcessState::Starting | ProcessState::Running
                )
            })
            .map(|process| {
                let label = if process.name.is_empty() || process.name == process.project_name {
                    process.project_name.clone()
                } else {
                    format!("{} · {}", process.project_name, process.name)
                };
                let state = if process.state == ProcessState::Starting {
                    "Iniciando"
                } else {
                    "Rodando"
                };
                (label, state)
            })
            .collect();
        let focus = std::mem::take(&mut self.update_session.confirmation_focus);
        let mut later = false;
        let mut confirm = false;
        egui::Window::new("update-confirmation")
            .id(egui::Id::unique("update-confirmation"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(480.0)
            .show(root_ui, |ui| {
                ui.label(RichText::new("Há projetos em execução.").strong().size(15.0));
                ui.add_space(6.0);
                ui.label(
                    "Para instalar a atualização, o LocalCodePilot precisará fechar e encerrar os processos que gerencia. Salve seu trabalho antes de continuar.",
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(140.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (label, state) in &runs {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(label).strong().size(12.0));
                                ui.label(RichText::new(*state).color(theme::MUTED).size(11.0));
                            });
                        }
                    });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let not_now = ui.button("Agora não");
                    if focus {
                        not_now.request_focus();
                    }
                    if not_now.clicked() {
                        later = true;
                    }
                    if ui
                        .add(
                            egui::Button::new("Atualizar e encerrar processos")
                                .fill(Color32::from_rgb(235, 87, 87).gamma_multiply(0.22)),
                        )
                        .clicked()
                    {
                        confirm = true;
                    }
                });
            });
        let escape = root_ui.input(|input| input.key_pressed(egui::Key::Escape));
        if confirm {
            let active = self.managed.active_runs();
            match self.update_session.confirmation.take() {
                Some(UpdateConfirmation::BeforeDownload(update)) => {
                    self.update_session.confirmed_runs = active;
                    self.update_session
                        .start_install(&update, root_ui.ctx().clone());
                }
                Some(UpdateConfirmation::BeforeRestart(prepared)) => {
                    self.update_session.confirmed_runs = active;
                    self.launch_update(&prepared, &root_ui.ctx().clone());
                }
                None => {}
            }
        } else if later || escape {
            // "Agora não": nothing is downloaded or installed; the app and its processes
            // keep running. A file already prepared is discarded.
            self.update_session.decline();
        }
    }

    pub(super) fn settings_page(&mut self, ui: &mut egui::Ui) {
        // A title and a sentence, like the other pages (T052).
        ui.label(
            RichText::new("Configurações")
                .strong()
                .size(theme::TEXT_PAGE),
        );
        ui.label(
            RichText::new("Ajuste atualizações, logs e preferências do aplicativo.")
                .color(theme::MUTED)
                .size(theme::TEXT_BODY),
        );
        ui.add_space(16.0);
        self.config_recovery_section(ui);
        let available_update = self.update_session.available.clone();
        let automatic_update = available_update
            .as_ref()
            .is_some_and(updates::automatic_update_available);
        let mut start_install = false;
        let mut retry_check = false;
        let mut open_news = None;
        let refused = self.update_session.refused_for_safety();
        let updating = self.update_session.in_progress();
        let progress = self.update_session.progress();
        ui.heading("Atualizações");
        ui.add_space(12.0);
        Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // The installed version and what it does on the left, the actions on the
                // right (T037.05).
                let explanation = "A consulta automática acontece uma vez por dia ao abrir o app. Você pode verificar agora a qualquer momento.";
                let version = format!("LocalCodePilot {}", updates::current_version());
                components::settings_row(ui, &version, explanation, |ui| {
                    if ui.add_enabled(self.update_session.check.is_none() && !updating, egui::Button::new("Verificar se há atualizações")).clicked() {
                        retry_check = true;
                    }
                    // The news of this version, again (T035).
                    let news = ui.button("Ver novidades");
                    if news.clicked() {
                        open_news = Some(news.id);
                    }
                    if automatic_update
                        && !refused
                        && ui
                            .add_enabled(
                                !updating,
                                egui::Button::new("Atualizar agora")
                                    .fill(theme::PRIMARY_FILL),
                            )
                            .clicked()
                    {
                        start_install = true;
                    }
                    if let Some(update) = &available_update
                        && !automatic_update
                        && ui
                            .add(
                                egui::Button::new("Baixar atualização")
                                    .fill(theme::PRIMARY_FILL),
                            )
                            .clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(
                            updates::manual_download_url(update),
                        ));
                    }
                });
                if let Some(update) = &available_update {
                    if !automatic_update {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(updates::manual_download_note(update))
                                .color(theme::MUTED)
                                .size(11.0),
                        );
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(update_versions_line(&update.version))
                            .color(theme::MUTED)
                            .size(11.0),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(updates::summary_line(update)).size(11.0))
                            .wrap(),
                    );
                }
                ui.add_space(6.0);
                if self.update_session.check.is_some() {
                    ui.horizontal(|ui| { ui.spinner(); ui.label("Verificando atualizações..."); });
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                } else if let Some(result) = &self.update_session.check_result {
                    match result {
                        Ok(message) => {
                            ui.label(RichText::new(message).color(theme::SUCCESS).size(11.0));
                        }
                        Err(failure) => {
                            if update_failure_panel(ui, failure, None, "check") {
                                retry_check = true;
                            }
                        }
                    }
                }
                if updating {
                    update_progress_ui::show(ui, &progress);
                } else if let Some(error) = &self.update_session.install_error {
                    let release_url = available_update.as_ref().map(|update| update.release_url.as_str());
                    if update_failure_panel(ui, error, release_url, "settings") {
                        start_install = true;
                    }
                }
                if self.workspace_state.last_update_check > 0 {
                    ui.label(RichText::new(format!("Última consulta concluída: {}", relative_time(self.workspace_state.last_update_check))).color(theme::MUTED).size(10.0));
                }
            });
        if let Some(origin) = open_news {
            self.open_whats_new(Some(origin));
        }
        if retry_check && self.update_session.check.is_none() && !updating {
            self.update_session.manual_check = true;
            self.workspace_state.update_remind_after = 0;
            self.workspace_dirty = true;
            self.update_session.check_result = None;
            self.update_session.check = Some(updates::spawn_update_check(ui.ctx().clone()));
        }
        if start_install && let Some(update) = available_update {
            self.request_update_install(&update, ui.ctx().clone());
        }
        self.telemetry_settings(ui);
        // The languages moved to Ambiente (T037.05).
        ui.add_space(24.0);
        ui.heading("Logs e histórico");
        ui.add_space(12.0);
        // In a card, like Atualizações (T052).
        let clear = Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                components::settings_row(
                    ui,
                    "Logs salvos",
                    "Remove os logs de serviços e de preparação salvos neste computador. Não interrompe projetos em execução.",
                    |ui| ui.button("Limpar histórico").clicked(),
                )
            })
            .inner;
        if clear {
            self.confirm_clear_history = true;
        }
        ui.add_space(12.0);
        ui.label(
            RichText::new("Histórico de preparação")
                .strong()
                .size(theme::TEXT_BODY),
        );
        ui.add_space(4.0);
        if self.workspace_state.preparations.is_empty() {
            ui.label(
                RichText::new("Nenhuma preparação foi executada nesta máquina.")
                    .color(theme::MUTED),
            );
        } else {
            for preparation in self.workspace_state.preparations.iter().take(10) {
                let project_name = preparation
                    .project_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Projeto");
                let status_color = match preparation.status.as_str() {
                    "concluído" => theme::SUCCESS,
                    "falhou" => Color32::from_rgb(255, 112, 112),
                    _ => theme::PRIMARY,
                };
                Frame::new()
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(project_name).strong());
                            ui.label(
                                RichText::new(&preparation.status)
                                    .color(status_color)
                                    .size(10.0),
                            );
                        });
                        ui.label(
                            RichText::new(format!(
                                "{} etapa(s) · {} linha(s) de log",
                                preparation.steps.len(),
                                preparation.logs.len()
                            ))
                            .color(theme::MUTED)
                            .size(10.0),
                        );
                        egui::CollapsingHeader::new("Etapas e logs")
                            .id_salt((
                                &preparation.project_path,
                                preparation.updated_at,
                                &preparation.status,
                            ))
                            .show(ui, |ui| {
                                for (index, step) in preparation.steps.iter().enumerate() {
                                    ui.label(
                                        RichText::new(format!("{}. {step}", index + 1))
                                            .monospace()
                                            .size(9.0),
                                    );
                                }
                                if !preparation.logs.is_empty() {
                                    ui.separator();
                                    for line in &preparation.logs {
                                        ui.label(
                                            RichText::new(line)
                                                .color(theme::MUTED)
                                                .monospace()
                                                .size(9.0),
                                        );
                                    }
                                }
                            });
                    });
                ui.add_space(6.0);
            }
        }
    }
}

/// The words of a notification. Screen readers announce each new one (T027 CA-11), such as
/// "Cancelando o preparo…" and its result (T056, CA-7).
fn notification_line(ui: &mut egui::Ui, message: &str, opacity: f32) {
    ui.horizontal_top(|ui| {
        ui.label(
            RichText::new(CIRCLE)
                .color(theme::SUCCESS.gamma_multiply(opacity))
                .size(8.0),
        );
        let label = ui.add(
            egui::Label::new(
                RichText::new(message)
                    .color(theme::TEXT.gamma_multiply(opacity))
                    .size(11.0),
            )
            .wrap(),
        );
        notice::mark_live(ui, label.id);
    });
}

#[cfg(test)]
mod notification_tests {
    use super::*;

    /// The texts of the polite live regions after two frames.
    fn live_texts(message: &str) -> Vec<String> {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut live = vec![];
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                notification_line(ui, message, 1.0);
            });
            output.textures_delta.clear();
            if let Some(update) = output.platform_output.accesskit_update {
                let nodes = update
                    .nodes
                    .iter()
                    .cloned()
                    .collect::<std::collections::HashMap<_, _>>();
                let text = |node: &egui::accesskit::Node| {
                    node.label()
                        .or(node.value())
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            node.children()
                                .iter()
                                .filter_map(|child| nodes.get(child))
                                .filter_map(|child| child.value().or(child.label()))
                                .collect::<String>()
                        })
                };
                live = update
                    .nodes
                    .iter()
                    .filter(|(_, node)| node.live() == Some(egui::accesskit::Live::Polite))
                    .map(|(_, node)| text(node))
                    .collect();
            }
        }
        live
    }

    #[test]
    fn the_cancellation_and_its_result_are_announced() {
        // T056, CA-7: each notification is a polite live region with its words.
        for message in [
            super::database_ui::CANCELLING,
            super::database_ui::PREPARATION_CANCELLED,
            super::database_ui::CANCEL_INCOMPLETE,
        ] {
            let live = live_texts(message);
            assert!(
                live.iter().any(|text| text == message),
                "{message}: {live:?}"
            );
        }
    }
}
