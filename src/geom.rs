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
    /// Сколько столбцов видно сразу.
    pub cols: usize,
    pub col_w: f32,
    pub row_h: f32,
    /// По столбцам: строк в столбце (сколько влезает по высоте). По строкам: всего строк.
    pub rows: usize,
    /// По столбцам: всего столбцов (видимые и за краем).
    pub total_cols: usize,
    pub flow: Flow,
    /// Сдвиг прокрутки: по столбцам — вбок, по строкам — вниз.
    pub scroll: f32,
    pub n: usize,
}

pub const GAP: f32 = 8.0;

impl ListGeo {
    pub fn new(rect: Rect, n: usize, col_w: f32, row_h: f32, flow: Flow, scroll: f32) -> ListGeo {
        let cols = (((rect.w() + GAP) / (col_w.max(60.0) + GAP)).floor() as usize).max(1);
        let col_w = (rect.w() - GAP * (cols - 1) as f32) / cols as f32;
        let row_h = row_h.max(16.0);
        let (rows, total_cols) = match flow {
            // Столбцы заполняются по видимой высоте: A, B, C, D в первом, дальше E во втором и так далее.
            Flow::Columns => {
                let rows = ((rect.h() / row_h).floor() as usize).max(1);
                (rows, n.div_ceil(rows).max(1))
            }
            Flow::Rows => (n.div_ceil(cols).max(1), cols),
        };
        let mut g = ListGeo { rect, cols, col_w, row_h, rows, total_cols, flow, scroll: 0.0, n };
        g.scroll = scroll.clamp(0.0, g.max_scroll());
        g
    }

    /// Прокрутка вбок (по столбцам) или вниз (по строкам).
    pub fn horizontal(&self) -> bool {
        self.flow == Flow::Columns
    }

    /// Длина содержимого вдоль прокрутки.
    pub fn content(&self) -> f32 {
        if self.horizontal() { self.total_cols as f32 * (self.col_w + GAP) - GAP } else { self.rows as f32 * self.row_h }
    }

    pub fn view(&self) -> f32 {
        if self.horizontal() { self.rect.w() } else { self.rect.h() }
    }

    pub fn max_scroll(&self) -> f32 {
        (self.content() - self.view()).max(0.0)
    }

    /// Шаг прокрутки на одно деление колеса: столбец или три строки.
    pub fn step(&self) -> f32 {
        if self.horizontal() { self.col_w + GAP } else { self.row_h * 3.0 }
    }

    fn cell(&self, i: usize) -> (usize, usize) {
        match self.flow {
            Flow::Columns => (i / self.rows, i % self.rows),
            Flow::Rows => (i % self.cols, i / self.cols),
        }
    }

    pub fn entry_rect(&self, i: usize) -> Rect {
        let (c, r) = self.cell(i);
        let (sx, sy) = if self.horizontal() { (self.scroll, 0.0) } else { (0.0, self.scroll) };
        Rect::xywh(self.rect.l + c as f32 * (self.col_w + GAP) - sx, self.rect.t + r as f32 * self.row_h - sy, self.col_w, self.row_h)
    }

    /// Прокрутка, при которой строка `i` видна с начала (для перехода к букве).
    pub fn scroll_to(&self, i: usize) -> f32 {
        let (c, r) = self.cell(i);
        let v = if self.horizontal() { c as f32 * (self.col_w + GAP) } else { r as f32 * self.row_h };
        v.clamp(0.0, self.max_scroll())
    }

