use super::*;
use crate::ui::icons::{Icon, draw};

enum Choice {
    Objects,
    Activate(usize),
    Close(usize),
}

impl Tabs {
    /// Returns true when the user chose or closed a tab.
    pub fn bar(&mut self, ui: &mut Ui, objects: &mut bool, enabled: bool) -> bool {
        let home = *objects || self.is_empty();
        let mut choice = None;
        if command(ui, enabled, Key::Tab) && !self.is_empty() {
            choice = Some(if home {
                Choice::Activate(0)
            } else if self.current + 1 == self.tabs.len() {
                Choice::Objects
            } else {
                Choice::Activate(self.current + 1)
            });
        }
        if !home && command(ui, enabled, Key::W) {
            choice = Some(Choice::Close(self.current));
        }

        // Only document tabs scroll. The object list is always one click away.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            let (r, _) = tab_button(ui, Icon::Objects, "对象", home, false);
            if r.on_hover_text("返回对象列表    F8").clicked() {
                choice = Some(Choice::Objects);
            }
            ScrollArea::horizontal().id_salt("tabs").show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, tab) in self.tabs.iter().enumerate() {
                        ui.push_id(tab.id, |ui| {
                            let active = !home && i == self.current;
                            let icon = if tab.table.as_ref().is_some_and(|t| t.view) {
                                Icon::View
                            } else if tab.table.is_some() || tab.design.is_some() {
                                Icon::Table
                            } else {
                                Icon::Query
                            };
                            let title = tab.title();
                            let label = format!(
                                "{}{}",
                                if tab.dirty { "* " } else { "" },
                                short(&title, 24)
                            );
                            let (r, close) = tab_button(ui, icon, &label, active, true);
                            let r = r.on_hover_text(format!("{}\n{}", title, tab.target()));
                            if active && self.reveal {
                                ui.scroll_to_rect(r.rect.expand2(vec2(26., 0.)), None);
                            }
                            if close || r.middle_clicked() {
                                choice = Some(Choice::Close(i));
                            } else if r.clicked() {
                                choice = Some(Choice::Activate(i));
                            }
                        });
                    }
                });
            });
        });
        ui.separator();
        self.reveal = false;
        if !enabled {
            return false;
        }
        match choice {
            Some(Choice::Objects) => *objects = true,
            Some(Choice::Activate(i)) => {
                *objects = false;
                self.activate(i);
            }
            Some(Choice::Close(i)) => {
                if self.tabs[i].dirty || self.tabs[i].waiting.is_some() {
                    *objects = false;
                    self.activate(i);
                    self.tabs[i].dialog = Some(Dialog::Close);
                } else {
                    self.close(i);
                    if self.is_empty() {
                        *objects = true;
                    }
                }
            }
            None => return false,
        }
        true
    }
}

fn tab_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    active: bool,
    closable: bool,
) -> (egui::Response, bool) {
    let fg = if active {
        BLUE
    } else {
        Color32::from_rgb(57, 77, 100)
    };
    let text = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(14.), fg);
    let close_width = if closable { 24. } else { 0. };
    let width = (text.size().x + 44. + close_width).max(84.);
    let (id, rect) = ui.allocate_space(vec2(width, 32.));
    let mut body = rect;
    body.max.x -= close_width;
    let r = ui.interact(body, id, Sense::click());
    let p = ui.painter();
    if active || r.hovered() {
        p.rect_filled(
            rect,
            3.,
            if active {
                Color32::from_rgb(226, 240, 255)
            } else {
                Color32::from_rgb(241, 246, 252)
            },
        );
    }
    if active {
        p.hline(rect.x_range(), rect.bottom() - 1., Stroke::new(2., BLUE));
    }
    p.vline(
        rect.right(),
        rect.y_range().shrink(7.),
        Stroke::new(1., Color32::from_rgb(215, 224, 235)),
    );
    draw(p, rect.left_center() + vec2(18., 0.), 17., icon);
    p.galley(
        rect.left_center() + vec2(32., -text.size().y * 0.5),
        text,
        fg,
    );
    let mut close = false;
    if closable {
        let center = rect.right_center() - vec2(14., 0.);
        let x = ui
            .interact(
                Rect::from_center_size(center, Vec2::splat(20.)),
                id.with("close"),
                Sense::click(),
            )
            .on_hover_text("关闭    Ctrl+W");
        if x.hovered() {
            p.circle_filled(center, 9., Color32::from_black_alpha(18));
        }
        for dy in [-4., 4.] {
            let v = vec2(4., dy);
            p.line_segment([center - v, center + v], Stroke::new(1.4, MUTED));
        }
        close = x.clicked() || x.middle_clicked();
    }
    (r, close)
}
