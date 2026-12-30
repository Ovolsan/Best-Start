//! Перехват открытия «Пуска» без мода Windhawk (запасной путь).
//!
//! - клавиша Win — низкоуровневый перехват клавиатуры, всегда (и с модом тоже: на части сборок
//!   Windows 11 клавиша Win открывает «Пуск» мимо функции, которую перехватывает мод). Одиночное
//!   нажатие открывает это меню, сочетания (Win+E, Win+R…) работают как обычно;
//! - щелчок мышью по кнопке «Пуск» — низкоуровневый перехват мыши (с модом его делает мод);
//! - если обычный «Пуск» всё же открылся (перо, палец, окно администратора, мод не сработал),
//!   он сразу закрывается и вместо него показывается это меню (может мелькнуть).
//!
//! Перехваты работают в отдельном потоке, чтобы занятое меню не тормозило мышь и клавиатуру.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::PtInRect;
use windows::Win32::System::Threading::{OpenEventW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, HSTRING, w};

/// Имена, общие с модом Windhawk.
pub const MOD_MUTEX: &str = "Local\\BestStart.WindhawkHook";
pub const ALLOW_EVENT: &str = "Local\\BestStart.AllowWindowsStart";
pub const TOGGLE_MESSAGE: &str = "BestStart.Toggle";

/// Откуда пришла команда: клавиатура, кнопка, замена открывшегося обычного «Пуска».
pub const FROM_KEY: usize = 1;
pub const FROM_BUTTON: usize = 2;
pub const FROM_STOCK: usize = 3;

static MAIN: AtomicIsize = AtomicIsize::new(0);
static TOGGLE: AtomicU32 = AtomicU32::new(0);
pub static CATCH_WIN: AtomicBool = AtomicBool::new(true);
pub static CATCH_BUTTON: AtomicBool = AtomicBool::new(true);
/// До какого времени (мс с запуска системы) не трогать обычный «Пуск» — его открыли нарочно.
static ALLOW_STOCK_UNTIL: AtomicU64 = AtomicU64::new(0);
static WIN_DOWN: AtomicBool = AtomicBool::new(false);
static COMBO: AtomicBool = AtomicBool::new(false);
static SWALLOW_UP: AtomicBool = AtomicBool::new(false);
static START_RECTS: Mutex<Vec<RECT>> = Mutex::new(Vec::new());
/// Над кнопкой «Пуск» лежит своя кнопка Best Start: щелчки по ней она ловит сама.
pub static OVERLAY: AtomicBool = AtomicBool::new(false);
/// Панели задач и их кнопки «Пуск» (для своей кнопки): окно панели и прямоугольник кнопки.
pub static BARS: Mutex<Vec<(isize, RECT)>> = Mutex::new(Vec::new());

/// Неназначенная клавиша: её нажатие между Win и отпусканием Win не даёт Windows открыть свой «Пуск».
const MASK_VK: u16 = 0xE8;
/// Метка своих нажатий, чтобы не ловить их же. Чужие программные нажатия (переназначение клавиш,
/// экранные клавиатуры) ловим как обычные.
const OWN_INPUT: usize = 0x42_53_54_41;

pub fn toggle_message() -> u32 {
    let m = TOGGLE.load(Ordering::Relaxed);
    if m != 0 {
        return m;
    }
    let m = unsafe { RegisterWindowMessageW(&HSTRING::from(TOGGLE_MESSAGE)) };
    TOGGLE.store(m, Ordering::Relaxed);
    m
}

/// Мод Windhawk загружен в Проводник и сам перехватывает «Пуск».
pub fn mod_active() -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(MOD_MUTEX)) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    }
}

fn now_ms() -> u64 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}

/// Окно меню есть (иначе клавишу Win не трогаем: пусть откроется обычный «Пуск»).
fn main_running() -> bool {
    let main = HWND(MAIN.load(Ordering::Relaxed) as *mut _);
    !main.is_invalid() && unsafe { IsWindow(Some(main)).as_bool() }
}

fn post(source: usize) {
    let main = HWND(MAIN.load(Ordering::Relaxed) as *mut _);
    if !main.is_invalid() {
        unsafe {
            let _ = PostMessageW(Some(main), toggle_message(), WPARAM(source), LPARAM(0));
        }
    }
}

