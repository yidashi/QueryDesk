//! Damage in logical points for the single, preserved WARP back buffer.
use egui::{Rect, Shape, epaint::ClippedShape};

#[derive(Debug, PartialEq)]
pub(super) enum Damage {
    None,
    Region(Rect),
    Full,
}

#[derive(Default)]
pub(super) struct History {
    last: Vec<ClippedShape>,
    scale: Option<f32>,
}

impl History {
    pub fn invalidate(&mut self) {
        self.scale = None;
        self.last.clear();
    }

    pub fn update(
        &mut self,
        shapes: &[ClippedShape],
        scale: f32,
        textures_changed: bool,
    ) -> Damage {
        // Bound the extra display list on very dense grids. Glyph layouts are shared Arcs.
        if shapes.len() > 16_384 {
            self.invalidate();
            return Damage::Full;
        }
        let damage = if textures_changed || self.scale != Some(scale) {
            Damage::Full
        } else {
            diff(&self.last, shapes)
        };
        if damage != Damage::None {
            self.last.clear();
            self.last.extend_from_slice(shapes);
            self.scale = Some(scale);
        }
        damage
    }
}

fn bounds(item: &ClippedShape) -> Rect {
    let bounds = match &item.shape {
        // Rotated text and decorations can exceed the glyph mesh bounds.
        Shape::Text(t) if t.angle != 0. || !t.underline.is_empty() => item.clip_rect,
        _ => item.shape.visual_bounding_rect(),
    };
    bounds.expand(3.).intersect(item.clip_rect)
}

fn diff(before: &[ClippedShape], after: &[ClippedShape]) -> Damage {
    let start = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    if start == before.len() && start == after.len() {
        return Damage::None;
    }
    let (a, b) = (&before[start..], &after[start..]);
    let mut rect = Rect::NOTHING;
    if a.len() == b.len() {
        for (old, new) in a.iter().zip(b) {
            if old != new {
                rect = rect.union(bounds(old)).union(bounds(new));
            }
        }
    } else {
        // Trim the unchanged suffix after an insertion/deletion (e.g. a tooltip).
        let end = a
            .iter()
            .rev()
            .zip(b.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        for item in a[..a.len() - end].iter().chain(&b[..b.len() - end]) {
            rect = rect.union(bounds(item));
        }
    }
    if rect.is_positive() && rect.is_finite() {
        Damage::Region(rect)
    } else {
        Damage::Full
    }
}
