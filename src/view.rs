//! Геометрия и рисование меню: плитки, подписи, список программ, режим правки, поле ввода.

use crate::app::{App, Drag, ListSrc, Press};
use crate::config::{Fit, Flow, Item, Kind, LabelPos, Style, Sys, parse_color};
use crate::field::Field;
pub use crate::geom::{ListGeo, parts, icon_square};
use crate::gfx::{Align, Color, Painter, Rect, Text};
use crate::shell;

/// Строка списка программ.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Entry {
    Header(char),
    App(usize),
    Sys(Sys),
}

pub fn rgba(s: &str, fallback: Color) -> Color {
    parse_color(s).unwrap_or(fallback)
}

/// Пиксели под значок: округляем вверх до 8, чтобы одинаковые размеры брались из кэша.
fn px_bucket(dip: f32, scale: f32) -> u32 {
    (((dip * scale) / 8.0).ceil() as u32 * 8).clamp(16, 256)
}

impl App {
    pub(crate) fn color(&self, s: &str, fallback: Color) -> Color {
        rgba(s, fallback)
    }

    pub(crate) fn th(&self) -> Theme {
        let t = &self.layout.theme;
        Theme {
            bg: rgba(&t.bg, [0.07, 0.07, 0.08, 1.0]),
            panel: rgba(&t.panel, [0.09, 0.1, 0.11, 1.0]),
            line: rgba(&t.line, [0.17, 0.18, 0.2, 1.0]),
            text: rgba(&t.text, [0.9, 0.9, 0.91, 1.0]),
            muted: rgba(&t.muted, [0.6, 0.61, 0.64, 1.0]),
            accent: rgba(&t.accent, [0.35, 0.66, 1.0, 1.0]),
            hover: rgba(&t.hover, [0.16, 0.17, 0.19, 1.0]),
            active: rgba(&t.active, [0.17, 0.23, 0.32, 1.0]),
            field: rgba(&t.field, [0.09, 0.09, 0.1, 1.0]),
        }
    }

    pub(crate) fn label_size(&self, it: &Item) -> f32 {
        if it.label_size > 0.0 { it.label_size } else { self.layout.settings.label_size }
    }

    /// Подпись объекта: своя или имя по умолчанию.
    pub(crate) fn label_of(&self, it: &Item) -> String {
        if !it.label.is_empty() {
            return it.label.clone();
        }
        match &it.kind {
            Kind::Shortcut { target, .. } => self.name_cached(target),
            Kind::Folder { path, .. } => self.name_cached(path),
            Kind::System { action } => action.name().to_string(),
            Kind::Search => crate::lang::tr("Поиск").into(),
            Kind::Group { .. } => crate::lang::tr("Группа").into(),
            Kind::Text => crate::lang::tr("Надпись").into(),
            Kind::Apps { .. } => String::new(),
        }
    }

    fn name_cached(&self, target: &str) -> String {
        if let Some(n) = self.names.borrow().get(target) {
            return n.clone();
        }
        let n = shell::name_of(target);
        self.names.borrow_mut().insert(target.to_string(), n.clone());
        n
    }

    pub(crate) fn has_label(&self, it: &Item) -> bool {
        !matches!(it.kind, Kind::Apps { .. } | Kind::Search | Kind::Group { .. }) && it.label_pos != LabelPos::Hidden
    }

    // --- Список программ -------------------------------------------------------------------

    /// Строки списка: все программы с буквами или результаты поиска.
    pub(crate) fn entries(&self, letters: bool) -> Vec<Entry> {
        if self.search.trim().is_empty() {
            let mut out = Vec::with_capacity(self.apps.len() + 32);
            let mut last: Option<char> = None;
            for (i, a) in self.apps.iter().enumerate() {
                if letters {
                    let c = a.name.chars().next().map(|c| if c.is_alphabetic() { c.to_uppercase().next().unwrap_or(c) } else { '#' }).unwrap_or('#');
                    if last != Some(c) {
                        out.push(Entry::Header(c));
                        last = Some(c);
                    }
                }
                out.push(Entry::App(i));
            }
            return out;
        }
        self.results()
    }

    /// Результаты поиска: сначала имена, которые начинаются с набранного, потом слова, потом просто совпадения.
    pub(crate) fn results(&self) -> Vec<Entry> {
        let q = self.search.trim().to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let score = |name: &str| -> Option<u32> {
            let n = name.to_lowercase();
            if !words.iter().all(|w| n.contains(w)) {
                return None;
            }
            Some(if n.starts_with(&q) {
                0
            } else if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(words[0])) {
                1
            } else {
                2
            })
        };
        let mut found: Vec<(u32, u32, Entry, String)> = Vec::new();
        for (i, a) in self.apps.iter().enumerate() {
            if let Some(s) = score(&a.name) {
                let uses = if self.layout.settings.rank_by_use { self.state.launches.get(&a.target).copied().unwrap_or(0) } else { 0 };
                found.push((s, u32::MAX - uses, Entry::App(i), a.key.clone()));
            }
        }
        for s in Sys::ALL {
            if matches!(s, Sys::AllApps) {
                continue;
            }
            if let Some(sc) = score(s.name()) {
                found.push((sc, u32::MAX, Entry::Sys(s), s.name().to_lowercase()));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then_with(|| shell::natural_cmp(&a.3, &b.3)));
        found.into_iter().map(|f| f.2).collect()
    }