pub fn start(main: HWND) {
    MAIN.store(main.0 as isize, Ordering::Relaxed);
    toggle_message();
    std::thread::spawn(|| unsafe {
        let hinst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok().map(HINSTANCE::from);
        let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), hinst, 0).ok();
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), hinst, 0).ok();
        let fg = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(foreground), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(h) = kb {
            let _ = UnhookWindowsHookEx(h);
        }
        if let Some(h) = mouse {
            let _ = UnhookWindowsHookEx(h);
        }
        let _ = UnhookWinEvent(fg);
    });
}

fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: OWN_INPUT },
        },
    }
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            let own = k.dwExtraInfo == OWN_INPUT;
            let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let vk = k.vkCode as u16;
            let is_win = vk == VK_LWIN.0 || vk == VK_RWIN.0;
            if !own {
                if is_win {
                    if down {
                        if !WIN_DOWN.swap(true, Ordering::Relaxed) {
                            COMBO.store(false, Ordering::Relaxed);
                        }
                    } else {
                        let alone = WIN_DOWN.swap(false, Ordering::Relaxed) && !COMBO.load(Ordering::Relaxed);
                        if alone && GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 {
                            // Shift + Win — обычный «Пуск» нарочно.
                            ALLOW_STOCK_UNTIL.store(now_ms() + 1500, Ordering::Relaxed);
                            return CallNextHookEx(None, code, wp, lp);
                        }
                        if alone && CATCH_WIN.load(Ordering::Relaxed) && now_ms() > ALLOW_STOCK_UNTIL.load(Ordering::Relaxed) && main_running() {
                            // Отпускание Win заменяем на «маска + отпускание»: Windows видит сочетание и свой «Пуск» не открывает.
                            let inputs = [key_input(MASK_VK, false), key_input(MASK_VK, true), key_input(vk, true)];
                            SendInput(&inputs, size_of::<INPUT>() as i32);
                            post(FROM_KEY);
                            return LRESULT(1);
                        }
                    }
                } else if down && WIN_DOWN.load(Ordering::Relaxed) {
                    COMBO.store(true, Ordering::Relaxed);
                }
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

unsafe extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let m = &*(lp.0 as *const MSLLHOOKSTRUCT);
            match wp.0 as u32 {
                WM_LBUTTONDOWN if CATCH_BUTTON.load(Ordering::Relaxed) => {
                    let hit = START_RECTS.lock().map(|r| r.iter().any(|r| PtInRect(r, m.pt).as_bool())).unwrap_or(false);
                    let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
                    if hit && shift {
                        // Shift + щелчок по «Пуску» — обычный «Пуск» нарочно: запасной перехват его не закрывает.
                        ALLOW_STOCK_UNTIL.store(now_ms() + 1500, Ordering::Relaxed);
                    }
                    if hit && !shift && !mod_active() && !OVERLAY.load(Ordering::Relaxed) {
                        SWALLOW_UP.store(true, Ordering::Relaxed);
                        post(FROM_BUTTON);
                        return LRESULT(1);
                    }
                }
                WM_LBUTTONUP if SWALLOW_UP.swap(false, Ordering::Relaxed) => return LRESULT(1),
                _ => {}
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

unsafe extern "system" fn foreground(_: HWINEVENTHOOK, _event: u32, hwnd: HWND, id_object: i32, _: i32, _: u32, _: u32) {
    if id_object != OBJID_WINDOW.0 || hwnd.is_invalid() {
        return;
    }
    if !CATCH_BUTTON.load(Ordering::Relaxed) || now_ms() <= ALLOW_STOCK_UNTIL.load(Ordering::Relaxed) {
        return;
    }
    if crate::winutil::class_of(hwnd) != "Windows.UI.Core.CoreWindow" {
        return;
    }
    let pid = crate::winutil::pid_of(hwnd);
    if !crate::winutil::exe_of_pid(pid).is_some_and(|e| e.eq_ignore_ascii_case("StartMenuExperienceHost.exe")) {
        return;
    }
    // С модом обычный «Пуск» открываться не должен; открылся — значит, мод его пропустил
    // (Shift в моде, другая сборка Windows), и меню всё равно подменяем.
    if !main_running() {
        return;
    }
    // Обычный «Пуск» открылся (пером, пальцем, Ctrl+Esc…): закрываем и показываем своё меню.
    unsafe {
        let esc = [key_input(VK_ESCAPE.0, false), key_input(VK_ESCAPE.0, true)];
        SendInput(&esc, size_of::<INPUT>() as i32);
    }
    post(FROM_STOCK);
}

/// Открыть обычный «Пуск» Windows (нарочно): ненадолго отключаем все перехваты, включая мод.
pub fn open_windows_start() {
    ALLOW_STOCK_UNTIL.store(now_ms() + 1500, Ordering::Relaxed);
    unsafe {
        if let Ok(ev) = OpenEventW(windows::Win32::System::Threading::EVENT_MODIFY_STATE, false, &HSTRING::from(ALLOW_EVENT)) {
            let _ = windows::Win32::System::Threading::SetEvent(ev);
            let _ = CloseHandle(ev);
        }
        let keys = [key_input(VK_CONTROL.0, false), key_input(VK_ESCAPE.0, false), key_input(VK_ESCAPE.0, true), key_input(VK_CONTROL.0, true)];
        SendInput(&keys, size_of::<INPUT>() as i32);
    }
}

/// Где на экране кнопки «Пуск» (на всех панелях задач). Ищется через специальные возможности (UIA)
/// в отдельном потоке: Проводник может отвечать не сразу.
pub fn refresh_start_rects() {
    std::thread::spawn(|| unsafe {
        use windows::Win32::System::Com::*;
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut rects = Vec::new();
        if let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            let mut bars = Vec::new();
            if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), None) {
                bars.push(h);
            }
            let mut after = None;
            while let Ok(h) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
                bars.push(h);
                after = Some(h);
            }
            let id = windows::Win32::System::Variant::VARIANT::from(BSTR::from("StartButton"));
            if let Ok(cond) = uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &id) {
                for bar in bars {
                    if let Ok(el) = uia.ElementFromHandle(bar) {
                        if let Ok(btn) = el.FindFirst(TreeScope_Descendants, &cond) {
                            if let Ok(r) = btn.CurrentBoundingRectangle() {
                                if r.right > r.left && r.bottom > r.top {
                                    rects.push(r);
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Ok(mut g) = START_RECTS.lock() {
            *g = rects;
        }
        CoUninitialize();
    });
}

/// Win+X — меню кнопки «Пуск» по правому щелчку (для своей кнопки).
pub fn open_winx() {
    unsafe {
        let keys = [key_input(VK_LWIN.0, false), key_input(0x58, false), key_input(0x58, true), key_input(VK_LWIN.0, true)];
        SendInput(&keys, size_of::<INPUT>() as i32);
    }
}

fn taskbars() -> Vec<HWND> {
    let mut bars = Vec::new();
    unsafe {
        if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), None) {
            bars.push(h);
        }
        let mut after = None;
        while let Ok(h) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
            bars.push(h);
            after = Some(h);
        }
    }
    bars
}

/// Следит, где кнопки «Пуск» (на панели по центру кнопка сдвигается, когда открывают программы),
/// пока включена своя кнопка. Каждые 300 мс шлёт меню `msg` — оно двигает свои кнопки следом.
pub fn start_button_poller(main: HWND, msg: u32) {
    let main = main.0 as isize;
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Com::*;
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: Option<IUIAutomation> = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        let id = windows::Win32::System::Variant::VARIANT::from(BSTR::from("StartButton"));
        let cond = uia.as_ref().and_then(|u| u.CreatePropertyCondition(UIA_AutomationIdPropertyId, &id).ok());
        let mut cache: Vec<(isize, IUIAutomationElement)> = Vec::new();
        loop {
            if !OVERLAY.load(Ordering::Relaxed) {
                cache.clear();
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            }
            let (Some(uia), Some(cond)) = (&uia, &cond) else { return };
            let mut found = Vec::new();
            for bar in taskbars() {
                let key = bar.0 as isize;
                let mut rect = None;
                if let Some((_, el)) = cache.iter().find(|(b, _)| *b == key) {
                    rect = el.CurrentBoundingRectangle().ok();
                }
                if rect.is_none_or(|r| r.right <= r.left) {
                    cache.retain(|(b, _)| *b != key);
                    if let Ok(btn) = uia.ElementFromHandle(bar).and_then(|el| el.FindFirst(TreeScope_Descendants, cond)) {
                        rect = btn.CurrentBoundingRectangle().ok();
                        cache.push((key, btn));
                    }
                }
                if let Some(r) = rect.filter(|r| r.right > r.left && r.bottom > r.top) {
                    found.push((key, r));
                }
            }
            cache.retain(|(b, _)| found.iter().any(|(f, _)| f == b));
            if let Ok(mut g) = START_RECTS.lock() {
                *g = found.iter().map(|(_, r)| *r).collect();
            }
            if let Ok(mut g) = BARS.lock() {
                *g = found;
            }
            let _ = PostMessageW(Some(HWND(main as *mut _)), msg, WPARAM(0), LPARAM(0));
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    });
}
