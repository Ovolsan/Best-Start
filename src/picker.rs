//! Выбор цвета — отдельное окно рядом с меню (его можно отодвинуть за заголовок): квадрат
//! насыщенности и яркости, полоса оттенка, прозрачность, код цвета, пипетка, последние и
//! сохранённые цвета. Меню сразу показывает выбранный цвет.

use crate::app::App;
use crate::config::{self, hex_color, parse_color};
use crate::field::Field;
use crate::gfx::{Bgra, Painter, Rect, Target, Text};
use crate::view::{on_accent, paint_field, place_caret};
use crate::winutil;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::GetPointerType;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const CLASS: PCWSTR = w!("BestStart.Picker");
pub const DROP_CLASS: PCWSTR = w!("BestStart.Eyedrop");
/// Ширина окна выбора цвета.
const PW: f32 = 340.0;
const TITLE: f32 = 34.0;

/// Чей цвет выбираем.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ColorFor {
    /// Фон ярлыка.
    Item(usize),
    Accent,
    /// Фон всего меню.
    MenuBg,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Sv,
    Hue,
    Alpha,
}

pub struct Picker {
    pub what: ColorFor,
    /// Оттенок 0–360, насыщенность и яркость 0–1.
    pub hsv: [f32; 3],
    pub alpha: f32,
    pub hex: Field,
    pub hex_focus: bool,
    pub drag: Option<Part>,
    /// Нажали на «Пипетку»: пипетка включится, когда палец, перо или кнопку мыши отпустят.
    eyedrop_armed: bool,
    pub hwnd: HWND,
    target: Option<Target>,
    scale: f32,
    /// Перетаскивание окна за заголовок: где был указатель и окно в начале.
    moving: Option<(POINT, RECT)>,
    /// Пипетка: окно поверх экрана и цвет под указателем.
    pub eyedrop: Option<Drop>,
    peek: Option<[f32; 4]>,
    /// Точка указателя на экране из последнего сообщения (у пера и пальца курсор отстаёт).
    ptr: POINT,
}

/// Где что лежит в окне выбора цвета.
pub struct Geo {
    pub frame: Rect,
    pub sv: Rect,
    pub hue: Rect,
    pub alpha: Option<Rect>,
    pub hex: Rect,
    pub preview: Rect,
    pub eyedrop: Rect,
    pub recent: Vec<Rect>,
    pub saved: Vec<Rect>,
    pub save: Rect,
    pub none: Option<Rect>,
    pub ok: Rect,
    pub cancel: Rect,
}

const SW: f32 = 24.0;
const ROW_N: usize = 10;

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = (h.rem_euclid(360.0)) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m]
}

pub fn rgb_to_hsv(c: [f32; 3]) -> [f32; 3] {
    let (r, g, b) = (c[0], c[1], c[2]);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max <= 0.0 { 0.0 } else { d / max };
    [h, s, max]
}

/// Последние или сохранённые цвета: новый — первым, без повторов, не больше `ROW_N`.
pub fn push_color(list: &mut Vec<String>, c: &str) {
    list.retain(|x| !x.eq_ignore_ascii_case(c));
    list.insert(0, c.to_lowercase());
    list.truncate(ROW_N);
}

impl Picker {
    pub fn color(&self) -> [f32; 4] {
        let [r, g, b] = hsv_to_rgb(self.hsv[0], self.hsv[1], self.hsv[2]);
        [r, g, b, self.alpha]
    }

    pub fn hex_string(&self) -> String {
        hex_color(self.color())
    }

    fn set(&mut self, c: [f32; 4]) {
        let hsv = rgb_to_hsv([c[0], c[1], c[2]]);
        // У серого нет оттенка: оставляем тот, что был, чтобы полоса не прыгала.
        self.hsv = [if hsv[1] > 0.001 { hsv[0] } else { self.hsv[0] }, hsv[1], hsv[2]];
        self.alpha = c[3];
    }

    fn sync_hex(&mut self) {
        self.hex = Field::new(self.hex_string());
        self.hex.end();
    }
}

impl App {
    fn picker_current(&self, what: ColorFor) -> String {
        match what {
            ColorFor::Item(i) => self.items().get(i).map(|it| it.color.clone()).unwrap_or_default(),
            ColorFor::Accent => self.layout.theme.accent.clone(),
            ColorFor::MenuBg => self.layout.theme.bg.clone(),
        }
    }