    /// Строка поиска: поле на раскладке или, если его нет, всплывающая сверху, пока что-то набрано.
    pub(crate) fn search_rect(&self) -> Option<Rect> {
        if let Some(it) = self.items().iter().find(|i| matches!(i.kind, Kind::Search)) {
            return Some(Rect::xywh(it.x, it.y, it.w, it.h));
        }
        (!self.search.is_empty() && !self.edit).then(|| Rect { l: 16.0, t: 12.0, r: self.layout.settings.width - 16.0, b: 48.0 })
    }

    /// Строка поиска не стоит на раскладке — рисуется поверх.
    pub(crate) fn floating_search(&self) -> bool {
        !self.edit && !self.search.is_empty() && !self.items().iter().any(|i| matches!(i.kind, Kind::Search))
    }

    /// Прямоугольник поверх меню: все программы (на всё поле) или результаты поиска, когда на поле нет списка.
    pub(crate) fn overlay_rect(&self) -> Option<Rect> {
        let searching = !self.search.trim().is_empty();
        let has_list = self.items().iter().any(|i| matches!(i.kind, Kind::Apps { .. }));
        if !(self.overlay_apps || (searching && !has_list)) || self.edit {
            return None;
        }
        let (w, h) = (self.layout.settings.width, self.layout.settings.height);
        let full = Rect { l: 12.0, t: 12.0, r: w - 12.0, b: h - 12.0 };
        if !searching {
            return Some(full);
        }
        // Результаты — под строкой поиска (или над ней, если она внизу).
        Some(match self.search_rect() {
            Some(sr) if sr.t > h * 0.5 => Rect { b: sr.t - 8.0, ..full },
            Some(sr) => Rect { t: sr.b + 8.0, ..full },
            None => full,
        })
    }

    pub(crate) fn list_geo(&self, src: ListSrc) -> Option<(ListGeo, Vec<Entry>)> {
        let (rect, col_w, row_h, flow, letters) = match src {
            ListSrc::Overlay => {
                let r = self.overlay_rect()?;
                // У «Всех приложений» сверху строка «назад».
                let r = if self.overlay_apps && self.search.trim().is_empty() { Rect { t: r.t + 36.0, ..r } } else { r };
                (r, 220.0, 36.0, Flow::Columns, true)
            }
            ListSrc::Item(i) => {
                let it = self.items().get(i)?;
                let Kind::Apps { col_w, row_h, flow, letters } = it.kind else { return None };
                (Rect::xywh(it.x, it.y, it.w, it.h), col_w, row_h, flow, letters)
            }
        };
        let entries = self.entries(letters);
        let scroll = self.scroll.get(&src).copied().unwrap_or(0.0);
        Some((ListGeo::new(rect, entries.len(), col_w, row_h, flow, scroll), entries))
    }

    /// Номер строки результатов, выбранной стрелками (заголовки не считаются).
    pub(crate) fn kb_entry(&self, entries: &[Entry]) -> Option<usize> {
        if self.search.trim().is_empty() {
            return None;
        }
        entries.iter().enumerate().filter(|(_, e)| !matches!(e, Entry::Header(_))).nth(self.kb).map(|(i, _)| i)
    }

    /// Сетка букв поверх списка: буква, её клетка, номер строки-заголовка.
    pub(crate) fn alphabet_cells(&self, src: ListSrc) -> Vec<(char, Rect, usize)> {
        let Some((geo, entries)) = self.list_geo(src) else { return vec![] };
        let letters: Vec<(char, usize)> = entries.iter().enumerate().filter_map(|(i, e)| if let Entry::Header(c) = e { Some((*c, i)) } else { None }).collect();
        let r = geo.rect.inset(8.0);
        let cell = 52.0f32.min(r.w() / 4.0);
        let cols = ((r.w() / cell).floor() as usize).max(1);
        let rows = letters.len().div_ceil(cols).max(1);
        let (gw, gh) = (cols.min(letters.len().max(1)) as f32 * cell, rows as f32 * cell);
        let (x0, y0) = (r.l + (r.w() - gw).max(0.0) / 2.0, r.t + (r.h() - gh).max(0.0) / 2.0);
        letters.into_iter().enumerate().map(|(k, (c, i))| (c, Rect::xywh(x0 + (k % cols) as f32 * cell, y0 + (k / cols) as f32 * cell, cell, cell).inset(3.0), i)).collect()
    }

    // --- Рисование -------------------------------------------------------------------------

    fn radius(&self) -> f32 {
        self.layout.settings.style.radius()
    }