    pub fn entry_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.rect.contains(x, y) {
            return None;
        }
        let (sx, sy) = if self.horizontal() { (self.scroll, 0.0) } else { (0.0, self.scroll) };
        let fx = x - self.rect.l + sx;
        let c = (fx / (self.col_w + GAP)).floor() as usize;
        if fx - c as f32 * (self.col_w + GAP) > self.col_w {
            return None;
        }
        let r = ((y - self.rect.t + sy) / self.row_h).floor() as usize;
        let i = match self.flow {
            Flow::Columns => {
                if r >= self.rows {
                    return None;
                }
                c * self.rows + r
            }
            Flow::Rows => {
                if c >= self.cols {
                    return None;
                }
                r * self.cols + c
            }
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
            // Подпись — одна строка: всё остальное место над ней (или под ней) — значку.
            let lh = line;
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

/// Какую часть свободного места занимает значок.
pub const ICON_FILL: f32 = 0.94;

/// Квадрат значка внутри области значка.
pub fn icon_square(area: Rect, scale: f32) -> Rect {
    let side = (area.w().min(area.h()) * ICON_FILL * scale).max(4.0);
    let (cx, cy) = ((area.l + area.r) / 2.0, (area.t + area.b) / 2.0);
    Rect::xywh(cx - side / 2.0, cy - side / 2.0, side, side)
}

// --- Ярлыки упираются друг в друга ------------------------------------------------------

const EPS: f32 = 0.01;

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.l < b.r - EPS && b.l < a.r - EPS && a.t < b.b - EPS && b.t < a.b - EPS
}

/// Насколько можно сдвинуть по одной оси, не заехав на препятствия.
fn sweep(moving: &[Rect], others: &[&Rect], d: f32, horizontal: bool) -> f32 {
    let mut d = d;
    for m in moving {
        for o in others {
            let (along, across) = if horizontal { ((m.l, m.r, o.l, o.r), (m.t, m.b, o.t, o.b)) } else { ((m.t, m.b, o.t, o.b), (m.l, m.r, o.l, o.r)) };
            // Только то, что стоит на пути (перекрывается поперёк).
            if !(across.0 < across.3 - EPS && across.2 < across.1 - EPS) {
                continue;
            }
            let (ml, mr, ol, or) = along;
            if d > 0.0 && ol >= mr - EPS {
                d = d.min(ol - mr);
            } else if d < 0.0 && or <= ml + EPS {
                d = d.max(or - ml);
            }
        }
    }
    d
}

/// Сдвиг набора прямоугольников на (`dx`, `dy`) так, чтобы они не заезжали на `others`, а упирались в них.
/// Если место, куда тянут, свободно целиком — туда можно и «перепрыгнуть». То, что уже пересекалось
/// в начале (старые раскладки), не мешает.
pub fn slide(moving: &[Rect], others: &[Rect], dx: f32, dy: f32) -> (f32, f32) {
    let obstacles: Vec<&Rect> = others.iter().filter(|o| !moving.iter().any(|m| overlap(m, o))).collect();
    let free = |dx: f32, dy: f32| moving.iter().all(|m| obstacles.iter().all(|o| !overlap(&m.offset(dx, dy), o)));
    if free(dx, dy) {
        return (dx, dy);
    }
    let shifted = |dx: f32, dy: f32| moving.iter().map(|m| m.offset(dx, dy)).collect::<Vec<_>>();
    // Сначала вбок, потом вверх-вниз, и наоборот: берём то, что ближе к желаемому.
    let ax = sweep(moving, &obstacles, dx, true);
    let ay = sweep(&shifted(ax, 0.0), &obstacles, dy, false);
    let by = sweep(moving, &obstacles, dy, false);
    let bx = sweep(&shifted(0.0, by), &obstacles, dx, true);
    let dist = |x: f32, y: f32| (x - dx).powi(2) + (y - dy).powi(2);
    if dist(ax, ay) <= dist(bx, by) { (ax, ay) } else { (bx, by) }
}

/// Новый размер `r` (левый верхний угол на месте), который не наезжает на `others`.
pub fn slide_size(r: Rect, others: &[Rect], w: f32, h: f32) -> (f32, f32) {
    let obstacles: Vec<&Rect> = others.iter().filter(|o| !overlap(&r, o)).collect();
    let want = Rect::xywh(r.l, r.t, w, h);
    if obstacles.iter().all(|o| !overlap(&want, o)) {
        return (w, h);
    }
    // Правый край — до ближайшего справа, потом нижний — до ближайшего снизу (и наоборот).
    let edge = |rect: Rect, d: f32, horizontal: bool| -> f32 {
        // Растёт только правый (нижний) край: двигаем полоску толщиной 0 на месте этого края.
        let strip = if horizontal { Rect { l: rect.r, ..rect } } else { Rect { t: rect.b, ..rect } };
        sweep(&[strip], &obstacles, d, horizontal)
    };
    let a_w = r.w() + edge(r, w - r.w(), true);
    let a_h = r.h() + edge(Rect::xywh(r.l, r.t, a_w, r.h()), h - r.h(), false);
    let b_h = r.h() + edge(r, h - r.h(), false);
    let b_w = r.w() + edge(Rect::xywh(r.l, r.t, r.w(), b_h), w - r.w(), true);
    let dist = |x: f32, y: f32| (x - w).powi(2) + (y - h).powi(2);
    if dist(a_w, a_h) <= dist(b_w, b_h) { (a_w, a_h) } else { (b_w, b_h) }
}

// --- Прокрутка по инерции ----------------------------------------------------------------

/// Быстрый свайп листает дальше, медленный — чуть-чуть: скорость в конце движения
/// продолжается и плавно гаснет.
#[derive(Default, Clone, Debug)]
pub struct Fling {
    pts: Vec<(f64, f32)>,
    /// Скорость прокрутки, точек в миллисекунду.
    pub v: f32,
}

/// За сколько мс скорость гаснет в e раз: весь путь по инерции = скорость × TAU.
pub const FLING_TAU: f32 = 325.0;

impl Fling {
    /// Новая точка движения: время (мс) и положение прокрутки.
    pub fn track(&mut self, t: f64, pos: f32) {
        self.v = 0.0;
        self.pts.push((t, pos));
        // Нужны только последние 100 мс.
        while self.pts.len() > 2 && t - self.pts[0].0 > 100.0 {
            self.pts.remove(0);
        }
    }

