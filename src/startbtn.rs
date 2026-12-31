//! Своя картинка кнопки «Пуск», как в Start11: поверх кнопки Windows на каждой панели задач лежит
//! маленькое окно Best Start со своей картинкой. Картинка — три состояния друг под другом:
//! обычное, под указателем, нажатое (такие же файлы, как у Start11 и StartIsBack).
//!
//! Нажатия на эту кнопку получает само меню, поэтому перо и палец открывают его без мода Windhawk
//! и без мелькания обычного «Пуска». Правый щелчок или кнопка пера — меню Win+X, Shift+щелчок —
//! обычный «Пуск» Windows.

use crate::app::App;
use crate::gfx::Bgra;
use crate::hooks;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, SetCapture, VK_SHIFT};
use windows::Win32::UI::Input::Pointer::GetPointerType;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const CLASS: PCWSTR = w!("BestStart.StartButton");
pub const WM_APP_BARS: u32 = WM_APP + 20;

pub struct Btn {
    pub hwnd: HWND,
    bar: isize,
    rect: RECT,
    /// Указатель над кнопкой и нажата ли она.
    hover: bool,
    down: bool,
    /// Цвет панели задач под кнопкой (BGR), чтобы закрыть кнопку Windows.
    bg: u32,
    bg_at: f64,
    drawn: Option<(u8, u32, i32, i32)>,
}

/// Папки с картинками кнопки: в папке настроек и рядом с программой.
pub fn folders(config: &Path) -> Vec<PathBuf> {
    let mut v = vec![config.join("StartButtons")];
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        v.push(exe_dir.join("StartButtons"));
    }
    // Картинки установленного на этом компьютере Start11 (и Start10/Start8) — сразу в списке,
    // без копирования: распространять их вместе с Best Start нельзя, это рисунки Stardock.
    for root in ["ProgramFiles(x86)", "ProgramFiles", "ProgramData"] {
        let Ok(base) = std::env::var(root) else { continue };
        for app in ["Start11", "Start11 v2", "Start10", "Start8"] {
            v.push(Path::new(&base).join("Stardock").join(app).join("StartButtons"));
        }
    }
    v
}

/// Все картинки кнопки «Пуск» (PNG), по имени.
pub fn list(config: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in folders(config) {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if matches!(ext.as_str(), "png" | "bmp" | "gif" | "webp") && !out.iter().any(|o| o.file_name() == p.file_name()) {
                out.push(p);
            }
        }
    }
    out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
    out
}

/// Размер картинки в файле.
fn dims(path: &Path) -> Option<(u32, u32)> {
    image::image_dimensions(path).ok()
}

/// Сколько состояний в картинке: три (как у Start11), если высота делится на 3 и кадр не слишком вытянут.
fn states(w: u32, h: u32) -> u32 {
    if h % 3 == 0 && h / 3 > 0 && (h / 3) as f32 <= w as f32 * 2.5 { 3 } else { 1 }
}

/// Цвет, который чаще всего встречается в строке панели задач (у верхнего края, где нет значков).
fn bar_color(bar: HWND, skip: &[RECT]) -> u32 {
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(bar, &mut r).is_err() || r.right <= r.left {
            return 0x1c1c1c;
        }
        let w = r.right - r.left;
        let y = r.top + 3.min((r.bottom - r.top) / 2);
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, 1);
        let old = SelectObject(mem, bmp.into());
        let _ = BitBlt(mem, 0, 0, w, 1, Some(screen), r.left, y, SRCCOPY);
        let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -1, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut px = vec![0u32; w as usize];
        GetDIBits(mem, bmp, 0, 1, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let mut counts: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
        for (k, c) in px.iter().enumerate() {
            let x = r.left + k as i32;
            if skip.iter().any(|s| x >= s.left && x < s.right) {
                continue;
            }
            *counts.entry(c & 0xFFFFFF).or_default() += 1;
        }
        // В DIB порядок BGR — для окна нужен он же.
        counts.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c).unwrap_or(0x1c1c1c)
    }
}

impl App {
    /// Включить, выключить или обновить свою кнопку «Пуск» после смены настроек.
    pub(crate) fn start_buttons_update(&mut self) {
        let on = !self.layout.settings.start_button.is_empty() && self.start_image_path().is_some_and(|p| p.exists());
        let was = hooks::OVERLAY.swap(on, Ordering::Relaxed);
        if on && !self.start_poller {
            self.start_poller = true;
            hooks::start_button_poller(self.hwnd, WM_APP_BARS);
        }
        if !on {
            for b in self.start_btns.drain(..) {
                unsafe {
                    let _ = DestroyWindow(b.hwnd);
                }
            }
            if was {
                hooks::refresh_start_rects();
            }
        } else {
            self.start_img = None;
            for b in &mut self.start_btns {
                b.drawn = None;
            }
            self.start_buttons_sync();
        }
    }