    /// Воздух между плитками.
    pub(crate) fn tile_gap(&self) -> f32 {
        let s = &self.layout.settings;
        if s.tile_gap >= 0.0 { s.tile_gap } else { s.style.gap() }
    }

    /// Размытый фон: выбран в настройках или в шаблоне «Стекло».
    pub(crate) fn blurred(&self) -> bool {
        let s = &self.layout.settings;
        s.backdrop == crate::config::Backdrop::Acrylic || s.style == Style::Glass
    }

    /// Фон меню рисуем сами (непрозрачный), иначе его рисует Windows с прозрачностью и размытием.
    pub(crate) fn opaque_bg(&self) -> bool {
        !self.blurred() && self.layout.settings.opacity >= 255
    }

    pub(crate) fn paint(&self, p: &Painter) {
        let th = self.th();
        let s = &self.layout.settings;
        let full = Rect::xywh(0.0, 0.0, s.width, s.height);
        // Полупрозрачный и размытый фон рисует сама Windows под окном (см. winutil::style_window),
        // здесь фон — только у непрозрачного меню.
        if self.opaque_bg() {
            p.fill(full, th.bg);
        } else if self.staged() {
            // Меню растягивают: под прозрачным окном Windows фона не рисует.
            p.fill(full, [th.bg[0], th.bg[1], th.bg[2], s.opacity as f32 / 255.0]);
        }
        // Своя картинка на фоне поля — над цветом фона, под ярлыками.
        if !s.bg_image.is_empty() {
            let (pw, ph) = ((s.width * self.scale).round() as u32, (s.height * self.scale).round() as u32);
            let key = format!("img:bg:{}:{pw}x{ph}:{:?}", s.bg_image, s.bg_fit);
            let (spec, dir, fit) = (s.bg_image.clone(), self.dir.clone(), s.bg_fit);
            p.clip(full, |p| {
                p.image(&key, full, fit, s.bg_image_opacity.clamp(0.05, 1.0), move || crate::images::load(&spec, &dir, pw, ph, fit));
            });
        }
        let overlay = self.overlay_rect();

        if self.edit {
            self.paint_grid(p, &th);
        }
        let items = self.items();
        // Список поверх поля: ярлыки под ним не рисуем (фон может быть прозрачным), кроме строки поиска.
        let shown = |it: &Item| overlay.is_none() || matches!(it.kind, Kind::Search);
        // Рамки групп — снизу, под ярлыками.
        for (i, it) in items.iter().enumerate().filter(|(_, it)| it.is_group() && shown(it)) {
            self.paint_item(p, &th, i, it);
        }
        for (i, it) in items.iter().enumerate().filter(|(_, it)| !it.is_group() && shown(it)) {
            self.paint_item(p, &th, i, it);
        }
        if let Some(r) = overlay {
            if self.overlay_apps && self.search.trim().is_empty() {
                let bar = Rect { b: r.t + 32.0, ..r };
                p.fill_round(Rect { r: bar.l + 32.0, ..bar }, self.radius(), th.panel);
                p.glyph('\u{E72B}', Rect { r: bar.l + 32.0, ..bar }, 14.0, th.text);
                p.text(crate::lang::tr("Все приложения"), Rect { l: bar.l + 42.0, ..bar }, &Text::new(15.0, th.text).bold(true));
            }
            self.paint_list(p, &th, ListSrc::Overlay);
        }
        if self.floating_search() {
            if let Some(sr) = self.search_rect() {
                self.paint_search(p, &th, sr, "");
            }
        }
        if let Some(src) = self.alphabet {
            if self.list_geo(src).is_some() {
                for (c, cell, _) in self.alphabet_cells(src) {
                    p.fill_round(cell, self.radius().min(cell.h() / 2.0), th.panel);
                    p.text(&c.to_string(), cell, &Text::new(18.0, accent_text(&th)).center().bold(true));
                }
            }
        }
        if self.edit {
            self.paint_edit(p, &th);
        }
        if let Some(Press { drag: Drag::Pin { x, y, app }, .. }) = &self.press {
            if let Some(a) = self.apps.get(*app) {
                let r = Rect::xywh(x - 24.0, y - 24.0, 48.0, 48.0);
                p.fill_round(r, self.radius(), [th.active[0], th.active[1], th.active[2], 0.85]);
                if let Some(icon) = &a.icon {
                    let icon = icon.clone();
                    p.image(&format!("app:{}|{}", a.target, icon.w), r.inset(8.0), Fit::Contain, 1.0, move || Some(crate::gfx::Bgra { w: icon.w, h: icon.h, px: icon.px.clone() }));
                }
            }
        }
        let pages = self.layout.pages.len();
        if pages > 1 {
            for (i, r) in self.page_dots().into_iter().enumerate() {
                p.ellipse(r, if i == self.page { accent_text(&th) } else { th.line });
            }
        }
        if let Some((msg, _)) = &self.toast {
            let t = Text::new(12.0, th.text).center();
            let w = (p.gfx().text_width(msg, &t) + 24.0).min(s.width - 32.0);
            let r = Rect::xywh((s.width - w) / 2.0, s.height - 44.0, w, 28.0);
            p.fill_round(r, self.radius(), th.panel);
            p.stroke_round(r, self.radius(), th.line, 1.0);
            p.text(msg, r.inset(6.0), &t);
        }
        if let Some(inp) = &self.input {
            p.fill(full, [0.0, 0.0, 0.0, 0.55]);
            let rad = self.radius();
            let (r, field, ok, cancel) = self.input_rects();
            p.fill_round(r, rad, th.panel);
            p.stroke_round(r, rad, th.line, 1.0);
            p.text(&inp.title, Rect { l: r.l + 14.0, r: r.r - 14.0, t: r.t + 10.0, b: r.t + 34.0 }, &Text::new(13.0, th.text).bold(true));
            paint_field(p, &th, field, &inp.field, "", rad.min(8.0), true);
            p.text(&inp.hint, Rect { l: r.l + 14.0, r: r.r - 14.0, t: r.t + 78.0, b: ok.t - 4.0 }, &Text::new(11.0, th.muted).wrap(true));
            p.fill_round(ok, rad, th.accent);
            p.text(crate::lang::tr("Готово"), ok, &Text::new(12.0, on_accent(&th)).center().bold(true));
            p.fill_round(cancel, rad, th.hover);
            p.text(crate::lang::tr("Отмена"), cancel, &Text::new(12.0, th.text).center());
        }
    }

