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
/// Включена своя картинка кнопки «Пуск».
pub static OVERLAY: AtomicBool = AtomicBool::new(false);
/// Свои кнопки, которые сейчас действительно на экране: щелчки по ним они ловят сами.
/// Кнопка включена, но ещё не появилась (вход в Windows, перезапуск Проводника) — щелчок ловит перехват мыши.
pub static OVERLAY_SHOWN: Mutex<Vec<RECT>> = Mutex::new(Vec::new());
/// Когда перехватам последний раз приходил ввод (мс с запуска системы): по нему видно, что Windows их отключил.
static LAST_HOOK: AtomicU64 = AtomicU64::new(0);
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
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
        // При входе в Windows компьютер загружен, а перехват, который долго не отвечает, Windows отключает.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let (mut kb, mut ms) = install();
        LAST_HOOK.store(now_ms(), Ordering::Relaxed);
        SetTimer(None, 0, 3000, None);
        let fg = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(foreground), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_TIMER && msg.hwnd.is_invalid() {
                if kb.is_none() || ms.is_none() || hooks_lost() {
                    crate::log::line("перехваты мыши и клавиатуры отключились, ставлю заново");
                    remove(kb, ms);
                    (kb, ms) = install();
                    LAST_HOOK.store(now_ms(), Ordering::Relaxed);
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        remove(kb, ms);
        let _ = UnhookWinEvent(fg);
    });
}

fn install() -> (Option<HHOOK>, Option<HHOOK>) {
    unsafe {
        let hinst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok().map(HINSTANCE::from);
        (SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), hinst, 0).ok(), SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), hinst, 0).ok())
    }
}

fn remove(kb: Option<HHOOK>, ms: Option<HHOOK>) {
    for h in [kb, ms].into_iter().flatten() {
        unsafe {
            let _ = UnhookWindowsHookEx(h);
        }
    }
}