    pub(crate) fn open_picker(&mut self, what: ColorFor) {
        self.input = None;
        self.close_picker_window();
        let c = parse_color(&self.picker_current(what)).unwrap_or([0.16, 0.17, 0.2, 1.0]);
        let hinst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        let Ok(hwnd) = (unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, &windows::core::HSTRING::from(crate::lang::tr("Best Start — цвет")), WS_POPUP, 0, 0, 340, 500, Some(self.hwnd), None, hinst, None) }) else { return };
        winutil::style_window(hwnd, self.th().line, winutil::Backdrop::None, self.layout.settings.style.round_window());
        let mut p = Picker { what, hsv: [0.0, 0.0, 0.0], alpha: 1.0, hex: Field::new(String::new()), hex_focus: false, drag: None, eyedrop_armed: false, hwnd, target: None, scale: self.scale, moving: None, eyedrop: None, peek: None, ptr: POINT::default() };
        p.set(c);
        p.sync_hex();
        self.snapshot();
        self.picker = Some(p);
        self.place_picker();
        winutil::cloak(hwnd, true);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.render_picker();
        winutil::dwm_flush();
        winutil::cloak(hwnd, false);
        unsafe {
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
    }

    /// Рядом с меню, чтобы меню и плитки были видны целиком: справа (за окном настроек, если оно
    /// справа), иначе слева, иначе у правого края экрана.
    fn place_picker(&mut self) {
        let h_dip = self.picker_height();
        let panel = self.panel.as_ref().map(|p| p.hwnd);
        let Some(p) = &mut self.picker else { return };
        let k = self.scale;
        p.scale = k;
        let mut mr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut mr);
        }
        let (_, work) = winutil::monitor_at(POINT { x: (mr.left + mr.right) / 2, y: (mr.top + mr.bottom) / 2 });
        let (w, h) = ((PW * k).round() as i32, (h_dip * k).round() as i32);
        let mut right = mr.right;
        if let Some(ph) = panel {
            let mut pr = RECT::default();
            unsafe {
                let _ = GetWindowRect(ph, &mut pr);
            }
            if pr.left >= mr.right - 4 {
                right = pr.right;
            }
        }
        let x = if right + w <= work.right {
            right
        } else if mr.left - w >= work.left {
            mr.left - w
        } else {
            work.right - w
        };
        let y = (mr.bottom - h).clamp(work.top, (work.bottom - h).max(work.top));
        unsafe {
            let _ = SetWindowPos(p.hwnd, Some(HWND_TOP), x, y, w, h, SWP_NOACTIVATE);
        }
        if let Some(t) = &p.target {
            t.resize(w as u32, h as u32, 96.0 * k);
        }
    }

    fn picker_height(&self) -> f32 {
        let with_alpha = self.picker.as_ref().is_some_and(|p| matches!(p.what, ColorFor::Item(_)));
        TITLE + 150.0 + 12.0 + 18.0 + if with_alpha { 26.0 } else { 0.0 } + 12.0 + 32.0 + 10.0 + 30.0 + 10.0 + 2.0 * (18.0 + SW + 8.0) + 8.0 + 30.0 + 14.0
    }

    pub(crate) fn picker_geo(&self) -> Option<Geo> {
        let p = self.picker.as_ref()?;
        let w = PW;
        let with_alpha = matches!(p.what, ColorFor::Item(_));
        let with_none = matches!(p.what, ColorFor::Item(_));
        let frame = Rect::xywh(0.0, 0.0, w, self.picker_height());
        let l = frame.l + 14.0;
        let r = frame.r - 14.0;
        let mut y = frame.t + TITLE;
        let sv = Rect { l, r, t: y, b: y + 150.0 };
        y = sv.b + 12.0;
        let hue = Rect { l, r, t: y, b: y + 18.0 };
        y = hue.b + 8.0;
        let alpha = with_alpha.then(|| {
            let a = Rect { l, r, t: y, b: y + 18.0 };
            y = a.b + 8.0;
            a
        });
        y += 4.0;
        let preview = Rect { l, r: l + 32.0, t: y, b: y + 32.0 };
        let hex = Rect { l: preview.r + 8.0, r, t: y, b: y + 32.0 };
        y += 42.0;
        let mid = (l + r) / 2.0;
        let eyedrop = Rect { l, r: mid - 4.0, t: y, b: y + 30.0 };
        let save = Rect { l: mid + 4.0, r, t: y, b: y + 30.0 };
        y += 40.0;
        let row = |y: f32, n: usize| -> Vec<Rect> { (0..n.min(ROW_N)).map(|k| Rect::xywh(l + k as f32 * (SW + 6.0), y, SW, SW)).collect() };
        let recent = row(y + 18.0, self.state.recent_colors.len());
        y += 18.0 + SW + 8.0;
        let saved = row(y + 18.0, self.state.saved_colors.len());
        y += 18.0 + SW + 8.0 + 8.0;
        let ok = Rect { l: r - 96.0, r, t: y, b: y + 30.0 };
        let cancel = Rect { l: ok.l - 8.0 - 96.0, r: ok.l - 8.0, ..ok };
        let none = with_none.then(|| Rect { l, r: l + 96.0, ..ok });
        Some(Geo { frame, sv, hue, alpha, hex, preview, eyedrop, recent, saved, save, none, ok, cancel })
    }

    /// Применяет цвет сразу, чтобы меню показывало, как будет.
    fn picker_apply(&mut self, c: &str) {
        let Some(p) = &self.picker else { return };
        match p.what {
            ColorFor::Item(i) => {
                if let Some(it) = self.items_mut().get_mut(i) {
                    it.color = c.to_string();
                }
            }
            ColorFor::Accent => {
                if parse_color(c).is_some() {
                    self.layout.theme.accent = c.to_string();
                }
            }
            ColorFor::MenuBg => {
                if parse_color(c).is_some() {
                    let accent = self.layout.theme.accent.clone();
                    self.layout.theme = config::theme_for_bg(c, &accent);
                    self.apply_settings();
                }
            }
        }
        self.render();
        self.render_panel();
        self.render_picker();
    }

    fn picker_live(&mut self) {
        let Some(p) = &mut self.picker else { return };
        p.sync_hex();
        let c = p.hex_string();
        self.picker_apply(&c);
    }

    /// Убрать окно цвета и пипетку (без сохранения и без отмены).
    fn close_picker_window(&mut self) {
        if let Some(p) = self.picker.take() {
            unsafe {
                if let Some(d) = p.eyedrop {
                    d.close();
                }
                let _ = DestroyWindow(p.hwnd);
            }
        }
    }

    fn picker_close(&mut self, keep: bool) {
        let Some(p) = self.picker.take() else { return };
        unsafe {
            if let Some(d) = p.eyedrop {
                d.close();
            }
            let _ = DestroyWindow(p.hwnd);
        }
        if self.visible {
            winutil::force_foreground(self.hwnd);
        }
        if keep {
            let c = self.picker_current(p.what);
            if !c.is_empty() {
                crate::picker::push_color(&mut self.state.recent_colors, &c);
                config::save_state(&self.dir, &self.state);
            }
            self.after_layout_change();
        } else {
            // Отмена: раскладка — ровно как до открытия (снимок сделан при открытии).
            if let Some(l) = self.undo.pop() {
                self.layout = l;
            }
            self.apply_settings();
            self.render();
            self.render_panel();
        }
    }

    /// Закрыть без изменений (меню спрятали).
    pub(crate) fn picker_cancel(&mut self) {
        self.picker_close(false);
    }

    fn picker_point(&mut self, part: Part, x: f32, y: f32) {
        let Some(g) = self.picker_geo() else { return };
        let Some(p) = &mut self.picker else { return };
        let fx = |r: Rect| ((x - r.l) / r.w()).clamp(0.0, 1.0);
        match part {
            Part::Sv => {
                p.hsv[1] = fx(g.sv);
                p.hsv[2] = 1.0 - ((y - g.sv.t) / g.sv.h()).clamp(0.0, 1.0);
            }
            Part::Hue => p.hsv[0] = fx(g.hue) * 360.0,
            Part::Alpha => {
                if let Some(a) = g.alpha {
                    p.alpha = fx(a);
                }
            }
        }
        self.picker_live();
    }

    pub(crate) fn picker_down(&mut self, x: f32, y: f32, mouse: bool) {
        let Some(g) = self.picker_geo() else { return };
        if mouse {
            unsafe {
                let _ = SetCapture(self.picker.as_ref().unwrap().hwnd);
            }
        }
        if let Some(p) = &mut self.picker {
            p.hex_focus = false;
        }
        if y < TITLE {
            // Заголовок — окно можно отодвинуть мышью, пальцем или пером.
            let p = self.picker.as_mut().unwrap();
            let mut rc = RECT::default();
            unsafe {
                let _ = GetWindowRect(p.hwnd, &mut rc);
            }
            p.moving = Some((p.ptr, rc));
            return;
        }
        if g.cancel.contains(x, y) {
            return self.picker_close(false);
        }
        if g.eyedrop.contains(x, y) {
            // Не сразу: пока палец ещё на кнопке, новое окно под ним сбивает Windows с толку.
            self.picker.as_mut().unwrap().eyedrop_armed = true;
            return;
        }
        if g.ok.contains(x, y) {
            return self.picker_close(true);
        }
        if g.none.is_some_and(|r| r.contains(x, y)) {
            self.picker_apply("");
            return self.picker_close(true);
        }
        if g.save.contains(x, y) {
            let c = self.picker.as_ref().unwrap().hex_string();
            push_color(&mut self.state.saved_colors, &c);
            config::save_state(&self.dir, &self.state);
            self.render_picker();
            return;
        }
        let part = if g.sv.inset(-6.0).contains(x, y) {
            Some(Part::Sv)
        } else if g.hue.inset(-4.0).contains(x, y) {
            Some(Part::Hue)
        } else if g.alpha.is_some_and(|a| a.inset(-4.0).contains(x, y)) {
            Some(Part::Alpha)
        } else {
            None
        };
        if let Some(part) = part {
            self.picker.as_mut().unwrap().drag = Some(part);
            return self.picker_point(part, x, y);
        }
        if g.hex.contains(x, y) {
            let gfx = &self.gfx;
            let p = self.picker.as_mut().unwrap();
            p.hex_focus = true;
            place_caret(gfx, g.hex, &mut p.hex, x);
            if !mouse && self.layout.settings.touch_keyboard {
                crate::winutil::toggle_touch_keyboard();
            }
            self.render_picker();
            return;
        }
        let pick = g.recent.iter().position(|r| r.contains(x, y)).and_then(|k| self.state.recent_colors.get(k).cloned())
            .or_else(|| g.saved.iter().position(|r| r.contains(x, y)).and_then(|k| self.state.saved_colors.get(k).cloned()));
        if let Some(c) = pick.and_then(|c| parse_color(&c)) {
            let p = self.picker.as_mut().unwrap();
            // У цветов меню и акцента прозрачности нет.
            let c = if g.alpha.is_some() { c } else { [c[0], c[1], c[2], 1.0] };
            p.set(c);
            return self.picker_live();
        }
        self.render_picker();
    }

    pub(crate) fn picker_move(&mut self, x: f32, y: f32) {
        if let Some((pt0, rc)) = self.picker.as_ref().and_then(|p| p.moving) {
            let pt = self.picker.as_ref().unwrap().ptr;
            unsafe {
                let _ = SetWindowPos(self.picker.as_ref().unwrap().hwnd, None, rc.left + pt.x - pt0.x, rc.top + pt.y - pt0.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            return;
        }
        if let Some(part) = self.picker.as_ref().and_then(|p| p.drag) {
            self.picker_point(part, x, y);
        }
    }

    pub(crate) fn picker_up(&mut self, x: f32, y: f32) {
        let mut armed = false;
        if let Some(p) = &mut self.picker {
            p.drag = None;
            p.moving = None;
            armed = std::mem::take(&mut p.eyedrop_armed);
        }
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        }
        if armed && self.picker_geo().is_some_and(|g| g.eyedrop.contains(x, y)) {
            self.start_eyedrop();
        }
    }

    /// Клавиши в окне цвета. `true` — обработано.
    pub(crate) fn picker_key(&mut self, vk: u16, ctrl: bool) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE if self.picker.as_ref().is_some_and(|p| p.eyedrop.is_some()) => self.stop_eyedrop(None),
            VK_ESCAPE => self.picker_close(false),
            VK_RETURN => {
                self.picker_hex_typed();
                self.picker_close(true)
            }
            k => {
                let Some(p) = &mut self.picker else { return false };
                if !p.hex_focus || !crate::app::edit_key(&mut p.hex, k, ctrl) {
                    return false;
                }
                self.picker_hex_typed();
            }
        }
        true
    }

    pub(crate) fn picker_char(&mut self, s: &str) {
        let Some(p) = &mut self.picker else { return };
        if !p.hex_focus {
            p.hex_focus = true;
            p.hex.select_all();
        }
        p.hex.insert(s);
        self.picker_hex_typed();
    }

    /// Набрали код цвета: верный — сразу применяем.
    fn picker_hex_typed(&mut self) {
        let Some(p) = &mut self.picker else { return };
        let text = p.hex.text.trim().to_string();
        let t = if text.starts_with('#') { text } else { format!("#{text}") };
        if let Some(c) = parse_color(&t) {
            let c = if matches!(p.what, ColorFor::Item(_)) { c } else { [c[0], c[1], c[2], 1.0] };
            p.set(c);
            let hex = p.hex_string();
            self.picker_apply(&hex);
        } else {
            self.render_picker();
        }
    }

    pub(crate) fn paint_picker(&self, p: &Painter) {
        let (Some(pk), Some(g)) = (&self.picker, self.picker_geo()) else { return };
        let th = self.th();
        let rad = self.layout.settings.style.radius().min(10.0);
        p.fill(g.frame, th.panel);
        let title = match pk.what {
            ColorFor::Item(_) => crate::lang::tr("Цвет фона ярлыка"),
            ColorFor::Accent => crate::lang::tr("Цвет акцента"),
            ColorFor::MenuBg => crate::lang::tr("Цвет фона меню"),
        };
        p.text(title, Rect { l: g.frame.l + 14.0, r: g.frame.r - 40.0, t: g.frame.t + 4.0, b: g.frame.t + TITLE }, &Text::new(13.0, th.text).bold(true));
        // Знак «перетащить»: окно двигается за заголовок.
        p.glyph('\u{E7C2}', Rect { l: g.frame.r - 36.0, r: g.frame.r - 8.0, t: g.frame.t + 4.0, b: g.frame.t + TITLE }, 13.0, th.muted);

        // Квадрат: вправо — насыщеннее, вверх — ярче. Картинка своя для каждого оттенка.
        let hue = pk.hsv[0].round() as i32;
        let key = format!("pick:sv:{hue}");
        p.image(&key, g.sv, crate::config::Fit::Stretch, 1.0, move || Some(sv_square(hue as f32)));
        let (mx, my) = (g.sv.l + pk.hsv[1] * g.sv.w(), g.sv.t + (1.0 - pk.hsv[2]) * g.sv.h());
        let m = Rect::xywh(mx - 7.0, my - 7.0, 14.0, 14.0);
        p.stroke_round(m, 7.0, [0.0, 0.0, 0.0, 0.7], 3.0);
        p.stroke_round(m, 7.0, [1.0, 1.0, 1.0, 1.0], 1.5);

        p.image("pick:hue", g.hue, crate::config::Fit::Stretch, 1.0, || Some(hue_strip()));
        bar_marker(p, g.hue, pk.hsv[0] / 360.0);
        if let Some(a) = g.alpha {
            checker(p, a);
            let c = pk.color();
            let key = format!("pick:a:{}", hex_color([c[0], c[1], c[2], 1.0]));
            p.image(&key, a, crate::config::Fit::Stretch, 1.0, move || Some(alpha_strip(c)));
            bar_marker(p, a, pk.alpha);
        }

        checker(p, g.preview);
        p.fill_round(g.preview, 4.0, pk.peek.unwrap_or(pk.color()));
        p.stroke_round(g.preview, 4.0, th.line, 1.0);
        match pk.peek {
            // Пипетка: под указателем — этот цвет; нажмите, чтобы взять.
            Some(c) => {
                let f = Field::new(hex_color([c[0], c[1], c[2], 1.0]));
                paint_field(p, &th, g.hex, &f, "", rad.min(8.0), false);
            }
            None => paint_field(p, &th, g.hex, &pk.hex, "#rrggbb", rad.min(8.0), pk.hex_focus),
        }
        let on = pk.eyedrop.is_some();
        p.fill_round(g.eyedrop, rad, if on { th.accent } else { th.hover });
        let col = if on { on_accent(&th) } else { th.text };
        pipette(p, Rect::xywh(g.eyedrop.l + 8.0, (g.eyedrop.t + g.eyedrop.b) / 2.0 - 8.0, 16.0, 16.0), col);
        p.text(crate::lang::tr(if on { crate::lang::tr("Нажмите на экран…") } else { crate::lang::tr("Пипетка") }), Rect { l: g.eyedrop.l + 24.0, ..g.eyedrop }, &Text::new(11.0, col).center());
        p.fill_round(g.save, rad, th.hover);
        p.text(crate::lang::tr("Сохранить цвет"), g.save, &Text::new(11.0, th.text).center());

        let label_y = |rects: &[Rect], fallback: f32| rects.first().map(|r| r.t - 18.0).unwrap_or(fallback);
        let recent_y = g.save.b + 10.0;
        let saved_y = recent_y + 18.0 + SW + 8.0;
        let lt = Text::new(11.0, th.muted);
        p.text(if self.state.recent_colors.is_empty() { crate::lang::tr("Последние: пока нет") } else { crate::lang::tr("Последние") }, Rect { l: g.frame.l + 14.0, r: g.frame.r - 14.0, t: label_y(&g.recent, recent_y), b: label_y(&g.recent, recent_y) + 16.0 }, &lt);
        p.text(if self.state.saved_colors.is_empty() { crate::lang::tr("Сохранённые: нажмите «Сохранить цвет»") } else { crate::lang::tr("Сохранённые") }, Rect { l: g.frame.l + 14.0, r: g.frame.r - 14.0, t: label_y(&g.saved, saved_y), b: label_y(&g.saved, saved_y) + 16.0 }, &lt);
        for (r, c) in g.recent.iter().zip(&self.state.recent_colors).chain(g.saved.iter().zip(&self.state.saved_colors)) {
            checker(p, *r);
            p.fill_round(*r, 4.0, parse_color(c).unwrap_or([0.0; 4]));
            p.stroke_round(*r, 4.0, th.line, 1.0);
        }

        if let Some(n) = g.none {
            p.fill_round(n, rad, th.hover);
            p.text(crate::lang::tr("Без фона"), n, &Text::new(12.0, th.text).center());
        }
        p.fill_round(g.cancel, rad, th.hover);
        p.text(crate::lang::tr("Отмена"), g.cancel, &Text::new(12.0, th.text).center());
        p.fill_round(g.ok, rad, th.accent);
        p.text(crate::lang::tr("Готово"), g.ok, &Text::new(12.0, on_accent(&th)).center().bold(true));
    }
}