    /// Строка поиска: поле с текстом и курсором.
    fn paint_search(&self, p: &Painter, th: &Theme, r: Rect, hint: &str) {
        let rad = if self.layout.settings.style == Style::Material { r.h() / 2.0 } else { self.radius().min(r.h() / 2.0) };
        p.fill_round(r, rad, th.field);
        p.stroke_round(r, rad, if self.search.is_empty() { th.line } else { accent_text(&th) }, 1.0);
        let g = Rect { r: r.l + r.h(), ..r };
        p.glyph('\u{E721}', g, 14.0, th.muted);
        let tr = Rect { l: g.r - 6.0, ..r };
        let hint = if hint.is_empty() { crate::lang::tr("Начните вводить, чтобы найти программу") } else { hint };
        paint_field(p, th, tr, &self.search, hint, 0.0, !self.search.is_empty());
    }

    /// Окно ввода: рамка, поле, «Готово», «Отмена».
    pub(crate) fn input_rects(&self) -> (Rect, Rect, Rect, Rect) {
        let s = &self.layout.settings;
        let w = (s.width - 48.0).min(460.0);
        let r = Rect::xywh((s.width - w) / 2.0, 64.0, w, 150.0);
        let field = Rect { l: r.l + 14.0, r: r.r - 14.0, t: r.t + 40.0, b: r.t + 72.0 };
        let ok = Rect { l: r.r - 14.0 - 96.0, r: r.r - 14.0, t: r.b - 40.0, b: r.b - 12.0 };
        let cancel = Rect { l: ok.l - 8.0 - 96.0, r: ok.l - 8.0, ..ok };
        (r, field, ok, cancel)
    }

    pub(crate) fn page_dots(&self) -> Vec<Rect> {
        let n = self.layout.pages.len();
        let s = &self.layout.settings;
        let total = n as f32 * 14.0;
        (0..n).map(|i| Rect::xywh((s.width - total) / 2.0 + i as f32 * 14.0 + 3.0, s.height - 10.0, 7.0, 7.0)).collect()
    }

    fn paint_grid(&self, p: &Painter, th: &Theme) {
        let s = &self.layout.settings;
        let step = if s.grid > 0.0 { s.grid * (32.0 / s.grid).round().max(1.0) } else { 32.0 };
        let c = [th.line[0], th.line[1], th.line[2], 0.45];
        let mut x = step;
        while x < s.width {
            p.line(x, 0.0, x, s.height, c, 1.0);
            x += step;
        }
        let mut y = step;
        while y < s.height {
            p.line(0.0, y, s.width, y, c, 1.0);
            y += step;
        }
    }

    /// Ручки, за которые тянут край меню: посередине сторон и в углах. На закреплённых краях их нет.
    pub(crate) fn grips(&self) -> Vec<(u8, Rect)> {
        let s = &self.layout.settings;
        let (w, h) = (s.width, s.height);
        let (len, t) = (56.0, 8.0);
        let free = self.free_edges();
        let all = [
            (1, Rect::xywh(0.0, (h - len) / 2.0, t, len)),
            (4, Rect::xywh(w - t, (h - len) / 2.0, t, len)),
            (2, Rect::xywh((w - len) / 2.0, 0.0, len, t)),
            (8, Rect::xywh((w - len) / 2.0, h - t, len, t)),
            (3, Rect::xywh(0.0, 0.0, 16.0, 16.0)),
            (6, Rect::xywh(w - 16.0, 0.0, 16.0, 16.0)),
            (9, Rect::xywh(0.0, h - 16.0, 16.0, 16.0)),
            (12, Rect::xywh(w - 16.0, h - 16.0, 16.0, 16.0)),
        ];
        all.into_iter().filter(|(e, _)| e & !free == 0).collect()
    }

