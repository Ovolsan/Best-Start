//! Папка как меню — своё окно вместо меню Windows: крупные строки, листается колесом, свайпом
//! пальцем и пером, подпапки открываются в этом же окне (кнопка «Назад» вверху).
//!
//! Содержимое подпапки читается, только когда её открывают, поэтому даже огромные, сетевые
//! и облачные папки открываются быстро; значки грузятся только у видимых строк.

use crate::app::App;
use crate::config::Fit;
use crate::gfx::{Rect, Target, Text};
use crate::shell;
use crate::view::{accent_text, mix};
use crate::winutil;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT, ScreenToClient, ValidateRect};
use windows::Win32::System::SystemServices::{SFGAO_FLAGS, SFGAO_HIDDEN};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::GetPointerType;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const CLASS: PCWSTR = w!("BestStart.Folder");
const W: f32 = 340.0;
const HEAD: f32 = 44.0;
const MAX_ITEMS: usize = 3000;
const TIMER_FLING: usize = 1;

struct Entry {
    name: String,
    item: IShellItem,
    dir: bool,
    key: String,
}

struct Level {
    folder: IShellItem,
    title: String,
    entries: Vec<Entry>,
    scroll: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Back,
    Open,
    Entry(usize),
}

pub struct FolderView {
    pub hwnd: HWND,
    target: Option<Target>,
    scale: f32,
    size: (i32, i32),
    /// Где открыли (точка на экране под плиткой) и с какой плитки — для правила «После запуска».
    anchor: POINT,
    pub item: Option<usize>,
    stack: Vec<Level>,
    hover: Option<Hit>,
    /// Нажатие: указатель, y в начале, прокрутка в начале, сдвинули ли (тогда это прокрутка).
    press: Option<(u32, f32, f32, bool, Option<Hit>)>,
    kb: Option<usize>,
    /// Прокрутка по инерции после свайпа.
    fling: crate::geom::Fling,
    fling_t: f64,
}

fn read_level(folder: IShellItem, show_hidden: bool) -> Level {
    let title = shell::display_name(&folder, SIGDN_NORMALDISPLAY);
    let mut entries: Vec<Entry> = Vec::new();
    unsafe {
        if let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) {
            loop {
                let mut arr = [None];
                let mut got = 0u32;
                if en.Next(&mut arr, Some(&mut got)).is_err() || got == 0 {
                    break;
                }
                let Some(child) = arr[0].take() else { break };
                if !show_hidden {
                    let a = child.GetAttributes(SFGAO_HIDDEN).unwrap_or(SFGAO_FLAGS(0));
                    if a.0 & SFGAO_HIDDEN.0 != 0 {
                        continue;
                    }
                }
                if entries.len() >= MAX_ITEMS {
                    break;
                }
                let name = shell::display_name(&child, SIGDN_NORMALDISPLAY);
                let key = shell::display_name(&child, SIGDN_DESKTOPABSOLUTEPARSING);
                let dir = shell::is_folder(&child);
                entries.push(Entry { name, item: child, dir, key });
            }
        }
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| shell::natural_cmp(&a.name, &b.name)));
    Level { folder, title, entries, scroll: 0.0 }
}

impl App {
    fn folder_font(&self) -> f32 {
        let f = self.layout.settings.folder_font;
        if f > 0.0 { f } else { 13.0 }
    }

    fn folder_row(&self) -> f32 {
        (self.folder_font() * 2.6).max(34.0).round()
    }

