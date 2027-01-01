//! Просьба поддержать автора — часть меню «Пуск»: полоса над ним, которая появляется и прячется вместе
//! с меню. Первый раз — через сутки после первого запуска. «Позже» — снова через 48 часов, «Никогда» — больше
//! не показывать. Сама по себе, на рабочем столе, не появляется.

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
const H: f32 = 92.0;

pub struct Banner {
    pub hwnd: HWND,
    target: Option<Target>,
    scale: f32,
    /// Ширина — как у меню.
    w: f32,
    hover: Option<usize>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Кнопки плашки: Patreon, «Позже», «Никогда».
fn buttons(w: f32) -> [Rect; 3] {
    let gap = 6.0;
    let bw = ((w - 24.0 - 2.0 * gap) / 3.0).min(120.0);
    [0.0, 1.0, 2.0].map(|k| Rect::xywh(12.0 + k * (bw + gap), H - 36.0, bw, 26.0))
}

impl App {
    /// Меню открылось на месте `(x, y)` шириной `w` точек экрана: пора ли показать над ним просьбу.
    pub(crate) fn support_show(&mut self, (x, y, w): (i32, i32, i32)) {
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
        let hinst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        let k = self.scale;
        let h = (H * k).round() as i32;
        let (_, work) = winutil::monitor_at(POINT { x: x + w / 2, y });
        // Над меню нет места (оно сверху или во весь экран) — поверх его верхнего края.
        let y = (y - h).max(work.top);
        // Окно принадлежит меню: всегда над ним и вместе с ним.
        let Ok(hwnd) = (unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, CLASS, w!("Best Start"), WS_POPUP, x, y, w, h, Some(self.hwnd), None, hinst, None) }) else { return };
        let th = self.th();
        winutil::style_window(hwnd, th.line, winutil::Backdrop::None, self.layout.settings.style.round_window());
        self.support = Some(Banner { hwnd, target: None, scale: k, w: w as f32 / k, hover: None });
        self.support_render();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }

    /// Меню закрылось — просьба вместе с ним; пока на неё не ответили, она будет и в следующий раз.
    pub(crate) fn support_hide(&mut self) {
        if let Some(b) = self.support.take() {
            unsafe {
                let _ = DestroyWindow(b.hwnd);
            }
        }
    }

    fn support_close(&mut self, next: Option<u64>, never: bool) {
        self.support_hide();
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
            let (w, h) = ((b.w * b.scale).round() as u32, (H * b.scale).round() as u32);
            b.target = Target::new(&self.gfx, b.hwnd, w, h, 96.0 * b.scale).ok();
        }
        let b = self.support.as_ref().unwrap();
        let Some(t) = &b.target else { return };
        let th = self.th();
        let (hover, w) = (b.hover, b.w);
        let ok = t.draw(&self.gfx, |p| {
            p.fill(Rect::xywh(0.0, 0.0, w, H), th.panel);
            p.text("\u{2665}", Rect::xywh(8.0, 6.0, 28.0, 22.0), &Text::new(17.0, [0.93, 0.33, 0.42, 1.0]).center());
            let btns = buttons(w);
            p.text(tr("Поддержать автора Best Start"), Rect { l: 38.0, r: w - 10.0, t: 6.0, b: 28.0 }, &Text::new(13.0, th.text).bold(true));
            p.text(tr("Программа бесплатная. Если она вам помогает, можно поддержать её на Patreon."), Rect { l: 12.0, r: w - 10.0, t: 28.0, b: 50.0 }, &Text::new(12.0, th.muted));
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
            buttons(b.w).iter().position(|r| r.contains(x, y))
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