    fn paint_edit(&self, p: &Painter, th: &Theme) {
        let s = &self.layout.settings;
        p.dashed(Rect::xywh(0.0, 0.0, s.width, s.height), accent_text(&th), 2.0);
        for (_, g) in self.grips() {
            p.fill(g.inset(1.0), accent_text(&th));
        }
        let over = self.overlaps();
        const RED: [f32; 4] = [0.93, 0.27, 0.27, 1.0];
        for (i, it) in self.items().iter().enumerate() {
            let r = Rect::xywh(it.x, it.y, it.w, it.h);
            if over.get(i).copied().unwrap_or(false) {
                // Наложен на другой ярлык — красный, пока не разведут.
                p.fill(r, [RED[0], RED[1], RED[2], 0.28]);
                p.stroke(r, RED, 2.0);
                if Some(i) == self.sel {
                    p.fill(self.handle_rect(it), RED);
                }
                continue;
            }
            if Some(i) == self.sel {
                p.stroke(r, accent_text(&th), 1.5);
                p.fill(self.handle_rect(it), accent_text(&th));
                if self.has_label(it) {
                    if let (_, Some(l)) = parts(it, self.label_size(it), true) {
                        p.dashed(l, { let a = accent_text(&th); [a[0], a[1], a[2], 0.7] }, 1.0);
                    }
                }
            } else {
                p.dashed(r, th.muted, 1.0);
            }
        }
        let done = self.done_rect();
        let hint = Rect { l: 24.0, r: done.l - 8.0, ..done };
        if over.iter().any(|o| *o) {
            // Пока ярлыки наложены, «Готово» не сохраняет.
            p.fill_round(done, self.radius(), th.hover);
            p.text(crate::lang::tr("Готово"), done, &Text::new(12.0, th.muted).center().bold(true));
            p.text(crate::lang::tr("Красные ярлыки наложены друг на друга — разведите их, иначе раскладка не сохранится"), hint, &Text::new(11.0, RED).h(Align::End));
        } else {
            p.fill_round(done, self.radius(), th.accent);
            p.text(crate::lang::tr("Готово"), done, &Text::new(12.0, on_accent(th)).center().bold(true));
            p.text(crate::lang::tr("Тащите ярлыки и синие ручки по краям · правый щелчок или долгое касание — настройки · Ctrl+Z — отмена"), hint, &Text::new(11.0, th.muted).h(Align::End));
        }
    }

    pub(crate) fn done_rect(&self) -> Rect {
        let s = &self.layout.settings;
        Rect::xywh(s.width - 104.0, s.height - 40.0, 80.0, 24.0)
    }

    pub(crate) fn handle_rect(&self, it: &Item) -> Rect {
        Rect::xywh(it.x + it.w - 12.0, it.y + it.h - 12.0, 12.0, 12.0)
    }

    /// Фон плитки по шаблону (у ярлыков, папок и кнопок).
    fn tile_bg(&self, th: &Theme) -> Option<Color> {
        match self.layout.settings.style {
            Style::Windows11 => None,
            Style::Tiles | Style::Rounded => Some(th.panel),
            Style::Material => Some(mix(th.bg, th.accent, 0.14)),
            Style::Glass => Some([1.0, 1.0, 1.0, 0.07]),
            // Плитки Metro — ровно цвета акцента (раньше на четверть темнее: акцент и фон не совпадали).
            Style::Metro => Some(th.accent),
        }
    }

