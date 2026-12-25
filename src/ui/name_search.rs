use super::*;

/// Keep the edit and clear action inside a fixed width so other controls stay put.
pub(crate) fn name_search(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    focus: bool,
) -> bool {
    ui.allocate_ui_with_layout(
        vec2(width, 29.),
        Layout::left_to_right(Align::Center),
        |ui| {
            let show_clear = !text.is_empty();
            let id = ui.make_persistent_id(hint);
            if focus {
                ui.memory_mut(|m| m.request_focus(id));
            }
            let r = ui.add(
                TextEdit::singleline(text)
                    .id(id)
                    .hint_text(popup::hint(hint))
                    .margin(Margin {
                        left: 27,
                        right: 7,
                        top: 6,
                        bottom: 6,
                    })
                    .desired_width((width - 34. - if show_clear { 53. } else { 0. }).max(36.)),
            );
            let c = r.rect.left_center() - vec2(15., 1.);
            let stroke = Stroke::new(1.45, if r.has_focus() { BLUE } else { MUTED });
            ui.painter().circle_stroke(c, 4.6, stroke);
            ui.painter()
                .line_segment([c + vec2(3.4, 3.4), c + vec2(7., 7.)], stroke);
            let clear = show_clear && ui.button("清除").clicked();
            if clear || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape))) {
                text.clear();
                return true;
            }
            r.changed()
        },
    )
    .inner
}

pub(crate) fn name_matches(name: &str, needle: &str) -> bool {
    needle.is_empty() || name.to_lowercase().contains(needle)
}
