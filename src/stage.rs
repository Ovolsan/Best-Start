//! Неподвижное окно на время, пока меню растягивают за край.
//!
//! Windows показывает перенос окна и новый кадр в нём порознь: пока двигалось само меню, старая картинка
//! на миг оказывалась на новом месте и ярлыки дрожали. Поэтому меню на это время рисуется в прозрачном
//! окне во всю рабочую область, которое не двигается: меняется только картинка, целиком за один кадр.
//! Само меню на это время уведено за экран, но мышь, перо и палец по-прежнему у него: нажатие началось в нём.

use crate::app::App;
use crate::gfx::Target;
use crate::winutil;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const CLASS: PCWSTR = w!("BestStart.Stage");

/// Место далеко за всеми экранами.
const AWAY: i32 = -30000;

pub struct Stage {
    hwnd: HWND,
    target: Target,
    area: RECT,
    scale: f32,
    /// Сейчас на экране вместо меню.
    on: bool,
}

impl Drop for Stage {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl App {
    /// Меню сейчас рисуется в неподвижном окне.
    pub(crate) fn staged(&self) -> bool {
        self.stage.as_ref().is_some_and(|s| s.on)
    }

    /// Готовит окно заранее, при входе в правку: первое растягивание начнётся без задержки.
    pub(crate) fn stage_prepare(&mut self) {
        let area = winutil::monitor_at(self.opened_at).1;
        if self.stage.as_ref().is_some_and(|s| s.area == area && s.scale == self.scale) {
            return;
        }
        self.stage = None;
        let hinst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        // Владелец — меню: окно всегда прямо над ним.
        let Ok(hwnd) = (unsafe { CreateWindowExW(ex, CLASS, w!(""), WS_POPUP, area.left, area.top, w, h, Some(self.hwnd), None, hinst, None) }) else { return };
        winutil::style_clear(hwnd);
        match Target::new(&self.gfx, hwnd, w as u32, h as u32, 96.0 * self.scale) {
            Ok(target) => {
                self.stage = Some(Stage { hwnd, target, area, scale: self.scale, on: false });
                // Значки загружаются сейчас, а не в первом кадре.
                self.stage_draw();
            }
            Err(_) => unsafe {
                let _ = DestroyWindow(hwnd);
            },
        }
    }

    /// Подменяет меню неподвижным окном с той же картинкой.
    pub(crate) fn stage_begin(&mut self) {
        if self.staged() {
            return;
        }
        self.support_hide();
        self.stage_prepare();
        let Some(s) = &mut self.stage else { return };
        s.on = true;
        let hwnd = s.hwnd;
        winutil::cloak(hwnd, true);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if !self.stage_draw() {
            self.stage = None;
            return;
        }
        winutil::dwm_flush();
        winutil::cloak(hwnd, false);
        self.move_main(AWAY, AWAY);
        unsafe {
            SetTimer(Some(self.hwnd), crate::app::TIMER_STAGE, 150, None);
        }
    }

    /// Возвращает меню: оно уже нужного размера и нарисовано, когда становится видно.
    pub(crate) fn stage_end(&mut self) {
        if !self.staged() {
            return;
        }
        self.stage.as_mut().unwrap().on = false;
        // Новый размер и новый кадр меню получает ещё за экраном, на место встаёт уже готовым.
        let (x, y, w, h) = self.place();
        self.resize_main(w, h);
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, AWAY, AWAY, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.draw_main();
        winutil::dwm_flush();
        self.move_main(x, y);
        if let Some(s) = &self.stage {
            unsafe {
                let _ = ShowWindow(s.hwnd, SW_HIDE);
            }
        }
    }

    /// Переносит окно меню, не трогая картинку в нём.
    fn move_main(&self, x: i32, y: i32) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// Кадр в неподвижном окне. `false` — рисовать больше нельзя (сменилась видеокарта).
    pub(crate) fn stage_draw(&mut self) -> bool {
        let (x, y, ..) = self.place();
        let Some(s) = &self.stage else { return false };
        let at = ((x - s.area.left) as f32 / s.scale, (y - s.area.top) as f32 / s.scale);
        s.target.draw_at(&self.gfx, at, |p| self.paint(p))
    }
}

pub extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