    fn paint_item(&self, p: &Painter, th: &Theme, i: usize, it: &Item) {
        let r = Rect::xywh(it.x, it.y, it.w, it.h);
        let ls = self.label_size(it);
        let rad = self.radius();
        let style = self.layout.settings.style;
        let hover = !self.edit && self.hover == Some(i);
        let pressed = !self.edit && matches!(&self.press, Some(Press { item: Some(pi), drag: Drag::None, .. }) if *pi == i);
        match &it.kind {
            Kind::Group { .. } => {
                if !it.color.is_empty() {
                    p.fill_round(r, rad, self.color(&it.color, th.panel));
                }
                p.stroke_round(r, rad, th.line, 1.0);
                if it.label_pos != LabelPos::Hidden {
                    let t = Text::new(ls, th.muted).bold(true).full();
                    p.text(&self.label_of(it), Rect { l: r.l + 10.0 + it.label_dx, r: r.r + 400.0, t: r.t + 4.0 + it.label_dy, b: r.t + 8.0 + ls * 1.4 + it.label_dy }, &t);
                }
                return;
            }
            Kind::Apps { .. } => {
                if !it.color.is_empty() {
                    p.fill_round(r, rad, self.color(&it.color, th.panel));
                }
                if self.edit {
                    p.fill(r, [th.panel[0], th.panel[1], th.panel[2], 0.6]);
                }
                self.paint_list(p, th, ListSrc::Item(i));
                return;
            }
            Kind::Search => {
                return self.paint_search(p, th, r, &it.label);
            }
            _ => {}
        }
        let tile = matches!(it.kind, Kind::Shortcut { .. } | Kind::Folder { .. } | Kind::System { .. });
        // Воздух между плитками: фон, подсветка, значок и подпись — внутри плитки с отступом.
        let gap = if tile { self.tile_gap() / 2.0 } else { 0.0 };
        let inner = Item { x: it.x + gap, y: it.y + gap, w: (it.w - 2.0 * gap).max(8.0), h: (it.h - 2.0 * gap).max(8.0), ..it.clone() };
        let it = &inner;
        let r = Rect::xywh(it.x, it.y, it.w, it.h);
        let bg = if !it.color.is_empty() { Some(self.color(&it.color, th.panel)) } else if tile { self.tile_bg(th) } else { None };
        if let Some(c) = bg {
            p.fill_round(r, rad, c);
        }
        if pressed {
            p.fill_round(r, rad, if bg.is_some() { [1.0, 1.0, 1.0, 0.16] } else { th.active });
        } else if hover {
            p.fill_round(r, rad, if bg.is_some() { [1.0, 1.0, 1.0, 0.08] } else { th.hover });
        }
        let has_label = self.has_label(it);
        let (area, label) = parts(it, ls, has_label);
        let label_text = if has_label { self.label_of(it) } else { String::new() };
        if !matches!(it.kind, Kind::Text) {
            self.paint_icon(p, th, it, area, label.is_some() && it.label_pos == LabelPos::Inside);
        }
        let Some(lr) = label else { return };
        let color = if style == Style::Metro && bg.is_some() { [1.0, 1.0, 1.0, 1.0] } else { th.text };
        let t = Text::new(ls, color).bold(it.label_bold).full();
        if matches!(it.kind, Kind::Text) {
            let h = match it.label_pos {
                LabelPos::Right | LabelPos::Below => Align::Start,
                LabelPos::Left => Align::End,
                _ => Align::Center,
            };
            let box_r = r.inset(4.0).offset(it.label_dx, it.label_dy);
            return p.text(&label_text, Rect { b: box_r.b + 1000.0, ..box_r }, &t.wrap(true).v(Align::Start).h(h));
        }
        // Подпись — одна строка, без уменьшения и многоточия: что не влезло в плитку, обрезано.
        let (rect, t) = match it.label_pos {
            LabelPos::Below | LabelPos::Above => (Rect { l: r.l + 2.0, r: r.r - 2.0, ..lr }, t.h(Align::Center).v(Align::Center)),
            LabelPos::Right => (Rect { r: r.r - 2.0, ..lr }, t.h(Align::Start).v(Align::Center)),
            LabelPos::Left => (Rect { l: r.l + 2.0, ..lr }, t.h(Align::End).v(Align::Center)),
            LabelPos::Inside | LabelPos::Hidden => {
                p.fill_round(lr, 0.0, [0.0, 0.0, 0.0, 0.45]);
                (Rect { l: r.l + 2.0, r: r.r - 2.0, ..lr }, t.h(Align::Center).v(Align::Center))
            }
        };
        p.line_text(&label_text, rect, &t);
    }

    fn paint_icon(&self, p: &Painter, th: &Theme, it: &Item, area: Rect, label_inside: bool) {
        let scale = self.scale;
        let dir = self.dir.clone();
        if !it.image.is_empty() {
            let box_r = if it.fit == Fit::Contain { icon_square(area, it.icon_scale / crate::geom::ICON_FILL) } else { area };
            let box_r = if it.fit == Fit::Contain && area.w() != area.h() {
                // Вписываем в всю область значка, а не только в квадрат.
                let k = it.icon_scale.clamp(0.1, 3.0);
                let (w, h) = (area.w() * k, area.h() * k);
                Rect::xywh((area.l + area.r - w) / 2.0, (area.t + area.b - h) / 2.0, w, h)
            } else {
                box_r
            };
            // Размер округляем вверх до 16 пикселей: при растягивании плитки картинка не перечитывается на каждый пиксель.
            let q = |v: f32| (((v * scale) / 16.0).ceil().max(1.0) as u32) * 16;
            let (bw, bh) = (q(box_r.w()), q(box_r.h()));
            let key = format!("img:{}|{bw}x{bh}|{:?}", it.image, it.fit);
            let spec = it.image.clone();
            let fit = it.fit;
            p.clip(if label_inside { Rect::xywh(it.x, it.y, it.w, it.h) } else { area.inset(-4.0) }, |p| {
                p.image(&key, box_r, fit, 1.0, move || crate::images::load(&spec, &dir, bw, bh, fit));
            });
            return;
        }
        let sq = icon_square(area, it.icon_scale);
        match &it.kind {
            Kind::System { action } => {
                if let Some(file) = shell::sys_icon_file(*action) {
                    let px = px_bucket(sq.w(), scale);
                    let key = format!("sys:{file}|{px}");
                    if p.image(&key, sq, Fit::Contain, 1.0, move || shell::extract_icon(std::path::Path::new(&file), 0, px)) {
                        return;
                    }
                }
                p.glyph(action.glyph(), sq, sq.h() * 0.62, th.text);
            }
            Kind::Shortcut { target, .. } | Kind::Folder { path: target, .. } => {
                let px = px_bucket(sq.w(), scale);
                let key = format!("sh:{target}|{px}");
                let target = target.clone();
                if !p.image(&key, sq, Fit::Contain, 1.0, move || shell::parse_item(&target).and_then(|i| shell::item_icon(&i, px))) {
                    p.glyph('\u{E8A5}', sq, sq.h() * 0.6, th.muted);
                }
            }
            _ => {}
        }
    }