/// Ввод в Windows был, а до перехватов не дошёл: Windows молча снимает перехват, который не успел ответить.
fn hooks_lost() -> bool {
    let mut li = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if !unsafe { GetLastInputInfo(&mut li) }.as_bool() {
        return false;
    }
    // dwTime — младшие 32 бита того же счётчика.
    let behind = li.dwTime.wrapping_sub(LAST_HOOK.load(Ordering::Relaxed) as u32) as i32;
    behind > 1000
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
        LAST_HOOK.store(now_ms(), Ordering::Relaxed);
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
        LAST_HOOK.store(now_ms(), Ordering::Relaxed);
        if code == HC_ACTION as i32 {
            let m = &*(lp.0 as *const MSLLHOOKSTRUCT);
            match wp.0 as u32 {
                WM_LBUTTONDOWN if CATCH_BUTTON.load(Ordering::Relaxed) => {
                    let inside = |l: &Mutex<Vec<RECT>>| l.lock().map(|r| r.iter().any(|r| PtInRect(r, m.pt).as_bool())).unwrap_or(false);
                    let hit = inside(&START_RECTS);
                    let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
                    if hit && shift {
                        // Shift + щелчок по «Пуску» — обычный «Пуск» нарочно: запасной перехват его не закрывает.
                        ALLOW_STOCK_UNTIL.store(now_ms() + 1500, Ordering::Relaxed);
                    }
                    if hit && !shift && !mod_active() && !inside(&OVERLAY_SHOWN) && main_running() && start_on_top(m.pt) {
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

/// Под указателем действительно панель задач, а не окно или игра поверх неё.
fn start_on_top(pt: POINT) -> bool {
    unsafe {
        let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
        matches!(crate::winutil::class_of(root).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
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
    crate::log::line("открылся обычный «Пуск», заменяю своим меню");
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

/// Где Проводник через специальные возможности (UIA) показал кнопку «Пуск»: панель, место, когда (мс).
static UIA_FOUND: Mutex<Vec<(isize, RECT, u64)>> = Mutex::new(Vec::new());
/// Номер действующего потока UIA и когда он последний раз подавал признаки жизни.
static UIA_GEN: AtomicU32 = AtomicU32::new(0);
static UIA_ALIVE: AtomicU64 = AtomicU64::new(0);
/// Сколько верим найденному месту, если Проводник перестал отвечать.
const UIA_FRESH: u64 = 5000;
/// Поток UIA молчит дольше — он завис на вызове к Проводнику, нужен новый.
const UIA_STUCK: u64 = 15_000;

/// Старое окно кнопки «Пуск» внутри панели: Windows 11 держит его на том же месте, хотя рисует кнопку сама.
/// Ответа Проводника не ждёт, поэтому работает сразу при входе в Windows.
fn classic_start_rect(bar: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        let h = FindWindowExW(Some(bar), None, w!("Start"), None).ok()?;
        GetWindowRect(h, &mut r).ok()?;
    }
    valid(&r).then_some(r)
}

fn valid(r: &RECT) -> bool {
    r.right > r.left && r.bottom > r.top
}

/// Место кнопки: свежий ответ UIA, иначе старое окно кнопки (на панели по центру оно стоит не там), иначе прежний ответ.
fn choose_rect(uia: Option<(RECT, u64)>, classic: Option<RECT>, centered: bool, now: u64) -> Option<RECT> {
    match uia {
        Some((r, at)) if now.saturating_sub(at) < UIA_FRESH => Some(r),
        _ => classic.filter(|_| !centered).or(uia.map(|(r, _)| r)),
    }
}

/// Следит, где кнопки «Пуск» (на панели по центру кнопка сдвигается, когда открывают программы).
/// Работает всегда: по этим местам щелчок ловит и перехват мыши. Шлёт меню `msg`, и оно двигает свои кнопки следом.
/// Сам поток Проводника не ждёт; ждёт только отдельный поток UIA, и если тот завис, запускается новый.
pub fn start_button_poller(main: HWND, msg: u32) {
    let main = main.0 as isize;
    std::thread::spawn(move || {
        let mut seen: Vec<isize> = Vec::new();
        loop {
            let now = now_ms();
            if now.saturating_sub(UIA_ALIVE.load(Ordering::Relaxed)) > UIA_STUCK {
                UIA_ALIVE.store(now, Ordering::Relaxed);
                let id = UIA_GEN.fetch_add(1, Ordering::Relaxed) + 1;
                if id > 1 {
                    crate::log::line("поиск кнопки «Пуск» завис, запускаю заново");
                }
                std::thread::spawn(move || uia_worker(id));
            }
            let uia = UIA_FOUND.lock().map(|g| g.clone()).unwrap_or_default();
            let centered = crate::winutil::taskbar_centered();
            let mut found = Vec::new();
            for bar in taskbars() {
                let key = bar.0 as isize;
                let u = uia.iter().find(|(b, ..)| *b == key).map(|(_, r, at)| (*r, *at));
                if let Some(r) = choose_rect(u, classic_start_rect(bar), centered, now) {
                    found.push((key, r));
                }
            }
            let keys: Vec<isize> = found.iter().map(|(b, _)| *b).collect();
            if keys != seen {
                crate::log::line(&format!("кнопки «Пуск»: {:?}", found.iter().map(|(_, r)| (r.left, r.top, r.right, r.bottom)).collect::<Vec<_>>()));
                seen = keys;
            }
            if let Ok(mut g) = START_RECTS.lock() {
                *g = found.iter().map(|(_, r)| *r).collect();
            }
            if let Ok(mut g) = BARS.lock() {
                *g = found;
            }
            let on = OVERLAY.load(Ordering::Relaxed);
            if on {
                unsafe {
                    let _ = PostMessageW(Some(HWND(main as *mut _)), msg, WPARAM(0), LPARAM(0));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(if on { 250 } else { 1000 }));
        }
    });
}

/// Спрашивает у Проводника точное место кнопки. Любая ошибка — не конец: при входе в Windows Проводник
/// ещё не готов, поэтому пробуем снова и снова.
fn uia_worker(id: u32) {
    use windows::Win32::System::Com::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let prop = windows::Win32::System::Variant::VARIANT::from(BSTR::from("StartButton"));
    let mut api: Option<(IUIAutomation, IUIAutomationCondition)> = None;
    let mut cache: Vec<(isize, IUIAutomationElement)> = Vec::new();
    while UIA_GEN.load(Ordering::Relaxed) == id {
        UIA_ALIVE.store(now_ms(), Ordering::Relaxed);
        if api.is_none() {
            api = unsafe {
                CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    .and_then(|u| u.CreatePropertyCondition(UIA_AutomationIdPropertyId, &prop).map(|c| (u, c)))
                    .ok()
            };
        }
        if let Some((uia, cond)) = &api {
            for bar in taskbars() {
                let key = bar.0 as isize;
                let mut rect = cache.iter().find(|(b, _)| *b == key).and_then(|(_, el)| unsafe { el.CurrentBoundingRectangle() }.ok()).filter(valid);
                if rect.is_none() {
                    cache.retain(|(b, _)| *b != key);
                    if let Ok(btn) = unsafe { uia.ElementFromHandle(bar).and_then(|el| el.FindFirst(TreeScope_Descendants, cond)) } {
                        rect = unsafe { btn.CurrentBoundingRectangle() }.ok().filter(valid);
                        cache.push((key, btn));
                    }
                }
                if UIA_GEN.load(Ordering::Relaxed) != id {
                    return;
                }
                if let (Some(r), Ok(mut g)) = (rect, UIA_FOUND.lock()) {
                    g.retain(|(b, ..)| *b != key && unsafe { IsWindow(Some(HWND(*b as *mut _))) }.as_bool());
                    g.push((key, r, now_ms()));
                }
            }
            cache.retain(|(b, _)| unsafe { IsWindow(Some(HWND(*b as *mut _))) }.as_bool());
        }
        std::thread::sleep(std::time::Duration::from_millis(if crate::winutil::taskbar_centered() { 300 } else { 1500 }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32) -> RECT {
        RECT { left: x, top: 0, right: x + 50, bottom: 40 }
    }

    #[test]
    fn start_button_is_found_before_explorer_answers() {
        assert_eq!(choose_rect(None, Some(r(0)), false, 100), Some(r(0)));
        // По центру старое окно стоит не там: лучше подождать, чем ловить чужие щелчки.
        assert_eq!(choose_rect(None, Some(r(0)), true, 100), None);
    }

    #[test]
    fn fresh_answer_wins_and_stale_one_gives_way() {
        assert_eq!(choose_rect(Some((r(300), 1000)), Some(r(0)), true, 2000), Some(r(300)));
        assert_eq!(choose_rect(Some((r(300), 1000)), Some(r(0)), false, 60_000), Some(r(0)));
        assert_eq!(choose_rect(Some((r(300), 1000)), Some(r(0)), true, 60_000), Some(r(300)));
    }
}