    fn start_image_path(&self) -> Option<PathBuf> {
        let s = &self.layout.settings.start_button;
        if s.is_empty() {
            return None;
        }
        let p = PathBuf::from(crate::config::expand_env(s));
        Some(if p.is_absolute() { p } else { self.dir.join("StartButtons").join(p) })
    }

    /// Панели задач сдвинулись или появились: кнопки — следом.
    pub(crate) fn start_buttons_sync(&mut self) {
        if !hooks::OVERLAY.load(Ordering::Relaxed) {
            return;
        }
        let bars = hooks::BARS.lock().map(|g| g.clone()).unwrap_or_default();
        // Кнопки панелей, которых больше нет (Проводник перезапустился), — убрать.
        self.start_btns.retain(|b| {
            let keep = bars.iter().any(|(bar, _)| *bar == b.bar);
            if !keep {
                unsafe {
                    let _ = DestroyWindow(b.hwnd);
                }
            }
            keep
        });
        let fg = unsafe { GetForegroundWindow() };
        let fs_mon = (crate::winutil::fullscreen(fg) && !self.visible).then(|| unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) });
        let hinst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        for (bar, rect) in bars {
            let bar_h = HWND(bar as *mut _);
            if !self.start_btns.iter().any(|b| b.bar == bar) {
                // Окно принадлежит панели задач: держится над ней, но не над всем экраном.
                let Ok(hwnd) = (unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST, CLASS, w!("Best Start"), WS_POPUP, rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top, Some(bar_h), None, hinst, None) }) else {
                    continue;
                };
                self.start_btns.push(Btn { hwnd, bar, rect: RECT::default(), hover: false, down: false, bg: 0, bg_at: -1e9, drawn: None });
            }
            let hide = unsafe { !IsWindowVisible(bar_h).as_bool() } || fs_mon.is_some_and(|m| unsafe { MonitorFromWindow(bar_h, MONITOR_DEFAULTTONEAREST) } == m);
            let now = crate::winutil::now_ms();
            let b = self.start_btns.iter_mut().find(|b| b.bar == bar).unwrap();
            let moved = b.rect != rect;
            if moved || now - b.bg_at > 4000.0 {
                // Цвет панели — без своих кнопок (они закрывают кусок панели).
                let skip: Vec<RECT> = vec![rect, b.rect];
                b.bg = bar_color(bar_h, &skip);
                b.bg_at = now;
            }
            if moved {
                // Кнопка сдвинулась (панель по центру) — перерисовать на новом месте.
                b.drawn = None;
            }
            b.rect = rect;
            let hwnd = b.hwnd;
            if hide {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                continue;
            }
            self.paint_start_button(hwnd);
            unsafe {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }

    /// Нарисовать кнопку в нужном состоянии (если что-то поменялось).
    pub(crate) fn paint_start_button(&mut self, hwnd: HWND) {
        let visible = self.visible;
        let Some(k) = self.start_btns.iter().position(|b| b.hwnd == hwnd) else { return };
        let (rect, bg, hover, down) = { let b = &self.start_btns[k]; (b.rect, b.bg, b.hover, b.down) };
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let state: u8 = if down || visible { 2 } else if hover { 1 } else { 0 };
        if self.start_btns[k].drawn == Some((state, bg, w, h)) {
            return;
        }
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        // Кадр картинки — в родном размере с учётом масштаба экрана, но не больше кнопки.
        let Some(path) = self.start_image_path() else { return };
        let Some((iw, ih)) = dims(&path) else { return };
        let n = states(iw, ih);
        let (fw, fh) = (iw as f32, (ih / n) as f32);
        let mut k_scale = dpi as f32 / 96.0;
        k_scale = k_scale.min(w as f32 / fw).min(h as f32 / fh);
        let (sw, sh) = ((fw * k_scale).round().max(1.0) as u32, (fh * k_scale).round().max(1.0) as u32);
        let key = format!("{}|{sw}x{sh}", path.display());
        if self.start_img.as_ref().is_none_or(|(k, _)| *k != key) {
            let img = crate::images::load(&path.to_string_lossy(), &self.dir, sw, sh * n, crate::config::Fit::Stretch);
            self.start_img = img.map(|i| (key.clone(), i));
        }
        // Холст кнопки: цвет панели, по центру — кадр картинки.
        let mut px = vec![0u8; (w * h * 4) as usize];
        let (b0, g0, r0) = ((bg & 0xFF) as u8, ((bg >> 8) & 0xFF) as u8, ((bg >> 16) & 0xFF) as u8);
        for p in px.chunks_exact_mut(4) {
            p.copy_from_slice(&[b0, g0, r0, 255]);
        }
        if let Some((_, img)) = &self.start_img {
            let frame = (state as u32).min(n - 1);
            blit(&mut px, w as u32, h as u32, img, frame * (img.h / n), img.h / n);
        }
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            if let Ok(dib) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
                let old = SelectObject(mem, dib.into());
                let pos = POINT { x: rect.left, y: rect.top };
                let size = SIZE { cx: w, cy: h };
                let src = POINT::default();
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                let _ = UpdateLayeredWindow(hwnd, Some(screen), Some(&pos), Some(&size), Some(mem), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
                SelectObject(mem, old);
                let _ = DeleteObject(dib.into());
            }
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
        }
        self.start_btns[k].drawn = Some((state, bg, w, h));
    }

    /// Меню открылось или закрылось: кнопка показывает «нажато», пока открыто.
    pub(crate) fn start_buttons_repaint(&mut self) {
        let hs: Vec<HWND> = self.start_btns.iter().map(|b| b.hwnd).collect();
        for h in hs {
            self.paint_start_button(h);
        }
    }

    pub(crate) fn is_start_button(&self, h: HWND) -> bool {
        self.start_btns.iter().any(|b| b.hwnd == h)
    }

    fn start_button_event(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let k = self.start_btns.iter().position(|b| b.hwnd == hwnd)?;
        let flags = ((wp.0 >> 16) & 0xFFFF) as u32;
        match msg {
            WM_POINTERUPDATE | WM_POINTERENTER => {
                if !self.start_btns[k].hover {
                    self.start_btns[k].hover = true;
                    self.paint_start_button(hwnd);
                }
            }
            WM_POINTERLEAVE => {
                self.start_btns[k].hover = false;
                self.start_btns[k].down = false;
                self.paint_start_button(hwnd);
            }
            WM_POINTERDOWN => {
                let id = (wp.0 & 0xFFFF) as u32;
                let mut t = POINTER_INPUT_TYPE::default();
                if unsafe { GetPointerType(id, &mut t) }.is_ok() && t.0 == 4 {
                    unsafe { SetCapture(hwnd) };
                }
                self.start_btns[k].down = true;
                self.paint_start_button(hwnd);
            }
            WM_POINTERUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let was_down = std::mem::replace(&mut self.start_btns[k].down, false);
                let pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
                let r = self.start_btns[k].rect;
                let inside = pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom;
                self.paint_start_button(hwnd);
                if was_down && inside {
                    // Правая кнопка мыши или кнопка пера — меню Win+X, как у кнопки «Пуск».
                    if flags & 0x20 != 0 {
                        hooks::open_winx();
                    } else if unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0 {
                        hooks::open_windows_start();
                    } else {
                        unsafe {
                            let _ = PostMessageW(Some(self.hwnd), hooks::toggle_message(), WPARAM(hooks::FROM_BUTTON), LPARAM(0));
                        }
                    }
                }
            }
            WM_POINTERCAPTURECHANGED => {
                self.start_btns[k].down = false;
                self.paint_start_button(hwnd);
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

/// Наложить кадр `img` (строки `top..top+fh`, PBGRA) по центру холста `dst` (PBGRA).
fn blit(dst: &mut [u8], dw: u32, dh: u32, img: &Bgra, top: u32, fh: u32) {
    let ox = (dw as i32 - img.w as i32) / 2;
    let oy = (dh as i32 - fh as i32) / 2;
    for y in 0..fh {
        let dy = oy + y as i32;
        if dy < 0 || dy >= dh as i32 {
            continue;
        }
        for x in 0..img.w {
            let dx = ox + x as i32;
            if dx < 0 || dx >= dw as i32 {
                continue;
            }
            let si = (((top + y) * img.w + x) * 4) as usize;
            let di = ((dy as u32 * dw + dx as u32) * 4) as usize;
            let Some(s) = img.px.get(si..si + 4) else { continue };
            let a = s[3] as u32;
            for c in 0..3 {
                dst[di + c] = (s[c] as u32 + dst[di + c] as u32 * (255 - a) / 255).min(255) as u8;
            }
            dst[di + 3] = 255;
        }
    }
}

pub extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        0x02CC => return LRESULT(0x0000_0001 | 0x0000_0008 | 0x0000_0010 | 0x0001_0000 | 0x0008_0000 | 0x0010_0000),
        WM_ERASEBKGND => return LRESULT(1),
        _ => {}
    }
    if let Some(Some(r)) = crate::app::with_app(|a| a.start_button_event(hwnd, msg, wp, lp)) {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