    fn paint_list(&self, p: &Painter, th: &Theme, src: ListSrc) {
        let Some((geo, entries)) = self.list_geo(src) else { return };
        // Открыта сетка букв: список под ней не рисуем.
        if self.alphabet == Some(src) {
            return;
        }
        if self.apps.is_empty() && self.search.trim().is_empty() {
            p.text(if self.apps_loading { crate::lang::tr("Загружаю список программ…") } else { crate::lang::tr("Список программ пуст") }, geo.rect, &Text::new(12.0, th.muted).center());
            return;
        }
        if entries.is_empty() {
            let msg = if self.layout.settings.run_from_search { crate::lang::tr("Ничего не нашлось. Enter — выполнить как команду") } else { crate::lang::tr("Ничего не нашлось") };
            p.text(msg, Rect { b: geo.rect.t + 40.0, ..geo.rect }, &Text::new(12.0, th.muted));
            return;
        }
        let kb = self.kb_entry(&entries);
        let hover = match (&self.hover_list, src) {
            (Some((s, i)), _) if *s == src => Some(*i),
            _ => None,
        };
        let pressed = match &self.press {
            Some(Press { list: Some((s, i)), drag: Drag::None, .. }) if *s == src => Some(*i),
            _ => None,
        };
        let icon_px = px_bucket(32.0, self.scale);
        let rad = self.radius().min(8.0);
        p.clip(geo.rect, |p| {
            // Рисуем только видимые строки.
            for (i, e) in entries.iter().enumerate() {
                let r = geo.entry_rect(i);
                if r.b < geo.rect.t || r.t > geo.rect.b {
                    continue;
                }
                if Some(i) == pressed {
                    p.fill_round(r, rad, th.active);
                } else if Some(i) == kb {
                    p.fill_round(r, rad, th.active);
                    p.fill(Rect { r: r.l + 2.0, t: r.t + 6.0, b: r.b - 6.0, ..r }, accent_text(&th));
                } else if Some(i) == hover {
                    p.fill_round(r, rad, th.hover);
                }
                let icon = Rect::xywh(r.l + 6.0, r.t + (r.h() - (r.h() - 10.0).min(32.0)) / 2.0, (r.h() - 10.0).min(32.0), (r.h() - 10.0).min(32.0));
                let text_r = Rect { l: icon.r + 10.0, r: r.r - 6.0, ..r };
                match e {
                    Entry::Header(c) => {
                        p.text(&c.to_string(), Rect { l: r.l + 8.0, ..r }, &Text::new(13.0, accent_text(th)).bold(true));
                        p.line(r.l + 30.0, r.t + r.h() / 2.0, r.r - 6.0, r.t + r.h() / 2.0, th.line, 1.0);
                    }
                    Entry::App(a) => {
                        let Some(app) = self.apps.get(*a) else { continue };
                        if let Some(img) = &app.icon {
                            let img = img.clone();
                            p.image(&format!("app:{}|{icon_px}", app.target), icon, Fit::Contain, 1.0, move || Some(crate::gfx::Bgra { w: img.w, h: img.h, px: img.px.clone() }));
                        }
                        p.text(&app.name, text_r, &Text::new(13.0, th.text));
                    }
                    Entry::Sys(s) => {
                        p.glyph(s.glyph(), icon, icon.h() * 0.7, th.text);
                        p.text(s.name(), text_r, &Text::new(13.0, th.text));
                    }
                }
            }
        });
        // Полоса прокрутки — тонкая: снизу у столбцов, справа у строк.
        let max = geo.max_scroll();
        if max > 0.0 {
            let v = geo.view();
            let len = (v * v / geo.content()).max(24.0);
            let at = (v - len) * geo.scroll / max;
            if geo.horizontal() {
                let x = geo.rect.l + at;
                p.fill(Rect { l: x, r: x + len, t: geo.rect.b - 3.0, b: geo.rect.b }, th.line);
            } else {
                let y = geo.rect.t + at;
                p.fill(Rect { l: geo.rect.r - 3.0, r: geo.rect.r, t: y, b: y + len }, th.line);
            }
        }
    }
}

pub struct Theme {
    pub bg: Color,
    pub panel: Color,
    pub line: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub hover: Color,
    pub active: Color,
    pub field: Color,
}


