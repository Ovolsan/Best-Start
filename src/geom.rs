//! Геометрия без Windows: прямоугольники, список программ в несколько столбцов, части плитки.
//! Отдельно, чтобы проверять тестами на любой системе.

use crate::config::{Flow, Item, LabelPos};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Rect {
    pub fn xywh(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { l: x, t: y, r: x + w, b: y + h }
    }
    pub fn w(&self) -> f32 {
        self.r - self.l
    }
    pub fn h(&self) -> f32 {
        self.b - self.t
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect { l: self.l + d, t: self.t + d, r: self.r - d, b: self.b - d }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect { l: self.l + dx, t: self.t + dy, r: self.r + dx, b: self.b + dy }
    }
}

/// Раскладка списка программ в прямоугольнике.
pub struct ListGeo {
    pub rect: Rect,
    pub cols: usize,
    pub col_w: f32,
    pub row_h: f32,
    /// Строк в столбце (для газетного порядка) или всего строк (для построчного).
    pub rows: usize,
    pub flow: Flow,
    pub scroll: f32,
    pub n: usize,
}

const GAP: f32 = 8.0;

impl ListGeo {
    pub fn new(rect: Rect, n: usize, col_w: f32, row_h: f32, flow: Flow, scroll: f32) -> ListGeo {
        let cols = (((rect.w() + GAP) / (col_w.max(60.0) + GAP)).floor() as usize).max(1);
        let col_w = (rect.w() - GAP * (cols - 1) as f32) / cols as f32;
        let rows = n.div_ceil(cols).max(1);
        let mut g = ListGeo { rect, cols, col_w, row_h: row_h.max(16.0), rows, flow, scroll: 0.0, n };
        g.scroll = scroll.clamp(0.0, g.max_scroll());
        g
    }

    pub fn content_h(&self) -> f32 {
        self.rows as f32 * self.row_h
    }

    pub fn max_scroll(&self) -> f32 {
        (self.content_h() - self.rect.h()).max(0.0)
    }

    fn cell(&self, i: usize) -> (usize, usize) {
        match self.flow {
            Flow::Columns => (i / self.rows, i % self.rows),
            Flow::Rows => (i % self.cols, i / self.cols),
        }
    }

    pub fn entry_rect(&self, i: usize) -> Rect {
        let (c, r) = self.cell(i);
        Rect::xywh(self.rect.l + c as f32 * (self.col_w + GAP), self.rect.t + r as f32 * self.row_h - self.scroll, self.col_w, self.row_h)
    }

    pub fn entry_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.rect.contains(x, y) {
            return None;
        }
        let c = ((x - self.rect.l) / (self.col_w + GAP)).floor() as usize;
        if c >= self.cols || x - self.rect.l - c as f32 * (self.col_w + GAP) > self.col_w {
            return None;
        }
        let r = ((y - self.rect.t + self.scroll) / self.row_h).floor() as usize;
        let i = match self.flow {
            Flow::Columns => {
                if r >= self.rows {
                    return None;
                }
                c * self.rows + r
            }
            Flow::Rows => r * self.cols + c,
        };
        (i < self.n).then_some(i)
    }
}

/// Части плитки: где значок и где подпись.
pub fn parts(it: &Item, label_size: f32, has_label: bool) -> (Rect, Option<Rect>) {
    let r = Rect::xywh(it.x, it.y, it.w, it.h);
    let pad = 4.0;
    let line = label_size * 1.35;
    let pos = if has_label { it.label_pos } else { LabelPos::Hidden };
    let (icon, label) = match pos {
        LabelPos::Hidden => (r.inset(pad), None),
        LabelPos::Inside => (r, Some(Rect { t: r.b - line - pad * 2.0, ..r })),
        LabelPos::Below | LabelPos::Above => {
            let lines = if r.h() - 2.0 * line - pad * 3.0 >= r.h() * 0.42 && r.w() < 140.0 { 2.0 } else { 1.0 };
            let lh = line * lines;
            if pos == LabelPos::Below {
                (Rect { b: r.b - lh - pad, ..r.inset(pad) }, Some(Rect { l: r.l + 2.0, r: r.r - 2.0, t: r.b - lh - pad, b: r.b - pad / 2.0 }))
            } else {
                (Rect { t: r.t + lh + pad, ..r.inset(pad) }, Some(Rect { l: r.l + 2.0, r: r.r - 2.0, t: r.t + pad / 2.0, b: r.t + lh + pad }))
            }
        }
        LabelPos::Right | LabelPos::Left => {
            let side = r.h().min(r.w() * 0.5);
            if pos == LabelPos::Right {
                (Rect::xywh(r.l, r.t, side, r.h()).inset(pad), Some(Rect { l: r.l + side + 2.0, r: r.r - pad, ..r }))
            } else {
                (Rect::xywh(r.r - side, r.t, side, r.h()).inset(pad), Some(Rect { l: r.l + pad, r: r.r - side - 2.0, ..r }))
            }
        }
    };
    (icon, label.map(|l| l.offset(it.label_dx, it.label_dy)))
}

/// Квадрат значка внутри области значка.
pub fn icon_square(area: Rect, scale: f32) -> Rect {
    let side = (area.w().min(area.h()) * 0.78 * scale).max(4.0);
    let (cx, cy) = ((area.l + area.r) / 2.0, (area.t + area.b) / 2.0);
    Rect::xywh(cx - side / 2.0, cy - side / 2.0, side, side)
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Kind;

    #[test]
    fn newspaper_columns() {
        let g = ListGeo::new(Rect::xywh(0.0, 0.0, 430.0, 100.0), 10, 200.0, 20.0, Flow::Columns, 0.0);
        assert_eq!(g.cols, 2);
        assert_eq!(g.rows, 5);
        assert_eq!(g.entry_at(5.0, 5.0), Some(0));
        assert_eq!(g.entry_at(5.0, 85.0), Some(4));
        assert_eq!(g.entry_at(300.0, 5.0), Some(5));
        assert_eq!(g.max_scroll(), 0.0);
    }

    #[test]
    fn rows_flow_scrolls() {
        let g = ListGeo::new(Rect::xywh(0.0, 0.0, 430.0, 40.0), 10, 200.0, 20.0, Flow::Rows, 1000.0);
        assert_eq!(g.max_scroll(), 60.0);
        assert_eq!(g.scroll, 60.0);
        assert_eq!(g.entry_at(300.0, 5.0), Some(7));
    }

    #[test]
    fn label_parts() {
        let mut it = Item::new(Kind::Text, 0.0, 0.0, 80.0, 80.0);
        let (icon, label) = parts(&it, 12.0, true);
        assert!(label.unwrap().t >= icon.b - 0.1);
        it.label_pos = LabelPos::Right;
        it.w = 200.0;
        it.h = 40.0;
        let (icon, label) = parts(&it, 12.0, true);
        assert!(label.unwrap().l >= icon.r);
        it.label_dx = 5.0;
        let (_, moved) = parts(&it, 12.0, true);
        assert_eq!(moved.unwrap().l, label.unwrap().l + 5.0);
    }
}