impl App {
    pub(crate) fn render_picker(&mut self) {
        let Some(pk) = &mut self.picker else { return };
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(pk.hwnd, &mut rc);
        }
        if pk.target.is_none() {
            pk.target = Target::new(&self.gfx, pk.hwnd, rc.right.max(1) as u32, rc.bottom.max(1) as u32, 96.0 * pk.scale).ok();
        }
        let pk = self.picker.as_ref().unwrap();
        let Some(t) = &pk.target else { return };
        let ok = t.draw(&self.gfx, |p| self.paint_picker(p));
        let hwnd = pk.hwnd;
        if !ok {
            self.picker.as_mut().unwrap().target = None;
        }
        unsafe {
            let _ = ValidateRect(Some(hwnd), None);
        }
    }

    fn picker_point_of(&self, lp: LPARAM) -> (f32, f32) {
        let Some(p) = &self.picker else { return (0.0, 0.0) };
        let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
        unsafe {
            let _ = ScreenToClient(p.hwnd, &mut pt);
        }
        (pt.x as f32 / p.scale, pt.y as f32 / p.scale)
    }

    pub(crate) fn picker_event(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        self.picker.as_ref()?;
        if matches!(msg, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP) {
            self.picker.as_mut().unwrap().ptr = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
        }
        match msg {
            WM_POINTERDOWN => {
                let id = (wp.0 & 0xFFFF) as u32;
                let (x, y) = self.picker_point_of(lp);
                let mut kind = POINTER_INPUT_TYPE::default();
                let mouse = unsafe { GetPointerType(id, &mut kind) }.is_ok() && kind.0 == 4;
                self.picker_down(x, y, mouse);
            }
            WM_POINTERUPDATE => {
                let (x, y) = self.picker_point_of(lp);
                self.picker_move(x, y);
            }
            WM_POINTERUP => {
                let (x, y) = self.picker_point_of(lp);
                self.picker_up(x, y);
            }
            WM_KEYDOWN => {
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                if !self.picker_key(wp.0 as u16, ctrl) {
                    return None;
                }
            }
            WM_CHAR => {
                if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                    let mut b = [0u8; 4];
                    self.picker_char(c.encode_utf8(&mut b));
                }
            }
            WM_PAINT => {
                let hwnd = self.picker.as_ref().unwrap().hwnd;
                let mut ps = PAINTSTRUCT::default();
                unsafe {
                    BeginPaint(hwnd, &mut ps);
                }
                self.render_picker();
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            WM_ACTIVATE => {
                // Фокус ушёл не в наши окна — как и меню, закрываемся (без изменений).
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    let to = HWND(lp.0 as *mut _);
                    if !self.ours(to) && self.modal == 0 && !self.edit && !self.holding() {
                        self.hide();
                        return Some(LRESULT(0));
                    }
                }
                return None;
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    // --- Пипетка ---------------------------------------------------------------------------

    /// Пипетка: снимок всех экранов во весь экран поверх всего. Указатель (мышь, перо, палец)
    /// показывает лупу и цвет под собой, отпускание берёт цвет. Окно — наше и получает фокус,
    /// поэтому касание пальцем не закрывает меню и настройки.
    fn start_eyedrop(&mut self) {
        if self.picker.as_ref().is_none_or(|p| p.eyedrop.is_some()) {
            return;
        }
        let Some(mut d) = Drop::capture() else { return };
        let hinst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        let owner = self.picker.as_ref().unwrap().hwnd;
        // Окно пипетки никогда не становится активным: фокус всё время остаётся у окна цвета,
        // поэтому Windows не шлёт меню и настройкам «фокус ушёл», и закрываться им не с чего —
        // ни от мыши, ни от пальца, ни от пера. Esc принимает окно цвета.
        let hwnd = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, DROP_CLASS, w!("Best Start"), WS_POPUP, d.x, d.y, d.w, d.h, Some(owner), None, hinst, None) };
        let Ok(hwnd) = hwnd else { return d.close() };
        d.hwnd = hwnd;
        // Окно на весь экран — Проводник не должен принять его за игру и прятать панель задач.
        winutil::mark_non_rude(hwnd);
        self.picker.as_mut().unwrap().eyedrop = Some(d);
        unsafe {
            // Рисуется само, когда меню освободится (WM_PAINT приходит из очереди сообщений).
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.render_picker();
    }

    fn stop_eyedrop(&mut self, pick: Option<[f32; 4]>) {
        // Сначала фокус — окну цвета, и только потом убираем пипетку: если убрать активное окно
        // первым, Windows (особенно после касания пальцем) отдаёт фокус чужому окну, и меню закрывается.
        self.focus_grace_until = winutil::now_ms() + 1500.0;
        let Some(p) = &mut self.picker else { return };
        let d = p.eyedrop.take();
        p.peek = None;
        // Окно пипетки не было активным, поэтому его можно просто убрать: фокус и так у окна цвета.
        if let Some(d) = d {
            unsafe {
                let _ = ShowWindow(d.hwnd, SW_HIDE);
            }
            d.close();
        }
        if let Some(c) = pick {
            let p = self.picker.as_mut().unwrap();
            let a = p.alpha;
            p.set([c[0], c[1], c[2], a]);
            return self.picker_live();
        }
        self.render_picker();
    }

    pub(crate) fn eyedrop_event(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        self.picker.as_ref()?.eyedrop.as_ref()?;
        let pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
        match msg {
            WM_POINTERDOWN | WM_POINTERUPDATE => {
                let flags = ((wp.0 >> 16) & 0xFFFF) as u32;
                let d = self.picker.as_mut().unwrap().eyedrop.as_mut().unwrap();
                d.move_to(pt);
                let c = d.color(pt);
                // Правая кнопка или кнопка пера — отмена (на отпускании).
                if msg == WM_POINTERDOWN && flags & 0x20 != 0 {
                    d.cancel = true;
                }
                if let Some(p) = &mut self.picker {
                    p.peek = c;
                }
                self.render_picker();
            }
            WM_POINTERUP => {
                let d = self.picker.as_ref().unwrap().eyedrop.as_ref().unwrap();
                let c = if d.cancel { None } else { d.color(pt) };
                self.stop_eyedrop(c);
            }
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => self.stop_eyedrop(None),
            WM_PAINT => {
                let d = self.picker.as_ref().unwrap().eyedrop.as_ref().unwrap();
                d.paint();
            }
            WM_SETCURSOR => unsafe {
                if let Ok(c) = LoadCursorW(None, IDC_CROSS) {
                    SetCursor(Some(c));
                }
            },
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// Окна Best Start: фокус в них — не повод закрывать меню.
    pub(crate) fn ours(&self, h: HWND) -> bool {
        h == self.hwnd
            || self.panel.as_ref().is_some_and(|p| p.hwnd == h)
            || self.folder.as_ref().is_some_and(|f| f.hwnd == h)
            || self.picker.as_ref().is_some_and(|p| p.hwnd == h || p.eyedrop.as_ref().is_some_and(|d| d.hwnd == h))
            || self.is_start_button(h)
            || self.support.as_ref().is_some_and(|b| b.hwnd == h)
    }
}

/// Снимок экранов для пипетки и окно, которое его показывает.
pub struct Drop {
    pub hwnd: HWND,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    /// Где указатель (на экране) — там лупа.
    at: Option<POINT>,
    cancel: bool,
}

/// Лупа: 15×15 точек экрана по 8 точек каждая, под ней полоса с цветом.
const LOUPE_N: i32 = 15;
const LOUPE_K: i32 = 8;
const LOUPE: i32 = LOUPE_N * LOUPE_K;
const LOUPE_BAR: i32 = 26;

impl Drop {
    fn capture() -> Option<Drop> {
        unsafe {
            let (x, y, w, h) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, bmp.into());
            let ok = BitBlt(mem, 0, 0, w, h, Some(screen), x, y, SRCCOPY | CAPTUREBLT).is_ok();
            ReleaseDC(None, screen);
            let d = Drop { hwnd: HWND::default(), mem, bmp, old, x, y, w, h, at: None, cancel: false };
            if !ok {
                d.close();
                return None;
            }
            Some(d)
        }
    }

    pub fn close(self) {
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem);
        }
    }

    /// Цвет точки экрана по снимку.
    fn color(&self, pt: POINT) -> Option<[f32; 4]> {
        let c = unsafe { GetPixel(self.mem, pt.x - self.x, pt.y - self.y) };
        if c.0 == 0xFFFF_FFFF {
            return None;
        }
        let v = c.0;
        Some([(v & 0xFF) as f32 / 255.0, ((v >> 8) & 0xFF) as f32 / 255.0, ((v >> 16) & 0xFF) as f32 / 255.0, 1.0])
    }

    /// Где рисовать лупу (в точках окна): выше и левее указателя, чтобы палец её не закрывал.
    fn loupe_rect(&self, pt: POINT) -> RECT {
        let (cx, cy) = (pt.x - self.x, pt.y - self.y);
        let mut l = cx - LOUPE / 2;
        let mut t = cy - LOUPE - LOUPE_BAR - 48;
        if t < 0 {
            t = cy + 48;
        }
        l = l.clamp(0, (self.w - LOUPE).max(0));
        RECT { left: l, top: t, right: l + LOUPE, bottom: t + LOUPE + LOUPE_BAR }
    }

    fn move_to(&mut self, pt: POINT) {
        unsafe {
            if let Some(old) = self.at {
                let r = self.loupe_rect(old);
                let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
            }
            self.at = Some(pt);
            let r = self.loupe_rect(pt);
            let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
        }
    }

    fn paint(&self) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(self.hwnd, &mut ps);
            let r = ps.rcPaint;
            let _ = BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(self.mem), r.left, r.top, SRCCOPY);
            if let Some(pt) = self.at {
                let lr = self.loupe_rect(pt);
                let (sx, sy) = (pt.x - self.x - LOUPE_N / 2, pt.y - self.y - LOUPE_N / 2);
                SetStretchBltMode(dc, COLORONCOLOR);
                let _ = StretchBlt(dc, lr.left, lr.top, LOUPE, LOUPE, Some(self.mem), sx, sy, LOUPE_N, LOUPE_N, SRCCOPY);
                let black = CreateSolidBrush(COLORREF(0));
                let white = CreateSolidBrush(COLORREF(0xFFFFFF));
                // Рамка лупы и квадрат вокруг точки, цвет которой возьмётся.
                let frame = |rc: RECT, b: HBRUSH| {
                    let _ = FrameRect(dc, &rc, b);
                };
                frame(RECT { left: lr.left, top: lr.top, right: lr.right, bottom: lr.top + LOUPE }, black);
                frame(RECT { left: lr.left + 1, top: lr.top + 1, right: lr.right - 1, bottom: lr.top + LOUPE - 1 }, white);
                let c0 = lr.left + (LOUPE_N / 2) * LOUPE_K;
                let t0 = lr.top + (LOUPE_N / 2) * LOUPE_K;
                frame(RECT { left: c0 - 1, top: t0 - 1, right: c0 + LOUPE_K + 1, bottom: t0 + LOUPE_K + 1 }, black);
                frame(RECT { left: c0, top: t0, right: c0 + LOUPE_K, bottom: t0 + LOUPE_K }, white);
                // Полоса с цветом и его кодом.
                let c = GetPixel(self.mem, pt.x - self.x, pt.y - self.y);
                let bar = RECT { left: lr.left, top: lr.top + LOUPE, right: lr.right, bottom: lr.bottom };
                let fill = CreateSolidBrush(c);
                FillRect(dc, &bar, fill);
                frame(bar, black);
                let v = c.0;
                let (r8, g8, b8) = (v & 0xFF, (v >> 8) & 0xFF, (v >> 16) & 0xFF);
                let light = r8 * 299 + g8 * 587 + b8 * 114 > 128_000;
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(if light { 0 } else { 0xFFFFFF }));
                let mut text: Vec<u16> = format!("#{r8:02X}{g8:02X}{b8:02X}").encode_utf16().collect();
                let mut tr = bar;
                DrawTextW(dc, &mut text, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                let _ = DeleteObject(fill.into());
                let _ = DeleteObject(black.into());
                let _ = DeleteObject(white.into());
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
    }
}