/// Смесь двух цветов: `k` — доля второго.
pub fn mix(a: Color, b: Color, k: f32) -> Color {
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k, a[3] + (b[3] - a[3]) * k]
}

/// Цвет текста на кнопке цвета акцента: тёмный на светлом акценте, светлый на тёмном.
/// Акцент как цвет текста на фоне меню; если он почти сливается с фоном — обычный цвет текста.
pub fn accent_text(th: &Theme) -> Color {
    let l = |c: Color| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    if (l(th.accent) - l(th.bg)).abs() < 0.25 { th.text } else { th.accent }
}

pub fn on_accent(th: &Theme) -> Color {
    let l = 0.2126 * th.accent[0] + 0.7152 * th.accent[1] + 0.0722 * th.accent[2];
    if l > 0.5 { [0.04, 0.07, 0.13, 1.0] } else { [1.0, 1.0, 1.0, 1.0] }
}

pub const FIELD_TEXT: f32 = 13.0;
const FIELD_PAD: f32 = 8.0;

/// Сдвиг длинного текста влево, чтобы курсор оставался в поле.
fn field_shift(p_w: impl Fn(&str) -> f32, f: &Field, inner_w: f32) -> f32 {
    (p_w(f.before_caret()) - inner_w + 4.0).max(0.0)
}

/// Поле ввода: текст, курсор, выделение всего текста, подсказка в пустом поле.
use std::sync::atomic::{AtomicBool, Ordering as AOrd};

/// Мигание курсора: отдельный поток раз в 530 мс (как в Windows) переключает видимость и просит
/// меню перерисовать поля ввода. Не таймер окна: тот приходит последним в очереди сообщений
/// и может не приходить вовсе, пока окно занято.
static CARET_VIS: AtomicBool = AtomicBool::new(true);
static CARET_SKIP: AtomicBool = AtomicBool::new(false);

/// Курсор только что двигали или печатали: показать его сразу и не прятать в ближайший такт.
pub fn caret_reset() {
    CARET_VIS.store(true, AOrd::Relaxed);
    CARET_SKIP.store(true, AOrd::Relaxed);
}

pub fn caret_on() -> bool {
    CARET_VIS.load(AOrd::Relaxed)
}

/// Поток мигания: шлёт окну меню `msg` на каждый такт.
pub fn caret_thread(main: windows::Win32::Foundation::HWND, msg: u32) {
    let main = main.0 as isize;
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(530));
        if CARET_SKIP.swap(false, AOrd::Relaxed) {
            continue;
        }
        CARET_VIS.fetch_xor(true, AOrd::Relaxed);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(windows::Win32::Foundation::HWND(main as *mut _)), msg, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
        }
    });
}

pub fn paint_field(p: &Painter, th: &Theme, r: Rect, f: &Field, hint: &str, radius: f32, focused: bool) {
    if radius > 0.0 {
        p.fill_round(r, radius, th.field);
        p.stroke_round(r, radius, if focused { accent_text(th) } else { th.line }, 1.0);
    }
    let inner = Rect { l: r.l + FIELD_PAD, r: r.r - FIELD_PAD, ..r };
    let t = Text::new(FIELD_TEXT, th.text).full();
    if f.is_empty() {
        p.text(hint, inner, &Text::new(FIELD_TEXT, th.muted));
        // Курсор — цветом текста, как в Windows: цвет акцента может совпадать с фоном поля.
        if focused && caret_on() {
            p.line(inner.l + 0.5, r.t + 8.0, inner.l + 0.5, r.b - 8.0, th.text, 1.5);
        }
        return;
    }
    let gfx = p.gfx();
    let shift = field_shift(|s| gfx.text_width(s, &t), f, inner.w());
    p.clip(Rect { l: r.l + 2.0, r: r.r - 2.0, ..r }, |p| {
        if f.all {
            let w = gfx.text_width(&f.text, &t);
            p.fill(Rect { l: inner.l - shift, r: inner.l - shift + w, t: r.t + 6.0, b: r.b - 6.0 }, { let a = accent_text(&th); [a[0], a[1], a[2], 0.35] });
        }
        p.text(&f.text, Rect { l: inner.l - shift, r: inner.r + 10_000.0, ..inner }, &t);
        if focused && caret_on() {
            let cx = inner.l - shift + gfx.text_width(f.before_caret(), &t) + 0.5;
            p.line(cx, r.t + 8.0, cx, r.b - 8.0, th.text, 1.5);
        }
    });
}

/// Курсор поля — туда, где щёлкнули (`x` — точка щелчка в тех же координатах, что и `r`).
pub fn place_caret(gfx: &crate::gfx::Gfx, r: Rect, f: &mut Field, x: f32) {
    let t = Text::new(FIELD_TEXT, [0.0; 4]).full();
    let inner_l = r.l + FIELD_PAD;
    let shift = field_shift(|s| gfx.text_width(s, &t), f, r.w() - 2.0 * FIELD_PAD);
    f.place(x - inner_l + shift, |s| gfx.text_width(s, &t));
}
