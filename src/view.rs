//! Геометрия и рисование меню: плитки, подписи, список программ, режим правки, поле ввода.

use crate::app::{App, Drag, ListSrc, Press};
use crate::config::{Fit, Flow, Item, Kind, LabelPos, Sys, parse_color};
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
            Kind::Search => "Поиск".into(),
            Kind::Group { .. } => "Группа".into(),
            Kind::Text => "Надпись".into(),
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

    /// Прямоугольник поверх меню: все программы по кнопке или результаты поиска, когда на поле нет списка.
    pub(crate) fn overlay_rect(&self) -> Option<Rect> {
        let searching = !self.search.trim().is_empty();
        let has_list = self.items().iter().any(|i| matches!(i.kind, Kind::Apps { .. }));
        if !(self.overlay_apps || (searching && !has_list)) || self.edit {
            return None;
        }
        let (w, h) = (self.layout.settings.width, self.layout.settings.height);
        let search_bottom = self.items().iter().filter(|i| matches!(i.kind, Kind::Search)).map(|i| i.y + i.h).find(|&b| b < h * 0.4);
        let top = search_bottom.map(|b| b + 8.0).unwrap_or(56.0);
        Some(Rect { l: 16.0, t: top, r: w - 16.0, b: h - 16.0 })
    }

    pub(crate) fn list_geo(&self, src: ListSrc) -> Option<(ListGeo, Vec<Entry>)> {
        let (rect, col_w, row_h, flow, letters) = match src {
            ListSrc::Overlay => {
                let r = self.overlay_rect()?;
                // У «Всех приложений» сверху строка «назад».
                let r = if self.overlay_apps && self.search.trim().is_empty() { Rect { t: r.t + 32.0, ..r } } else { r };
                (r, 210.0, 34.0, Flow::Columns, true)
            }
            ListSrc::Item(i) => {
                let it = self.items().get(i)?;
                let Kind::Apps { col_w, row_h, flow, letters } = it.kind else { return None };
                (Rect::xywh(it.x, it.y, it.w, it.h), col_w, row_h, flow, letters && flow == Flow::Columns)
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

    // --- Рисование -------------------------------------------------------------------------

    pub(crate) fn paint(&self, p: &Painter) {
        let th = self.th();
        let s = &self.layout.settings;
        let full = Rect::xywh(0.0, 0.0, s.width, s.height);
        let acrylic = s.backdrop == crate::config::Backdrop::Acrylic;
        p.fill(full, if acrylic { [th.bg[0], th.bg[1], th.bg[2], 0.62] } else { th.bg });

        if self.edit {
            self.paint_grid(p, &th);
        }
        let items = self.items();
        // Рамки групп — снизу, под ярлыками.
        for (i, it) in items.iter().enumerate().filter(|(_, it)| it.is_group()) {
            self.paint_item(p, &th, i, it);
        }
        for (i, it) in items.iter().enumerate().filter(|(_, it)| !it.is_group()) {
            self.paint_item(p, &th, i, it);
        }
        if let Some(r) = self.overlay_rect() {
            p.fill(Rect { l: 0.0, t: r.t - 8.0, r: s.width, b: s.height }, th.bg);
            if self.overlay_apps && self.search.trim().is_empty() {
                let bar = Rect { t: r.t - 8.0, b: r.t + 28.0, ..r };
                p.glyph('\u{E72B}', Rect { r: bar.l + 28.0, ..bar }, 14.0, th.text);
                p.text("Все приложения", Rect { l: bar.l + 32.0, ..bar }, &Text::new(14.0, th.text).bold(true));
            }
            self.paint_list(p, &th, ListSrc::Overlay);
        }
        if self.edit {
            self.paint_edit(p, &th);
        }
        if let Some(Press { drag: Drag::Pin { x, y, app }, .. }) = &self.press {
            if let Some(a) = self.apps.get(*app) {
                let r = Rect::xywh(x - 24.0, y - 24.0, 48.0, 48.0);
                p.fill(r, [th.active[0], th.active[1], th.active[2], 0.85]);
                if let Some(icon) = &a.icon {
                    let icon = icon.clone();
                    p.image(&format!("app:{}|{}", a.target, icon.w), r.inset(8.0), Fit::Contain, 1.0, move || Some(crate::gfx::Bgra { w: icon.w, h: icon.h, px: icon.px.clone() }));
                }
            }
        }
        let pages = self.layout.pages.len();
        if pages > 1 {
            for (i, r) in self.page_dots().into_iter().enumerate() {
                p.ellipse(r, if i == self.page { th.accent } else { th.line });
            }
        }
        if let Some((msg, _)) = &self.toast {
            let t = Text::new(12.0, th.text).center();
            let w = (p.gfx().text_width(msg, &t) + 24.0).min(s.width - 32.0);
            let r = Rect::xywh((s.width - w) / 2.0, s.height - 44.0, w, 28.0);
            p.fill(r, th.panel);
            p.stroke(r, th.line, 1.0);
            p.text(msg, r.inset(6.0), &t);
        }
        if let Some(inp) = &self.input {
            p.fill(full, [0.0, 0.0, 0.0, 0.55]);
            let (r, field, ok, cancel) = self.input_rects();
            p.fill(r, th.panel);
            p.stroke(r, th.line, 1.0);
            p.text(&inp.title, Rect { l: r.l + 14.0, r: r.r - 14.0, t: r.t + 10.0, b: r.t + 34.0 }, &Text::new(13.0, th.text).bold(true));
            p.fill(ok, th.accent);
            p.text("Готово", ok, &Text::new(12.0, [0.04, 0.07, 0.13, 1.0]).center().bold(true));
            p.fill(cancel, th.hover);
            p.text("Отмена", cancel, &Text::new(12.0, th.text).center());
            p.fill(field, th.field);
            p.stroke(field, th.accent, 1.0);
            let t = Text::new(13.0, th.text);
            let tw = p.gfx().text_width(&inp.text, &t);
            let inner = field.inset(8.0);
            // Длинный текст сдвигаем влево, чтобы курсор оставался виден.
            let shift = (tw - inner.w() + 4.0).max(0.0);
            p.clip(inner, |p| {
                p.text(&inp.text, Rect { l: inner.l - shift, r: inner.r + 10_000.0, ..inner }, &t);
                let cx = inner.l - shift + tw + 1.0;
                p.line(cx, inner.t + 2.0, cx, inner.b - 2.0, th.accent, 1.0);
            });
            p.text(&inp.hint, Rect { l: r.l + 14.0, r: r.r - 14.0, t: r.t + 78.0, b: ok.t - 4.0 }, &Text::new(11.0, th.muted).wrap(true));
        }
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

    fn paint_edit(&self, p: &Painter, th: &Theme) {
        let s = &self.layout.settings;
        p.dashed(Rect::xywh(0.0, 0.0, s.width, s.height), th.accent, 2.0);
        for (i, it) in self.items().iter().enumerate() {
            let r = Rect::xywh(it.x, it.y, it.w, it.h);
            if Some(i) == self.sel {
                p.stroke(r, th.accent, 1.5);
                p.fill(self.handle_rect(it), th.accent);
                if self.has_label(it) {
                    if let (_, Some(l)) = parts(it, self.label_size(it), true) {
                        p.dashed(l, [th.accent[0], th.accent[1], th.accent[2], 0.7], 1.0);
                    }
                }
            } else {
                p.dashed(r, th.muted, 1.0);
            }
        }
        let done = self.done_rect();
        p.fill(done, th.accent);
        p.text("Готово", done, &Text::new(12.0, [0.04, 0.07, 0.13, 1.0]).center().bold(true));
        let hint = Rect { l: 12.0, r: done.l - 8.0, ..done };
        p.text("Тащите ярлыки и края меню · правый щелчок или долгое касание — настройки · Ctrl+Z — отмена", hint, &Text::new(11.0, th.muted).h(Align::End));
    }

    pub(crate) fn done_rect(&self) -> Rect {
        let s = &self.layout.settings;
        Rect::xywh(s.width - 92.0, s.height - 34.0, 80.0, 24.0)
    }

    pub(crate) fn handle_rect(&self, it: &Item) -> Rect {
        Rect::xywh(it.x + it.w - 10.0, it.y + it.h - 10.0, 10.0, 10.0)
    }

    fn paint_item(&self, p: &Painter, th: &Theme, i: usize, it: &Item) {
        let r = Rect::xywh(it.x, it.y, it.w, it.h);
        let ls = self.label_size(it);
        let hover = !self.edit && self.hover == Some(i);
        let pressed = !self.edit && matches!(&self.press, Some(Press { item: Some(pi), drag: Drag::None, .. }) if *pi == i);
        match &it.kind {
            Kind::Group { .. } => {
                if !it.color.is_empty() {
                    p.fill(r, self.color(&it.color, th.panel));
                }
                p.stroke(r, th.line, 1.0);
                let title = self.label_of(it);
                if it.label_pos != LabelPos::Hidden {
                    let t = Text::new(ls, th.muted).bold(true);
                    p.text(&title, Rect { l: r.l + 10.0 + it.label_dx, r: r.r - 8.0, t: r.t + 4.0 + it.label_dy, b: r.t + 8.0 + ls * 1.4 + it.label_dy }, &t);
                }
                return;
            }
            Kind::Apps { .. } => {
                if !it.color.is_empty() {
                    p.fill(r, self.color(&it.color, th.panel));
                }
                if self.edit {
                    p.fill(r, [th.panel[0], th.panel[1], th.panel[2], 0.6]);
                }
                self.paint_list(p, th, ListSrc::Item(i));
                return;
            }
            Kind::Search => {
                p.fill(r, if it.color.is_empty() { th.field } else { self.color(&it.color, th.field) });
                let focused = !self.search.is_empty();
                p.stroke(r, if focused { th.accent } else { th.line }, 1.0);
                let g = Rect { r: r.l + r.h(), ..r };
                p.glyph('\u{E721}', g, 14.0, th.muted);
                let tr = Rect { l: g.r, r: r.r - 10.0, ..r };
                if self.search.is_empty() {
                    let hint = if it.label.is_empty() { "Начните вводить, чтобы найти программу" } else { it.label.as_str() };
                    p.text(hint, tr, &Text::new(13.0, th.muted));
                } else {
                    let t = Text::new(13.0, th.text);
                    p.text(&self.search, tr, &t);
                    let cx = tr.l + p.gfx().text_width(&self.search, &t) + 1.0;
                    p.line(cx, r.t + 9.0, cx, r.b - 9.0, th.accent, 1.0);
                }
                return;
            }
            _ => {}
        }
        if !it.color.is_empty() {
            p.fill(r, self.color(&it.color, th.panel));
        }
        if pressed {
            p.fill(r, th.active);
        } else if hover {
            p.fill(r, th.hover);
        }
        let has_label = self.has_label(it);
        let (area, label) = parts(it, ls, has_label);
        let label_text = if has_label { self.label_of(it) } else { String::new() };
        if !matches!(it.kind, Kind::Text) {
            self.paint_icon(p, th, it, area, label.is_some() && it.label_pos == LabelPos::Inside);
        }
        if let Some(lr) = label {
            let (h, v, wrap) = match it.label_pos {
                LabelPos::Below => (Align::Center, Align::Start, true),
                LabelPos::Above => (Align::Center, Align::End, true),
                LabelPos::Right => (Align::Start, Align::Center, false),
                LabelPos::Left => (Align::End, Align::Center, false),
                LabelPos::Inside => (Align::Center, Align::Center, false),
                LabelPos::Hidden => (Align::Start, Align::Center, false),
            };
            if matches!(it.kind, Kind::Text) {
                p.text(&label_text, r.inset(4.0).offset(it.label_dx, it.label_dy), &Text::new(ls, th.text).bold(it.label_bold).wrap(true).v(Align::Start).h(match it.label_pos {
                    LabelPos::Right | LabelPos::Below => Align::Start,
                    LabelPos::Left => Align::End,
                    _ => Align::Center,
                }));
            } else {
                if it.label_pos == LabelPos::Inside {
                    p.fill(lr, [0.0, 0.0, 0.0, 0.45]);
                }
                p.text(&label_text, lr, &Text::new(ls, th.text).bold(it.label_bold).h(h).v(v).wrap(wrap));
            }
        }
    }

    fn paint_icon(&self, p: &Painter, th: &Theme, it: &Item, area: Rect, label_inside: bool) {
        let scale = self.scale;
        let dir = self.dir.clone();
        if !it.image.is_empty() {
            let box_r = if it.fit == Fit::Contain { icon_square(area, it.icon_scale / 0.78) } else { area };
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
        if self.apps.is_empty() && self.search.trim().is_empty() {
            p.text(if self.apps_loading { "Загружаю список программ…" } else { "Список программ пуст" }, geo.rect, &Text::new(12.0, th.muted).center());
            return;
        }
        if entries.is_empty() {
            let msg = if self.layout.settings.run_from_search { "Ничего не нашлось. Enter — выполнить как команду" } else { "Ничего не нашлось" };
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
        p.clip(geo.rect, |p| {
            // Рисуем только видимые строки.
            for (i, e) in entries.iter().enumerate() {
                let r = geo.entry_rect(i);
                if r.b < geo.rect.t || r.t > geo.rect.b {
                    continue;
                }
                if Some(i) == pressed {
                    p.fill(r, th.active);
                } else if Some(i) == kb {
                    p.fill(r, th.active);
                    p.fill(Rect { r: r.l + 2.0, ..r }, th.accent);
                } else if Some(i) == hover {
                    p.fill(r, th.hover);
                }
                let icon = Rect::xywh(r.l + 6.0, r.t + (r.h() - (r.h() - 10.0).min(32.0)) / 2.0, (r.h() - 10.0).min(32.0), (r.h() - 10.0).min(32.0));
                let text_r = Rect { l: icon.r + 10.0, r: r.r - 6.0, ..r };
                match e {
                    Entry::Header(c) => {
                        p.text(&c.to_string(), Rect { l: r.l + 8.0, ..r }, &Text::new(13.0, th.accent).bold(true));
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
        // Полоса прокрутки — тонкая, справа.
        let max = geo.max_scroll();
        if max > 0.0 {
            let h = geo.rect.h();
            let bar_h = (h * h / geo.content_h()).max(24.0);
            let y = geo.rect.t + (h - bar_h) * geo.scroll / max;
            p.fill(Rect { l: geo.rect.r - 3.0, r: geo.rect.r, t: y, b: y + bar_h }, th.line);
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