pub extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_ACTIVATE as isize),
        0x02CC => return LRESULT(0x0000_0001 | 0x0000_0008 | 0x0000_0010 | 0x0001_0000 | 0x0008_0000 | 0x0010_0000),
        WM_ERASEBKGND => return LRESULT(1),
        _ => {}
    }
    if let Some(Some(r)) = crate::app::with_app(|a| a.picker_event(msg, wp, lp)) {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

pub extern "system" fn drop_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // Нажатие мышью, пером или пальцем не делает окно пипетки активным.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_POINTERACTIVATE => return LRESULT(PA_NOACTIVATE as isize),
        0x02CC => return LRESULT(0x0000_0001 | 0x0000_0008 | 0x0000_0010 | 0x0001_0000 | 0x0008_0000 | 0x0010_0000),
        WM_ERASEBKGND => return LRESULT(1),
        _ => {}
    }
    if let Some(Some(r)) = crate::app::with_app(|a| a.eyedrop_event(msg, wp, lp)) {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn bar_marker(p: &Painter, r: Rect, k: f32) {
    let x = r.l + k.clamp(0.0, 1.0) * r.w();
    let m = Rect { l: x - 3.0, r: x + 3.0, t: r.t - 3.0, b: r.b + 3.0 };
    p.fill_round(m, 2.0, [1.0, 1.0, 1.0, 1.0]);
    p.stroke_round(m, 2.0, [0.0, 0.0, 0.0, 0.6], 1.0);
}

/// Шахматка под прозрачными цветами.
fn checker(p: &Painter, r: Rect) {
    p.fill(r, [0.8, 0.8, 0.8, 1.0]);
    let s = 6.0;
    let mut y = r.t;
    let mut row = 0;
    while y < r.b {
        let mut x = r.l + if row % 2 == 0 { 0.0 } else { s };
        while x < r.r {
            p.fill(Rect { l: x, t: y, r: (x + s).min(r.r), b: (y + s).min(r.b) }, [0.55, 0.55, 0.55, 1.0]);
            x += 2.0 * s;
        }
        y += s;
        row += 1;
    }
}

fn px(r: f32, g: f32, b: f32, a: f32) -> [u8; 4] {
    let q = |v: f32| (v.clamp(0.0, 1.0) * a * 255.0).round() as u8;
    [q(b), q(g), q(r), (a * 255.0).round() as u8]
}

fn sv_square(hue: f32) -> Bgra {
    let (w, h) = (96u32, 64u32);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let c = hsv_to_rgb(hue, x as f32 / (w - 1) as f32, 1.0 - y as f32 / (h - 1) as f32);
            out.extend_from_slice(&px(c[0], c[1], c[2], 1.0));
        }
    }
    Bgra { w, h, px: out }
}

