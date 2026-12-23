//! Shared pieces of the screens (T036): the states of a page (loading, empty, error) and the
//! confirmation of an action that changes data. Each one keeps the same hierarchy (title,
//! explanation, one action), the text sizes of `theme`, and names for screen readers.

use super::*;

/// The frame of a page state: a surface with the same margin on every page.
fn state_frame<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .fill(theme::SURFACE)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(12)
        .inner_margin(Margin::same(24))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        })
        .inner
}

/// Something is on its way: a spinner, what is happening and why it takes a moment.
pub(super) fn loading_state(ui: &mut egui::Ui, title: &str, explanation: &str) {
    state_frame(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(title).strong().size(theme::TEXT_HEADING));
        });
        ui.label(
            RichText::new(explanation)
                .color(theme::MUTED)
                .size(theme::TEXT_BODY),
        );
    });
}

/// Nothing to show yet: why, and the one action that changes it. Returns whether the action
/// was clicked.
pub(super) fn empty_state(
    ui: &mut egui::Ui,
    title: &str,
    explanation: &str,
    action: Option<&str>,
) -> bool {
    state_frame(ui, |ui| {
        ui.label(RichText::new(title).strong().size(theme::TEXT_HEADING));
        ui.label(RichText::new(explanation).size(theme::TEXT_BODY));
        action.is_some_and(|label| {
            ui.add_space(10.0);
            primary_button(ui, label).clicked()
        })
    })
}

/// Something failed: what, the known cause in plain words, and the action that may solve it.
/// Returns whether the action was clicked.
pub(super) fn error_state(ui: &mut egui::Ui, title: &str, cause: &str, action: &str) -> bool {
    state_frame(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(egui_phosphor::regular::WARNING_CIRCLE)
                    .color(theme::WARNING)
                    .size(theme::TEXT_HEADING),
            );
            ui.label(RichText::new(title).strong().size(theme::TEXT_HEADING));
        });
        ui.add(egui::Label::new(RichText::new(cause).size(theme::TEXT_BODY)).wrap());
        ui.add_space(10.0);
        primary_button(ui, action).clicked()
    })
}

/// A row of Configurações (T037.05): the title and a short explanation on the left, the
/// controls on the right. Returns what the controls return.
pub(super) fn settings_row<R>(
    ui: &mut egui::Ui,
    title: &str,
    explanation: &str,
    controls: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.horizontal(|ui| {
        let text_width = (ui.available_width() * 0.55).max(220.0);
        ui.allocate_ui_with_layout(
            egui::vec2(text_width, 0.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_max_width(text_width);
                ui.label(RichText::new(title).strong().size(theme::TEXT_BODY));
                ui.add(
                    egui::Label::new(
                        RichText::new(explanation)
                            .color(theme::MUTED)
                            .size(theme::TEXT_DETAIL),
                    )
                    .wrap(),
                );
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), controls)
            .inner
    })
    .inner
}

/// The line of a section with nothing in it ("Nenhum projeto rodando agora.").
pub(super) fn empty_hint(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .color(theme::MUTED)
            .size(theme::TEXT_BODY),
    );
}

/// A search field that looks like one before it has the focus (alpha.2): a magnifying glass,
/// a border with 3:1 contrast and, with the focus, the blue border. The list filters as you
/// type; Esc clears the text. `focus` moves the keyboard focus here (Ctrl+F).
pub(super) fn search_field(
    ui: &mut egui::Ui,
    id_salt: &str,
    text: &mut String,
    hint: &str,
    width: f32,
    focus: bool,
) -> egui::Response {
    let id = ui.make_persistent_id(("search-field", id_salt));
    if focus {
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    let focused = ui.memory(|memory| memory.has_focus(id));
    let stroke = if focused {
        Stroke::new(1.0, theme::PRIMARY)
    } else {
        Stroke::new(1.0, theme::FIELD_BORDER)
    };
    Frame::new()
        .fill(theme::SURFACE)
        .stroke(stroke)
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // Painted, not a label: a screen reader would read the glyph.
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    egui_phosphor::regular::MAGNIFYING_GLASS,
                    egui::FontId::proportional(15.0),
                    theme::MUTED,
                );
                let response = ui.add(
                    egui::TextEdit::singleline(text)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .hint_text(hint)
                        .desired_width((width - 42.0).max(80.0)),
                );
                // The text edit gives up the focus on Esc; the text goes with it.
                if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    text.clear();
                }
                name_search_field(&response, hint, text);
                response
            })
            .inner
        })
        .inner
}

/// Ctrl+F (Cmd+F on the Mac), taken only when no dialog is open.
pub(super) fn find_shortcut(ui: &egui::Ui) -> bool {
    ui.memory(|memory| memory.top_modal_layer().is_none())
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
}

fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    announced(
        ui.add(
            egui::Button::new(RichText::new(label).color(Color32::WHITE).strong())
                .fill(theme::PRIMARY_FILL)
                .min_size(egui::vec2(180.0, 34.0)),
        ),
        egui::Role::Button,
        label,
    )
}

/// The confirmation of an action that changes data or processes: the title, what it reaches
/// (drawn by the caller), its consequence, "Cancelar" and a label that names the action. The
/// rest of the app takes no input while it is open; the focus starts on "Cancelar", Tab stays
/// inside, and Esc cancels.
pub(super) struct Confirmation<'a> {
    pub id: &'a str,
    pub title: &'a str,
    /// What happens after confirming, shown last, in the warning color.
    pub consequence: &'a str,
    pub confirm: &'a str,
    /// The action removes or replaces data: the confirm button is red.
    pub destructive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Confirm,
    Cancel,
}