    pub fn stop(&mut self) {
        self.pts.clear();
        self.v = 0.0;
    }

    /// Палец подняли: скорость по последним 100 мс. Если перед этим палец стоял — инерции нет.
    pub fn release(&mut self, t: f64) -> f32 {
        let v = match (self.pts.first(), self.pts.last()) {
            (Some(a), Some(b)) if b.0 - a.0 >= 8.0 && t - b.0 < 60.0 => (b.1 - a.1) / (b.0 - a.0) as f32,
            _ => 0.0,
        };
        self.pts.clear();
        self.v = if v.abs() < 0.15 { 0.0 } else { v.clamp(-8.0, 8.0) };
        self.v
    }

    pub fn active(&self) -> bool {
        self.v.abs() > 0.02
    }

    /// Следующий кадр через `dt` мс: на сколько сдвинуть прокрутку.
    pub fn step(&mut self, dt: f32) -> f32 {
        let k = (-dt / FLING_TAU).exp();
        // Путь за кадр — интеграл скорости, которая гаснет по экспоненте.
        let d = self.v * FLING_TAU * (1.0 - k);
        self.v *= k;
        if !self.active() {
            self.v = 0.0;
        }
        d
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Kind;

    #[test]
    fn columns_follow_visible_height() {
        // Видно 2 столбца по 5 строк: 0..4 в первом, 5..9 во втором, 10..11 — за правым краем.
        let g = ListGeo::new(Rect::xywh(0.0, 0.0, 430.0, 100.0), 12, 200.0, 20.0, Flow::Columns, 0.0);
        assert_eq!((g.cols, g.rows, g.total_cols), (2, 5, 3));
        assert_eq!(g.entry_at(5.0, 5.0), Some(0));
        assert_eq!(g.entry_at(5.0, 85.0), Some(4));
        assert_eq!(g.entry_at(300.0, 5.0), Some(5));
        assert!(g.horizontal());
        assert!((g.max_scroll() - (3.0 * 219.0 - 8.0 - 430.0)).abs() < 0.01);
        let g = ListGeo::new(Rect::xywh(0.0, 0.0, 430.0, 100.0), 12, 200.0, 20.0, Flow::Columns, 1000.0);
        assert_eq!(g.entry_at(425.0, 5.0), Some(10));
        assert_eq!(g.scroll_to(10), g.max_scroll());
    }

    #[test]
    fn rows_flow_scrolls() {
        let g = ListGeo::new(Rect::xywh(0.0, 0.0, 430.0, 40.0), 10, 200.0, 20.0, Flow::Rows, 1000.0);
        assert_eq!(g.max_scroll(), 60.0);
        assert_eq!(g.scroll, 60.0);
        assert_eq!(g.entry_at(300.0, 5.0), Some(7));
    }


    #[test]
    fn tiles_stop_at_each_other() {
        let a = Rect::xywh(0.0, 0.0, 80.0, 80.0);
        let b = Rect::xywh(100.0, 0.0, 80.0, 80.0);
        // Вправо на 50 — упирается: зазор 20.
        assert_eq!(slide(&[a], &[b], 50.0, 0.0), (20.0, 0.0));
        // Наискось: вбок упирается, вниз едет.
        assert_eq!(slide(&[a], &[b], 50.0, 30.0), (20.0, 30.0));
        // Далеко за препятствие на свободное место — перепрыгивает.
        assert_eq!(slide(&[a], &[b], 200.0, 0.0), (200.0, 0.0));
        // Ниже препятствия — свободно.
        assert_eq!(slide(&[a], &[b], 50.0, 90.0), (50.0, 90.0));
        // Уже пересекались — не мешает.
        let c = Rect::xywh(40.0, 0.0, 80.0, 80.0);
        assert_eq!(slide(&[a], &[c], 10.0, 0.0), (10.0, 0.0));
        // Растягивание упирается в соседа справа.
        assert_eq!(slide_size(a, &[b], 150.0, 80.0), (100.0, 80.0));
        assert_eq!(slide_size(a, &[b], 90.0, 120.0), (90.0, 120.0));
    }

    #[test]
    fn fling_depends_on_speed() {
        let run = |speed: f32| {
            let mut f = Fling::default();
            for k in 0..10 {
                f.track(k as f64 * 10.0, k as f32 * 10.0 * speed);
            }
            f.release(95.0);
            let mut total = 0.0;
            for _ in 0..500 {
                total += f.step(16.0);
            }
            total
        };
        let slow = run(0.1);
        let fast = run(2.0);
        assert_eq!(slow, 0.0);
        assert!(fast > 500.0 && fast < 700.0, "{fast}");
        assert!(run(1.0) < fast);
        // Палец остановился перед отпусканием — инерции нет.
        let mut f = Fling::default();
        f.track(0.0, 0.0);
        f.track(20.0, 50.0);
        assert_eq!(f.release(200.0), 0.0);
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