fn hue_strip() -> Bgra {
    let w = 180u32;
    let mut out = Vec::with_capacity((w * 4) as usize);
    for x in 0..w {
        let c = hsv_to_rgb(x as f32 * 2.0, 1.0, 1.0);
        out.extend_from_slice(&px(c[0], c[1], c[2], 1.0));
    }
    Bgra { w, h: 1, px: out }
}

fn alpha_strip(c: [f32; 4]) -> Bgra {
    let w = 64u32;
    let mut out = Vec::with_capacity((w * 4) as usize);
    for x in 0..w {
        out.extend_from_slice(&px(c[0], c[1], c[2], x as f32 / (w - 1) as f32));
    }
    Bgra { w, h: 1, px: out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_roundtrip() {
        for c in [[1.0, 0.0, 0.0], [0.2, 0.6, 0.4], [0.1, 0.1, 0.9], [0.5, 0.5, 0.5]] {
            let h = rgb_to_hsv(c);
            let back = hsv_to_rgb(h[0], h[1], h[2]);
            for k in 0..3 {
                assert!((back[k] - c[k]).abs() < 0.001, "{c:?} -> {h:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn color_lists_keep_newest_first() {
        let mut v = Vec::new();
        for k in 0..12 {
            push_color(&mut v, &format!("#0000{k:02x}"));
        }
        push_color(&mut v, "#00000B");
        assert_eq!(v.len(), ROW_N);
        assert_eq!(v[0], "#00000b");
        assert_eq!(v.iter().filter(|c| *c == "#00000b").count(), 1);
    }
}

/// Значок пипетки: груша сверху справа, стеклянная трубка наискосок вниз влево.
fn pipette(p: &Painter, r: Rect, c: [f32; 4]) {
    let (l, t, w) = (r.l, r.t, r.w());
    let k = w / 16.0;
    // Груша.
    p.ellipse(Rect::xywh(l + 9.5 * k, t + 0.5 * k, 6.0 * k, 6.0 * k), c);
    // Перемычка.
    p.line(l + 8.0 * k, t + 5.0 * k, l + 11.0 * k, t + 8.0 * k, c, 2.2 * k);
    // Трубка и кончик.
    p.line(l + 10.0 * k, t + 6.0 * k, l + 3.0 * k, t + 13.0 * k, c, 1.6 * k);
    p.line(l + 3.0 * k, t + 13.0 * k, l + 1.2 * k, t + 14.8 * k, c, 1.2 * k);
}