impl Confirmation<'_> {
    /// Shows the confirmation; `scope` draws what the action reaches (folders, volumes).
    /// Returns the person's choice in the frame it is made.
    pub(super) fn show(
        &self,
        ctx: &egui::Context,
        scope: impl FnOnce(&mut egui::Ui),
    ) -> Option<Choice> {
        let mut choice = None;
        let focus_key = egui::Id::unique(("confirmation-focus", self.id));
        let modal = egui::Modal::new(egui::Id::unique(("confirmation", self.id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(240.0, 520.0));
            ui.label(RichText::new(self.title).strong().size(theme::TEXT_TITLE));
            ui.add_space(6.0);
            scope(ui);
            ui.add(
                egui::Label::new(
                    RichText::new(self.consequence)
                        .color(theme::WARNING)
                        .size(theme::TEXT_BODY),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancelar");
                if !ui.data(|data| data.get_temp::<bool>(focus_key).unwrap_or(false)) {
                    cancel.request_focus();
                    ui.data_mut(|data| data.insert_temp(focus_key, true));
                }
                if cancel.clicked() {
                    choice = Some(Choice::Cancel);
                }
                let fill = if self.destructive {
                    theme::DANGER.gamma_multiply(0.22)
                } else {
                    theme::PRIMARY_FILL
                };
                if ui.add(egui::Button::new(self.confirm).fill(fill)).clicked() {
                    choice = Some(Choice::Confirm);
                }
            });
        });
        announced(modal.response.clone(), egui::Role::Dialog, self.title);
        if choice.is_none() && modal.should_close() {
            choice = Some(Choice::Cancel);
        }
        if choice.is_some() {
            ctx.data_mut(|data| data.remove::<bool>(focus_key));
        }
        choice
    }
}

/// A wrapping row whose height is a button's, so a sentence and the buttons after it share
/// one centre line (T051: an empty list's sentence next to "Mostrar todos").
pub(super) fn button_row<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.scope(|ui| {
        let height =
            ui.spacing().button_padding.y * 2.0 + ui.text_style_height(&egui::TextStyle::Button);
        ui.spacing_mut().interact_size.y = ui.spacing().interact_size.y.max(height);
        ui.horizontal_wrapped(add_contents).inner
    })
    .inner
}

/// A confirmation or a plan opens in the middle of the app and stays there, like the other
/// confirmations (#234).
pub(super) fn centered_dialog(window: egui::Window<'_>) -> egui::Window<'_> {
    window.anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
}

/// A terminal or a log opens in the middle of the app at `size`, never larger than the app,
/// and the person can still move it (#234).
pub(super) fn opens_centered<'a>(
    window: egui::Window<'a>,
    ctx: &egui::Context,
    size: egui::Vec2,
) -> egui::Window<'a> {
    let area = ctx.content_rect();
    // A log that fills the space it is given would otherwise grow past the bottom edge and
    // hide the window's buttons.
    window
        .default_rect(centered_rect(area, size))
        .max_size(area.size() - egui::vec2(24.0, 48.0))
}

/// `size` in the middle of `area`, with room left for the title bar and the edges.
fn centered_rect(area: egui::Rect, size: egui::Vec2) -> egui::Rect {
    let size = size
        .min(area.size() - egui::vec2(48.0, 96.0))
        .max(egui::vec2(240.0, 160.0));
    egui::Rect::from_center_size(area.center(), size)
}

#[cfg(test)]
mod window_position_tests {
    use super::*;

    fn rect_of(
        place: impl Fn(egui::Window<'static>, &egui::Context) -> egui::Window<'static>,
    ) -> egui::Rect {
        let ctx = egui::Context::default();
        let mut rect = egui::Rect::NOTHING;
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let window = place(egui::Window::new("Iniciar este projeto?"), ui.ctx())
                        .default_width(400.0);
                    if let Some(shown) = window.show(ui.ctx(), |ui| {
                        ui.label("conteúdo");
                    }) {
                        rect = shown.response.rect;
                    }
                },
            );
            output.textures_delta.clear();
        }
        rect
    }

    #[test]
    fn confirmations_and_terminals_open_in_the_middle_of_the_app() {
        // A confirmation keeps its middle on the middle of the app, whatever its height.
        let confirmation = rect_of(|window, _| centered_dialog(window)).center();
        assert!(
            (confirmation.x - 500.0).abs() < 2.0 && (confirmation.y - 400.0).abs() < 2.0,
            "{confirmation:?}"
        );
        // A terminal starts as a 400×300 rectangle in the middle of the 1000×800 app.
        let terminal = rect_of(|window, ctx| {
            opens_centered(window, ctx, egui::vec2(400.0, 300.0)).resizable(true)
        });
        assert!(
            (terminal.min - egui::pos2(300.0, 250.0)).length() < 2.0,
            "{terminal:?}"
        );
    }

    #[test]
    fn a_terminal_never_opens_larger_than_a_small_app() {
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0));
        let rect = centered_rect(area, egui::vec2(860.0, 560.0));
        assert!(area.contains_rect(rect), "{rect:?}");
        assert_eq!(rect.center(), area.center());
    }
}
