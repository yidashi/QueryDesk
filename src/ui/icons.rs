use super::*;
#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Database(Engine),
    Connect,
    Group,
    Table,
    View,
    Query,
    Objects,
    Refresh,
    Details,
}
pub(crate) fn draw(p: &Painter, c: Pos2, size: f32, icon: Icon) {
    use Icon::*;
    let k = size / 24.;
    let at = |x: f32, y: f32| c + vec2(x - 12., y - 12.) * k;
    let rect = |x, y, w, h, color| {
        p.rect_filled(Rect::from_min_size(at(x, y), vec2(w, h) * k), 2. * k, color);
    };
    let stroke = |a, b, color, width| {
        p.line_segment([a, b], Stroke::new(k * width, color));
    };
    let white = Color32::WHITE;
    let rgb = Color32::from_rgb;
    let teal = rgb(19, 151, 150);
    let violet = rgb(119, 90, 196);
    let azure = rgb(47, 134, 217);
    match icon {
        Database(_) | Connect => {
            let color = match icon {
                Database(Engine::SqlServer) => rgb(211, 77, 65),
                Database(Engine::PostgreSql) => rgb(51, 103, 145),
                Database(Engine::Sqlite) => rgb(105, 108, 183),
                Database(Engine::MariaDb) => rgb(194, 126, 44),
                Database(_) => rgb(21, 143, 162),
                _ => azure,
            };
            for y in [15., 9., 3.] {
                rect(3., y, 17., 5., color);
                p.add(Shape::ellipse_filled(
                    at(11.5, y + 4.),
                    vec2(8.5, 3.) * k,
                    color,
                ));
                p.add(Shape::ellipse_filled(
                    at(11.5, y - 0.4),
                    vec2(8.5, 3.) * k,
                    white,
                ));
                p.add(Shape::ellipse_filled(
                    at(11.5, y),
                    vec2(8.5, 2.6) * k,
                    if y == 3. {
                        color.gamma_multiply(0.83)
                    } else {
                        color
                    },
                ));
            }
            if matches!(icon, Connect) {
                p.circle(
                    at(18.5, 18.),
                    6. * k,
                    rgb(27, 167, 105),
                    Stroke::new(k * 1.2, white),
                );
                stroke(at(15., 18.), at(22., 18.), white, 1.7);
                stroke(at(18.5, 14.5), at(18.5, 21.5), white, 1.7);
            }
        }
        Group => {
            rect(1., 3., 10., 6., rgb(212, 141, 36));
            rect(1., 6., 21., 15., rgb(212, 141, 36));
            rect(2., 8., 20., 11., white);
            rect(1., 9., 22., 12., rgb(246, 182, 65));
            stroke(at(9., 15.), at(15., 15.), white, 2.);
            stroke(at(12., 12.), at(12., 18.), white, 2.);
        }
        Table | View => {
            let color = if matches!(icon, View) { violet } else { azure };
            rect(1., 2., 22., 20., color);
            rect(2.5, 7., 19., 13.5, white);
            for x in [8.5, 15.5] {
                stroke(at(x, 7.), at(x, 21.), color, 1.2);
            }
            for y in [11.5, 16.] {
                stroke(at(2., y), at(22., y), color, 1.2);
            }
            if matches!(icon, View) {
                p.add(Shape::ellipse_filled(at(16., 17.), vec2(9., 6.) * k, white));
                p.add(Shape::ellipse_stroke(
                    at(16., 17.),
                    vec2(8., 5.) * k,
                    Stroke::new(1.6 * k, violet),
                ));
                p.circle_filled(at(16., 17.), 3. * k, violet);
            }
        }
        Query => {
            rect(3., 1., 17., 22., azure);
            rect(4.5, 2.5, 14., 19., white);
            for (y, x) in [(6., 16.), (10., 14.), (14., 10.)] {
                stroke(at(7., y), at(x, y), azure, 1.6);
            }
            p.add(Shape::convex_polygon(
                vec![at(13., 11.), at(24., 17.), at(13., 23.)],
                rgb(24, 165, 101),
                Stroke::new(k, white),
            ));
        }
        Objects => {
            for x in [2., 13.] {
                for y in [2., 13.] {
                    rect(x, y, 9., 9., if x == y { azure } else { rgb(99, 164, 222) });
                }
            }
        }
        Details => {
            rect(0., 4., 22., 19., white);
            rect(1., 5., 20., 17., rgb(88, 113, 157));
            rect(2.5, 9., 17., 11.5, white);
            rect(12., 10., 6.5, 9.5, rgb(119, 168, 218));
        }
        Refresh => {
            for flip in [1., -1.] {
                let path = (0..20)
                    .map(|i| {
                        let a = 0.14 + i as f32 * 0.132;
                        c + vec2(a.cos(), a.sin()) * flip * 8.7 * k
                    })
                    .collect();
                p.add(Shape::line(path, Stroke::new(k * 2.3, teal)));
                p.add(Shape::convex_polygon(
                    vec![
                        c + vec2(-9., 1.) * flip * k,
                        c + vec2(-9., 8.) * flip * k,
                        c + vec2(-2., 3.) * flip * k,
                    ],
                    teal,
                    Stroke::NONE,
                ));
            }
        }
    }
}
pub(crate) fn tool(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    active: bool,
    enabled: bool,
) -> egui::Response {
    let (r, res) = ui.allocate_exact_size(
        vec2(70., 56.),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let mut paint = ui.painter().clone();
    if !enabled {
        paint.set_opacity(0.43);
    }
    if active || enabled && res.hovered() {
        paint.rect_filled(
            r,
            4.,
            if active {
                Color32::from_rgb(222, 237, 253)
            } else {
                Color32::from_rgb(233, 239, 247)
            },
        );
    }
    let p = r.center_top();
    draw(&paint, p + vec2(0., 16.), 24., icon);
    paint.text(
        p + vec2(0., 41.),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.5),
        if active { BLUE } else { INK },
    );
    if active {
        paint.rect_filled(
            Rect::from_center_size(r.center_bottom(), vec2(48., 2.)),
            1.,
            BLUE,
        );
    }
    res
}
