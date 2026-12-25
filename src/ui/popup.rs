//! Application dialogs share header spacing, action order, and keyboard dismissal.
use super::icons::{self, Icon};
use super::*;

const BORDER: Color32 = Color32::from_rgb(216, 225, 236);
pub const RED: Color32 = Color32::from_rgb(193, 52, 50);
const LIGHT: Color32 = Color32::from_rgb(242, 247, 253);
pub struct Popup<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    pub icon: Icon,
    pub width: f32,
    pub danger: bool,
    pub busy: bool,
}
impl<'a> Popup<'a> {
    pub fn new(title: &'a str, subtitle: &'a str, icon: Icon, width: f32) -> Self {
        Self {
            title,
            subtitle,
            icon,
            width,
            danger: false,
            busy: false,
        }
    }
    pub fn show(&self, ctx: &Context, id: Id, draw: impl FnOnce(&mut Ui)) -> bool {
        let mut close = false;
        let frame = Frame::new()
            .fill(Color32::WHITE)
            .corner_radius(11.)
            .inner_margin(Margin::symmetric(22, 18))
            .stroke(Stroke::new(1., BORDER))
            .shadow(epaint::Shadow {
                offset: [0, 10],
                blur: 32,
                spread: 1,
                color: Color32::from_black_alpha(54),
            });
        let response = Modal::new(id)
            .frame(frame)
            .backdrop_color(Color32::from_rgba_unmultiplied(18, 35, 57, 90))
            .show(ctx, |ui| {
                ui.set_width(self.width.min(ctx.screen_rect().width() - 76.));
                ui.spacing_mut().item_spacing = vec2(9., 7.);
                ui.spacing_mut().button_padding = vec2(11., 5.);
                ui.spacing_mut().interact_size.y = 29.;
                ui.visuals_mut().extreme_bg_color = Color32::from_rgb(250, 252, 255);
                ui.visuals_mut().widgets.inactive.bg_stroke =
                    Stroke::new(1., Color32::from_rgb(202, 215, 230));
                ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::WHITE;
                ui.visuals_mut().widgets.inactive.corner_radius = CornerRadius::same(5);
                let (head, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::hover());
                let badge = Rect::from_min_size(head.min, Vec2::splat(42.));
                let paint = ui.painter();
                paint.rect_filled(
                    badge,
                    10.,
                    if self.danger {
                        Color32::from_rgb(255, 238, 236)
                    } else {
                        LIGHT
                    },
                );
                if self.danger {
                    let c = badge.center();
                    paint.circle_stroke(c, 11., Stroke::new(2., RED));
                    paint.line_segment([c - vec2(0., 6.), c + vec2(0., 1.)], Stroke::new(2.3, RED));
                    paint.circle_filled(c + vec2(0., 5.), 1.4, RED);
                } else {
                    icons::draw(paint, badge.center(), 25., self.icon);
                }
                let x = badge.right() + 13.;
                paint.text(
                    pos2(x, head.top() + 10.),
                    Align2::LEFT_CENTER,
                    self.title,
                    FontId::proportional(18.),
                    INK,
                );
                let text = paint.layout(
                    self.subtitle.to_owned(),
                    FontId::proportional(13.),
                    MUTED,
                    f32::INFINITY,
                );
                let clip = Rect::from_min_max(pos2(x, head.top() + 20.), head.max - vec2(36., 0.));
                paint
                    .with_clip_rect(clip)
                    .galley(pos2(x, head.top() + 24.), text, MUTED);
                ui.interact(clip, id.with("context"), Sense::hover())
                    .on_hover_text(self.subtitle);
                if !self.busy {
                    let xrect = Rect::from_center_size(
                        head.right_center() - vec2(13., 0.),
                        Vec2::splat(28.),
                    );
                    let r = ui
                        .interact(xrect, id.with("close"), Sense::click())
                        .on_hover_text("关闭");
                    if r.hovered() {
                        paint.rect_filled(xrect, 5., LIGHT);
                    }
                    let c = xrect.center();
                    for y in [-4.5, 4.5] {
                        paint.line_segment(
                            [c - vec2(4.5, y), c + vec2(4.5, y)],
                            Stroke::new(1.6, MUTED),
                        );
                    }
                    close = r.clicked();
                }
                divider(ui);
                draw(ui);
            });
        !self.busy && (close || (response.should_close() && !response.backdrop_response.clicked()))
    }
}
pub fn divider(ui: &mut Ui) {
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.), Sense::hover());
    ui.painter()
        .hline(line.x_range(), line.center().y, Stroke::new(1., BORDER));
}
pub fn hint(value: &str) -> RichText {
    RichText::new(value).color(Color32::from_rgb(122, 140, 160))
}
pub fn input<'a>(s: &'a mut String, placeholder: &str) -> TextEdit<'a> {
    TextEdit::singleline(s)
        .desired_width(f32::INFINITY)
        .margin(Margin::symmetric(9, 7))
        .hint_text(hint(placeholder))
}
pub fn label(ui: &mut Ui, name: &str) {
    ui.label(RichText::new(name).size(13.).color(MUTED));
}
pub fn note(ui: &mut Ui, text: &str, warn: bool) {
    let (fill, fg) = if warn {
        (
            Color32::from_rgb(255, 244, 233),
            Color32::from_rgb(149, 76, 20),
        )
    } else {
        (LIGHT, MUTED)
    };
    Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(11, 9))
        .corner_radius(5.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(Label::new(RichText::new(text).color(fg).size(13.)).wrap());
        });
}
pub fn feedback(ui: &mut Ui, msg: &str, ok: bool) {
    if !msg.is_empty() {
        ScrollArea::vertical()
            .id_salt("feedback")
            .max_height(52.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.colored_label(if ok { GREEN } else { RED }, msg);
            });
    }
}
pub fn button(ui: &mut Ui, text: &str, fill: Option<Color32>, enabled: bool) -> bool {
    let mut b =
        Button::new(RichText::new(text).color(if fill.is_some() { Color32::WHITE } else { INK }))
            .min_size(vec2(84., 32.));
    if let Some(c) = fill {
        b = b.fill(c).stroke(Stroke::NONE);
    }
    ui.add_enabled(enabled, b).clicked()
}
#[derive(PartialEq, Eq, Default)]
pub enum Choice {
    #[default]
    None,
    Ok,
    Back,
    Cancel,
}
pub fn footer(ui: &mut Ui, action: &str, danger: bool, enabled: bool, back: bool) -> Choice {
    divider(ui);
    let mut answer = Choice::None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if button(ui, action, Some(if danger { RED } else { BLUE }), enabled) {
            answer = Choice::Ok;
        }
        if back && button(ui, "返回编辑", None, true) {
            answer = Choice::Back;
        }
        if button(ui, "取消", None, true) {
            answer = Choice::Cancel;
        }
    });
    answer
}
pub fn confirm(
    ctx: &Context,
    id: &str,
    title: &str,
    subject: &str,
    detail: &str,
    action: &str,
) -> Choice {
    let mut popup = Popup::new(title, subject, Icon::Details, 416.);
    popup.danger = true;
    let mut answer = Choice::None;
    if popup.show(ctx, Id::new(id), |ui| {
        ui.add(Label::new(detail).wrap());
        answer = footer(ui, action, true, true, false);
    }) {
        Choice::Cancel
    } else {
        answer
    }
}