    pub(crate) fn open_folder(&mut self, anchor: POINT, target: &str, item: Option<usize>) {
        self.close_folder();
        let Some(folder) = shell::parse_item(target) else {
            return self.toast(&crate::lang::trf("Папка не найдена: {}", &[&target]));
        };
        let hinst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        let Ok(hwnd) = (unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, &windows::core::HSTRING::from(crate::lang::tr("Best Start — папка")), WS_POPUP, 0, 0, 340, 400, Some(self.hwnd), None, hinst, None) }) else { return };
        let th = self.th();
        winutil::style_window(hwnd, th.line, winutil::Backdrop::None, self.layout.settings.style.round_window());
        let level = read_level(folder, self.layout.settings.show_hidden);
        self.folder = Some(FolderView { hwnd, target: None, scale: self.scale, size: (0, 0), anchor, item, stack: vec![level], hover: None, press: None, kb: None, fling: Default::default(), fling_t: 0.0 });
        self.place_folder();
        winutil::cloak(hwnd, true);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.render_folder();
        winutil::dwm_flush();
        winutil::cloak(hwnd, false);
        unsafe {
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
    }

    pub(crate) fn close_folder(&mut self) {
        if let Some(f) = self.folder.take() {
            unsafe {
                let _ = DestroyWindow(f.hwnd);
            }
            if self.visible {
                winutil::force_foreground(self.hwnd);
            }
        }
    }

    /// Окно у плитки: под ней или над ней, в пределах экрана; высота — по содержимому.
    fn place_folder(&mut self) {
        let row = self.folder_row();
        let font = self.folder_font();
        let Some(f) = &mut self.folder else { return };
        let (_, work) = winutil::monitor_at(f.anchor);
        let k = self.scale;
        f.scale = k;
        let n = f.stack.last().map_or(0, |l| l.entries.len().max(1));
        let want = HEAD + n as f32 * row + 8.0;
        let max_h = (work.bottom - work.top) as f32 / k - 16.0;
        let h = (want.min(max_h).max(HEAD + row) * k).round() as i32;
        let w = (W.max(font * 22.0) * k).round() as i32;
        let below = work.bottom - f.anchor.y;
        let y = if below >= h { f.anchor.y } else { (f.anchor.y - h).max(work.top) };
        let y = y.clamp(work.top, (work.bottom - h).max(work.top));
        let x = f.anchor.x.clamp(work.left, (work.right - w).max(work.left));
        f.size = (w, h);
        unsafe {
            let _ = SetWindowPos(f.hwnd, Some(HWND_TOP), x, y, w, h, SWP_NOACTIVATE);
        }
        if let Some(t) = &f.target {
            t.resize(w as u32, h as u32, 96.0 * k);
        }
    }

    fn folder_view_h(&self) -> f32 {
        self.folder.as_ref().map_or(0.0, |f| f.size.1 as f32 / f.scale)
    }

    fn folder_width(&self) -> f32 {
        self.folder.as_ref().map_or(W, |f| f.size.0 as f32 / f.scale)
    }

    fn folder_max_scroll(&self) -> f32 {
        let Some(f) = &self.folder else { return 0.0 };
        let n = f.stack.last().map_or(0, |l| l.entries.len());
        (HEAD + n as f32 * self.folder_row() + 8.0 - self.folder_view_h()).max(0.0)
    }

    fn folder_hit(&self, x: f32, y: f32) -> Option<Hit> {
        let f = self.folder.as_ref()?;
        let w = self.folder_width();
        if y < HEAD {
            if f.stack.len() > 1 && x < 44.0 {
                return Some(Hit::Back);
            }
            if x > w - 104.0 {
                return Some(Hit::Open);
            }
            return None;
        }
        let lv = f.stack.last()?;
        let i = ((y - HEAD + lv.scroll) / self.folder_row()).floor();
        (i >= 0.0 && (i as usize) < lv.entries.len()).then_some(Hit::Entry(i as usize))
    }

    fn folder_scroll_by(&mut self, d: f32) {
        let max = self.folder_max_scroll();
        if let Some(lv) = self.folder.as_mut().and_then(|f| f.stack.last_mut()) {
            lv.scroll = (lv.scroll + d).clamp(0.0, max);
        }
        self.render_folder();
    }

    fn folder_activate(&mut self, hit: Hit) {
        let Some(f) = &mut self.folder else { return };
        match hit {
            Hit::Back => {
                if f.stack.len() > 1 {
                    f.stack.pop();
                    f.kb = None;
                    self.place_folder();
                }
            }
            Hit::Open => {
                let Some(lv) = f.stack.last() else { return };
                let item = lv.folder.clone();
                let r = shell::launch_item(self.hwnd, &item);
                self.folder_launched(r);
            }
            Hit::Entry(i) => {
                let Some(e) = f.stack.last().and_then(|l| l.entries.get(i)) else { return };
                if e.dir {
                    let sub = e.item.clone();
                    let lv = read_level(sub, self.layout.settings.show_hidden);
                    let f = self.folder.as_mut().unwrap();
                    f.stack.push(lv);
                    f.kb = None;
                    f.hover = None;
                    self.place_folder();
                } else {
                    let item = e.item.clone();
                    let r = shell::launch_item(self.hwnd, &item);
                    self.folder_launched(r);
                }
            }
        }
        self.render_folder();
    }

    fn folder_launched(&mut self, r: Result<(), String>) {
        let close = self.folder.as_ref().and_then(|f| f.item).map(|i| self.close_rule(i));
        if r.is_ok() {
            self.close_folder_quiet();
        }
        self.close_hint = close;
        self.launched(r);
    }

    pub(crate) fn render_folder(&mut self) {
        let row = self.folder_row();
        let font = self.folder_font();
        let th = self.th();
        let rad = self.layout.settings.style.radius().min(10.0);
        let w = self.folder_width();
        let view_h = self.folder_view_h();
        let max_scroll = self.folder_max_scroll();
        let Some(f) = &mut self.folder else { return };
        if f.target.is_none() {
            f.target = Target::new(&self.gfx, f.hwnd, f.size.0.max(1) as u32, f.size.1.max(1) as u32, 96.0 * f.scale).ok();
        }
        if let Some(lv) = f.stack.last_mut() {
            lv.scroll = lv.scroll.clamp(0.0, max_scroll);
        }
        let f = self.folder.as_ref().unwrap();
        let Some(t) = &f.target else { return };
        let Some(lv) = f.stack.last() else { return };
        let px = ((font * 1.6 * f.scale) / 8.0).ceil() as u32 * 8;
        let ok = t.draw(&self.gfx, |p| {
            p.fill(Rect::xywh(0.0, 0.0, w, view_h), th.panel);
            // Список.
            p.clip(Rect::xywh(0.0, HEAD, w, view_h - HEAD), |p| {
                let first = (lv.scroll / row).floor().max(0.0) as usize;
                let count = ((view_h - HEAD) / row).ceil() as usize + 1;
                for (i, e) in lv.entries.iter().enumerate().skip(first).take(count) {
                    let r = Rect::xywh(4.0, HEAD + i as f32 * row - lv.scroll, w - 8.0, row);
                    let on = f.hover == Some(Hit::Entry(i)) || f.kb == Some(i);
                    let pressed = matches!(f.press, Some((_, _, _, false, Some(Hit::Entry(k)))) if k == i);
                    if pressed {
                        p.fill_round(r.inset(2.0), rad, th.active);
                    } else if on {
                        p.fill_round(r.inset(2.0), rad, th.hover);
                    }
                    let side = (font * 1.6).min(row - 8.0);
                    let icon = Rect::xywh(r.l + 10.0, r.t + (row - side) / 2.0, side, side);
                    let item = e.item.clone();
                    let key = format!("fv:{}|{px}", e.key);
                    if !p.image(&key, icon, Fit::Contain, 1.0, move || shell::item_icon(&item, px)) {
                        p.glyph(if e.dir { '\u{E8B7}' } else { '\u{E7C3}' }, icon, side * 0.8, th.muted);
                    }
                    let tr = Rect { l: icon.r + 10.0, r: r.r - if e.dir { 28.0 } else { 8.0 }, ..r };
                    p.line_text(&e.name, tr, &Text::new(font, th.text));
                    if e.dir {
                        p.glyph('\u{E76C}', Rect { l: r.r - 26.0, ..r }, font * 0.8, th.muted);
                    }
                }
                if lv.entries.is_empty() {
                    p.text(crate::lang::tr("Папка пуста"), Rect::xywh(0.0, HEAD, w, row), &Text::new(font, th.muted).center());
                }
            });
            // Заголовок: назад, имя папки, «Открыть».
            let head = Rect::xywh(0.0, 0.0, w, HEAD);
            p.fill(head, th.panel);
            p.line(0.0, HEAD - 0.5, w, HEAD - 0.5, th.line, 1.0);
            let mut tl = 14.0;
            if f.stack.len() > 1 {
                let b = Rect::xywh(6.0, 6.0, 32.0, 32.0);
                if f.hover == Some(Hit::Back) {
                    p.fill_round(b, rad, th.hover);
                }
                p.glyph('\u{E72B}', b, 14.0, th.text);
                tl = 44.0;
            }
            let open = Rect::xywh(w - 100.0, 8.0, 92.0, 28.0);
            p.fill_round(open, rad, if f.hover == Some(Hit::Open) { th.active } else { th.hover });
            p.text(crate::lang::tr("Открыть"), open, &Text::new(12.0, th.text).center());
            p.line_text(&lv.title, Rect { l: tl, r: open.l - 8.0, ..head }, &Text::new(font.max(13.0), accent_text(&th)).bold(true));
            // Полоса прокрутки.
            if max_scroll > 0.0 {
                let list_h = view_h - HEAD;
                let len = (list_h * list_h / (list_h + max_scroll)).max(24.0);
                let at = HEAD + (list_h - len) * lv.scroll / max_scroll;
                p.fill(Rect::xywh(w - 4.0, at, 3.0, len), mix(th.line, th.text, 0.25));
            }
        });
        if !ok {
            self.folder.as_mut().unwrap().target = None;
        }
        unsafe {
            let _ = ValidateRect(Some(self.folder.as_ref().unwrap().hwnd), None);
        }
    }

    fn folder_point(&self, lp: LPARAM) -> (f32, f32) {
        let Some(f) = &self.folder else { return (0.0, 0.0) };
        let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
        unsafe {
            let _ = ScreenToClient(f.hwnd, &mut pt);
        }
        (pt.x as f32 / f.scale, pt.y as f32 / f.scale)
    }

    pub(crate) fn folder_event(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        self.folder.as_ref()?;
        match msg {
            WM_POINTERDOWN => {
                let id = (wp.0 & 0xFFFF) as u32;
                let (x, y) = self.folder_point(lp);
                let hit = self.folder_hit(x, y);
                let mut kind = POINTER_INPUT_TYPE::default();
                let mouse = unsafe { GetPointerType(id, &mut kind) }.is_ok() && kind.0 == 4;
                if mouse {
                    unsafe { SetCapture(self.folder.as_ref().unwrap().hwnd) };
                }
                let f = self.folder.as_mut().unwrap();
                f.fling.stop();
                unsafe {
                    let _ = KillTimer(Some(f.hwnd), TIMER_FLING);
                }
                let s0 = f.stack.last().map_or(0.0, |l| l.scroll);
                f.press = Some((id, y, s0, false, hit));
                self.render_folder();
            }
            WM_POINTERUPDATE => {
                let id = (wp.0 & 0xFFFF) as u32;
                let (x, y) = self.folder_point(lp);
                let hit = self.folder_hit(x, y);
                let max = self.folder_max_scroll();
                let f = self.folder.as_mut().unwrap();
                match &mut f.press {
                    Some((pid, y0, s0, moved, _)) if *pid == id => {
                        // Палец, перо или зажатая мышь вдоль списка — прокрутка.
                        if *moved || (y - *y0).abs() > 6.0 {
                            *moved = true;
                            let v = (*s0 - (y - *y0)).clamp(0.0, max);
                            if let Some(lv) = f.stack.last_mut() {
                                lv.scroll = v;
                            }
                            f.fling.track(winutil::now_ms(), *s0 - (y - *y0));
                            self.render_folder();
                        }
                    }
                    _ => {
                        if hit != f.hover {
                            f.hover = hit;
                            self.render_folder();
                        }
                    }
                }
            }
            WM_POINTERUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (x, y) = self.folder_point(lp);
                let press = self.folder.as_mut().unwrap().press.take();
                if let Some((_, _, _, true, _)) = press {
                    // Быстрый свайп — список листается дальше сам и плавно останавливается.
                    let f = self.folder.as_mut().unwrap();
                    let t = winutil::now_ms();
                    if f.fling.release(t) != 0.0 {
                        f.fling_t = t;
                        unsafe { SetTimer(Some(f.hwnd), TIMER_FLING, 15, None) };
                    }
                }
                if let Some((_, _, _, false, Some(hit))) = press {
                    if self.folder_hit(x, y) == Some(hit) {
                        self.folder_activate(hit);
                        return Some(LRESULT(0));
                    }
                }
                if self.folder.is_some() {
                    self.render_folder();
                }
            }
            WM_TIMER if wp.0 == TIMER_FLING => {
                let t = winutil::now_ms();
                let max = self.folder_max_scroll();
                let f = self.folder.as_mut().unwrap();
                let d = f.fling.step((t - f.fling_t) as f32);
                f.fling_t = t;
                let mut stop = !f.fling.active();
                if let Some(lv) = f.stack.last_mut() {
                    let v = lv.scroll + d;
                    stop |= v <= 0.0 || v >= max;
                    lv.scroll = v.clamp(0.0, max);
                }
                if stop {
                    f.fling.stop();
                    unsafe {
                        let _ = KillTimer(Some(f.hwnd), TIMER_FLING);
                    }
                }
                self.render_folder();
            }
            WM_POINTERLEAVE => {
                if let Some(f) = &mut self.folder {
                    if f.press.is_none() && f.hover.is_some() {
                        f.hover = None;
                        self.render_folder();
                    }
                }
            }
            WM_POINTERWHEEL | WM_MOUSEWHEEL | WM_POINTERHWHEEL | WM_MOUSEHWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
                let row = self.folder_row();
                self.folder_scroll_by(-delta / 120.0 * row * 3.0);
            }
            WM_KEYDOWN => {
                let vk = VIRTUAL_KEY(wp.0 as u16);
                let row = self.folder_row();
                let n = self.folder.as_ref().and_then(|f| f.stack.last()).map_or(0, |l| l.entries.len());
                let view = self.folder_view_h() - HEAD;
                match vk {
                    VK_ESCAPE | VK_BACK | VK_LEFT => {
                        if self.folder.as_ref().is_some_and(|f| f.stack.len() > 1) {
                            self.folder_activate(Hit::Back);
                        } else if vk == VK_ESCAPE {
                            self.close_folder();
                        }
                    }
                    VK_DOWN | VK_UP if n > 0 => {
                        let f = self.folder.as_mut().unwrap();
                        let k = match (f.kb, vk) {
                            (None, _) => 0,
                            (Some(k), VK_DOWN) => (k + 1).min(n - 1),
                            (Some(k), _) => k.saturating_sub(1),
                        };
                        f.kb = Some(k);
                        if let Some(lv) = f.stack.last_mut() {
                            let top = k as f32 * row;
                            if top < lv.scroll {
                                lv.scroll = top;
                            } else if top + row > lv.scroll + view {
                                lv.scroll = top + row - view;
                            }
                        }
                        self.render_folder();
                    }
                    VK_RETURN | VK_RIGHT => {
                        if let Some(k) = self.folder.as_ref().and_then(|f| f.kb) {
                            let dir = self.folder.as_ref().and_then(|f| f.stack.last()).and_then(|l| l.entries.get(k)).is_some_and(|e| e.dir);
                            if vk == VK_RETURN || dir {
                                self.folder_activate(Hit::Entry(k));
                            }
                        }
                    }
                    VK_PRIOR | VK_NEXT => self.folder_scroll_by(if vk == VK_NEXT { view } else { -view }),
                    _ => {}
                }
            }
            WM_PAINT => {
                let hwnd = self.folder.as_ref().unwrap().hwnd;
                let mut ps = PAINTSTRUCT::default();
                unsafe {
                    BeginPaint(hwnd, &mut ps);
                }
                self.render_folder();
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            WM_ACTIVATE => {
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    let to = HWND(lp.0 as *mut _);
                    if to == self.hwnd {
                        // Щелчок по меню — папка закрывается, меню остаётся.
                        self.close_folder_quiet();
                    } else if !self.ours(to) && self.modal == 0 && !self.edit && !self.holding() {
                        self.close_folder_quiet();
                        self.hide();
                    }
                    return Some(LRESULT(0));
                }
                return None;
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// Закрыть окно папки, не трогая фокус.
    pub(crate) fn close_folder_quiet(&mut self) {
        if let Some(f) = self.folder.take() {
            unsafe {
                let _ = DestroyWindow(f.hwnd);
            }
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
    if let Some(Some(r)) = crate::app::with_app(|a| a.folder_event(msg, wp, lp)) {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
