//! Просьба поддержать автора, как в Cloudgram: через сутки после первого запуска сверху по центру
//! экрана появляется плашка с тремя кнопками — Patreon, «Позже» (снова через 48 часов, и так
//! каждый раз) и «Никогда».

use crate::app::App;
use crate::gfx::{Rect, Target, Text};
use crate::lang::tr;
use crate::winutil;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT, ScreenToClient, ValidateRect};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const CLASS: PCWSTR = w!("BestStart.Support");
pub const PATREON: &str = "https://www.patreon.com/cw/Ovolya";
const HOUR: u64 = 3_600_000;
const FIRST: u64 = 24 * HOUR;
const LATER: u64 = 48 * HOUR;
const W: f32 = 560.0;
const H: f32 = 52.0;

pub struct Banner {
    pub hwnd: HWND,
    target: Option<Target>,
    scale: f32,
    hover: Option<usize>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Кнопки плашки: Patreon, «Позже», «Никогда».
fn buttons() -> [Rect; 3] {
    let (bw, gap) = (96.0, 6.0);
    let r = W - 10.0;
    [2.0, 1.0, 0.0].map(|k| Rect::xywh(r - (k + 1.0) * bw - k * gap, 10.0, bw, H - 20.0))
}

impl App {
    /// Раз в несколько минут: не пора ли попросить о поддержке.
    pub(crate) fn support_check(&mut self) {
        let t = now();
        let st = &mut self.state;
        if st.support_first == 0 {
            st.support_first = t;
            st.support_next = t + FIRST;
            crate::config::save_state(&self.dir, &self.state);
            return;
        }
        if st.support_never || t < st.support_next || self.support.is_some() {
            return;
        }
        // Над игрой на весь экран не показываем — подождём.
        if winutil::fullscreen(unsafe { GetForegroundWindow() }) {
            return;
        }
        self.support_show();
    }

    fn support_show(&mut self) {
        let hinst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        let (_, work) = winutil::monitor_at(POINT { x: 0, y: 0 });
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() }.max(96);
        let k = dpi as f32 / 96.0;
        let (w, h) = ((W * k).round() as i32, (H * k).round() as i32);
        let x = (work.left + work.right - w) / 2;
        let y = work.top + (12.0 * k) as i32;
        let Ok(hwnd) = (unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, CLASS, w!("Best Start"), WS_POPUP, x, y, w, h, None, None, hinst, None) }) else { return };
        let th = self.th();
        winutil::style_window(hwnd, th.line, winutil::Backdrop::None, true);
        self.support = Some(Banner { hwnd, target: None, scale: k, hover: None });
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }

    fn support_close(&mut self, next: Option<u64>, never: bool) {
        if let Some(b) = self.support.take() {
            unsafe {
                let _ = DestroyWindow(b.hwnd);
            }
        }
        if let Some(n) = next {
            self.state.support_next = n;
        }
        if never {
            self.state.support_never = true;
        }
        crate::config::save_state(&self.dir, &self.state);
    }

    fn support_render(&mut self) {
        let Some(b) = &mut self.support else { return };
        if b.target.is_none() {
            let (w, h) = ((W * b.scale).round() as u32, (H * b.scale).round() as u32);
            b.target = Target::new(&self.gfx, b.hwnd, w, h, 96.0 * b.scale).ok();
        }
        let b = self.support.as_ref().unwrap();
        let Some(t) = &b.target else { return };
        let th = self.th();
        let hover = b.hover;
        let ok = t.draw(&self.gfx, |p| {
            p.fill(Rect::xywh(0.0, 0.0, W, H), th.panel);
            p.text("\u{2665}", Rect::xywh(12.0, 0.0, 24.0, H), &Text::new(18.0, [0.93, 0.33, 0.42, 1.0]).center());
            let btns = buttons();
            p.text(tr("Поддержать автора Best Start"), Rect { l: 40.0, r: btns[0].l - 8.0, t: 0.0, b: H }, &Text::new(13.0, th.text).bold(true));
            let labels = ["Patreon", tr("Позже"), tr("Никогда")];
            for (k, r) in btns.iter().enumerate() {
                let main = k == 0;
                let bg = if main { th.accent } else if hover == Some(k) { th.hover } else { th.bg };
                p.fill_round(*r, 8.0, bg);
                if !main {
                    p.stroke_round(*r, 8.0, th.line, 1.0);
                }
                let col = if main { crate::view::on_accent(&th) } else { th.text };
                p.text(labels[k], *r, &Text::new(12.0, col).center().bold(main));
            }
        });
        let hwnd = b.hwnd;
        if !ok {
            self.support.as_mut().unwrap().target = None;
        }
        unsafe {
            let _ = ValidateRect(Some(hwnd), None);
        }
    }

    fn support_event(&mut self, msg: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let b = self.support.as_ref()?;
        let hit = || {
            let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            unsafe {
                let _ = ScreenToClient(b.hwnd, &mut pt);
            }
            let (x, y) = (pt.x as f32 / b.scale, pt.y as f32 / b.scale);
            buttons().iter().position(|r| r.contains(x, y))
        };
        match msg {
            WM_POINTERUPDATE => {
                let h = hit();
                if h != b.hover {
                    self.support.as_mut().unwrap().hover = h;
                    self.support_render();
                }
            }
            WM_POINTERLEAVE => {
                self.support.as_mut().unwrap().hover = None;
                self.support_render();
            }
            WM_POINTERDOWN => {}
            WM_POINTERUP => match hit() {
                Some(0) => {
                    crate::shell::open_url(PATREON);
                    self.support_close(Some(now() + LATER), false);
                }
                Some(1) => self.support_close(Some(now() + LATER), false),
                Some(2) => self.support_close(None, true),
                _ => {}
            },
            WM_PAINT => {
                let hwnd = b.hwnd;
                let mut ps = PAINTSTRUCT::default();
                unsafe {
                    BeginPaint(hwnd, &mut ps);
                }
                self.support_render();
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

pub extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_POINTERACTIVATE => return LRESULT(PA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        _ => {}
    }
    if let Some(Some(r)) = crate::app::with_app(|a| a.support_event(msg, wp, lp)) {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
