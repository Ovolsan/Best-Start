//! Мелочи Windows: окна и процессы, передний план, панель задач, оформление окна, автозапуск, значок в трее.

use crate::gfx::Bgra;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

pub fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn exe_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().map(str::to_string)
    }
}

/// Вывести окно на передний план, даже если Windows не хочет отдавать фокус фоновой программе.
pub fn force_foreground(hwnd: HWND) {
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        // Своё нажатие (пустое отпускание Alt) делает нас «последним источником ввода» — это Windows разрешает.
        let alt = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, wScan: 0, dwFlags: KEYEVENTF_KEYUP, time: 0, dwExtraInfo: 0 } },
        };
        SendInput(&[alt], size_of::<INPUT>() as i32);
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        let fg = GetForegroundWindow();
        use windows::Win32::System::Threading::AttachThreadInput;
        let (me, other) = (windows::Win32::System::Threading::GetCurrentThreadId(), GetWindowThreadProcessId(fg, None));
        if other != 0 && other != me {
            let _ = AttachThreadInput(me, other, true);
            let _ = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(me, other, false);
        }
    }
}

fn reg_dword(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(root, key, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut size)).ok().ok()?;
    }
    Some(v)
}

/// Значки на панели задач по центру (как по умолчанию в Windows 11) или слева.
pub fn taskbar_centered() -> bool {
    reg_dword(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"), w!("TaskbarAl")).unwrap_or(1) != 0
}

/// Меню — над обычными окнами, но под окнами «поверх всех» (экранная клавиатура, плавающие панели):
/// ставим его сразу за последним видимым окном «поверх всех».
pub fn raise_keep(hwnd: HWND) {
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        let mut after = None;
        let mut w = GetTopWindow(None).ok();
        while let Some(cur) = w {
            let ex = GetWindowLongPtrW(cur, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOPMOST.0 == 0 {
                break;
            }
            if cur != hwnd && IsWindowVisible(cur).as_bool() {
                after = Some(cur);
            }
            w = GetWindow(cur, GW_HWNDNEXT).ok();
        }
        if let Some(a) = after {
            let _ = SetWindowPos(hwnd, Some(a), 0, 0, 0, 0, flags);
        }
    }
}

pub fn drop_topmost(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Монитор и его рабочая область (без панели задач).
pub fn monitor_at(pt: POINT) -> (RECT, RECT) {
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        (mi.rcMonitor, mi.rcWork)
    }
}

pub fn cursor() -> POINT {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    pt
}

/// Скрыть окно от экрана, не скрывая его для Windows: оно рисуется, но не видно.
/// Так меню показывается сразу готовым кадром, без серого прямоугольника.
pub fn cloak(hwnd: HWND, on: bool) {
    let v: i32 = on as i32;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &v as *const _ as *const _, 4);
    }
}

/// Дождаться, пока Windows выведет на экран уже нарисованный кадр.
pub fn dwm_flush() {
    unsafe {
        let _ = DwmFlush();
    }
}

/// Как Windows рисует фон под окном меню.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Backdrop {
    /// Ничего: фон рисует само меню.
    None,
    /// Полупрозрачный цвет без размытия.
    Tint(u32),
    /// Размытие (акрил) с полупрозрачным цветом поверх.
    Blur(u32),
}

/// Цвет фона для Windows: `0xAABBGGRR`.
pub fn abgr(c: [f32; 4], alpha: f32) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (b(alpha) << 24) | (b(c[2]) << 16) | (b(c[1]) << 8) | b(c[0])
}

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    color: u32,
    animation: u32,
}

#[repr(C)]
struct CompositionData {
    attrib: u32,
    data: *mut core::ffi::c_void,
    size: usize,
}

/// Размытие и прозрачность под окном (SetWindowCompositionAttribute: так же делают Start11 и Проводник).
fn set_accent(hwnd: HWND, b: Backdrop) {
    type Swca = unsafe extern "system" fn(HWND, *mut CompositionData) -> i32;
    unsafe {
        let Ok(user) = windows::Win32::System::LibraryLoader::GetModuleHandleW(w!("user32.dll")) else { return };
        let Some(f) = windows::Win32::System::LibraryLoader::GetProcAddress(user, windows::core::s!("SetWindowCompositionAttribute")) else { return };
        let f: Swca = std::mem::transmute(f);
        // 0 — выключено, 2 — полупрозрачный цвет, 4 — акрил (размытие с цветом).
        let (state, color) = match b {
            Backdrop::None => (0, 0),
            Backdrop::Tint(c) => (2, c),
            Backdrop::Blur(c) => (4, c),
        };
        let mut policy = AccentPolicy { state, flags: 2, color, animation: 0 };
        let mut data = CompositionData { attrib: 19, data: &mut policy as *mut _ as *mut _, size: size_of::<AccentPolicy>() };
        let _ = f(hwnd, &mut data);
    }
}

/// Оформление окна в Windows 11: тёмная рамка, скругления по шаблону, цвет рамки, без тени,
/// фон под окном (прозрачность и размытие).
pub fn style_window(hwnd: HWND, border: [f32; 4], backdrop: Backdrop, round: bool) {
    unsafe {
        // Без анимации появления: Windows проигрывала её с ещё не нарисованным (серым) окном.
        let off: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as *const _, 4);
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const _, 4);
        let corner = if round { DWMWCP_ROUND } else { DWMWCP_DONOTROUND };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const _, 4);
        let c = border.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32);
        let color: u32 = c[0] | (c[1] << 8) | (c[2] << 16);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &color as *const _ as *const _, 4);
        // Системную подложку Windows 11 не используем: она светло-серая и почти не размывает.
        let none = DWMSBT_NONE;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &none as *const _ as *const _, 4);
        let margins = windows::Win32::UI::Controls::MARGINS::default();
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
    set_accent(hwnd, backdrop);
}

/// Полностью прозрачное окно без рамки: видно только нарисованное в нём.
pub fn style_clear(hwnd: HWND) {
    style_window(hwnd, [0.0; 4], Backdrop::Tint(0), false);
    let none: u32 = 0xFFFF_FFFE;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &none as *const _ as *const _, 4);
    }
}

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_NAME: PCWSTR = w!("Best Start");

fn run_key_set() -> bool {
    let mut size = 0u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, RRF_RT_REG_SZ, None, None, Some(&mut size)).is_ok() }
}

/// Запуск вместе с Windows: задача планировщика «при входе» (сразу, с правами, раньше раздела Run,
/// который Windows придерживает на несколько секунд) или — без прав администратора — раздел Run.
pub fn autostart_enabled() -> bool {
    // Проверка задачи — запуск schtasks, поэтому ответ запоминаем (окно настроек рисуется часто).
    match AUTOSTART.load(std::sync::atomic::Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let on = run_key_set() || task_at_logon();
            AUTOSTART.store(if on { 2 } else { 1 }, std::sync::atomic::Ordering::Relaxed);
            on
        }
    }
}

static AUTOSTART: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_autostart(on: bool) -> Result<(), String> {
    AUTOSTART.store(0, std::sync::atomic::Ordering::Relaxed);
    if elevated() {
        // С правами: задача при входе; раздел Run больше не нужен.
        let ok = register_task_with(on);
        let _ = set_run_key(false);
        return if ok || !on { Ok(()) } else { set_run_key(true) };
    }
    set_run_key(on)
}

/// Автозапуск из раздела Run (так ставит установщик) — перенести в задачу при входе: Best Start
/// стартует сразу при входе в Windows, вместе с панелью задач, а не через несколько секунд после.
pub fn migrate_autostart() {
    if elevated() && run_key_set() && register_task_with(true) {
        let _ = set_run_key(false);
    }
    AUTOSTART.store(0, std::sync::atomic::Ordering::Relaxed);
    autostart_enabled();
}

fn set_run_key(on: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).ok().map_err(|e| e.message())?;
        let res = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = format!("\"{}\"", exe.display());
            let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2);
            RegSetValueExW(key, RUN_NAME, None, REG_SZ, Some(bytes)).ok().map_err(|e| e.message())
        } else {
            match RegDeleteValueW(key, RUN_NAME).ok() {
                Ok(()) => Ok(()),
                Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
                Err(e) => Err(e.message()),
            }
        };
        let _ = RegCloseKey(key);
        res
    }
}

/// Значок из картинки (для трея).
pub fn bgra_to_hicon(img: &Bgra) -> Option<HICON> {
    let color = crate::menus::to_hbitmap(img)?;
    unsafe {
        let mask_bits = vec![0u8; (((img.w + 15) / 16) * 2 * img.h) as usize];
        let mask = CreateBitmap(img.w as i32, img.h as i32, 1, 1, Some(mask_bits.as_ptr().cast()));
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        icon
    }
}

/// Значок программы: четыре квадрата сеткой, как «Пуск», в цвете акцента.
pub fn app_icon(px: u32, accent: [f32; 4]) -> Bgra {
    let mut out = vec![0u8; (px * px * 4) as usize];
    let c = [accent[2], accent[1], accent[0]].map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
    let gap = (px as f32 * 0.1).max(1.0);
    let cell = (px as f32 - gap) / 2.0;
    for y in 0..px {
        for x in 0..px {
            let in_cell = |v: u32| {
                let f = v as f32;
                f < cell || f >= cell + gap
            };
            if in_cell(x) && in_cell(y) {
                let i = ((y * px + x) * 4) as usize;
                // Левая верхняя клетка светлее — как в значке «Пуска».
                let light = (x as f32) < cell && (y as f32) < cell;
                let k = if light { 1.0 } else { 0.82 };
                out[i] = (c[0] as f32 * k) as u8;
                out[i + 1] = (c[1] as f32 * k) as u8;
                out[i + 2] = (c[2] as f32 * k) as u8;
                out[i + 3] = 255;
            }
        }
    }
    Bgra { w: px, h: px, px: out }
}

/// Экранная клавиатура Windows (для ввода пером и пальцем).
#[allow(non_snake_case)]
mod tip {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    #[windows::core::interface("37c994e7-432b-4834-a2f7-dce1f13b834b")]
    unsafe trait ITipInvocation: windows::core::IUnknown {
        fn Toggle(&self, hwnd: HWND) -> windows::core::HRESULT;
    }

    pub fn toggle_touch_keyboard() {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance};
        const CLSID_UIHOSTNOLAUNCH: windows::core::GUID = windows::core::GUID::from_u128(0x4ce576fa_83dc_4f88_951c_9d0782b4e376);
        unsafe {
            if let Ok(tip) = CoCreateInstance::<_, ITipInvocation>(&CLSID_UIHOSTNOLAUNCH, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER) {
                let _ = tip.Toggle(GetDesktopWindow());
                return;
            }
        }
        // Служба клавиатуры ещё не запущена — запускаем её, она сама покажет клавиатуру.
        let files = std::env::var("CommonProgramFiles").unwrap_or_else(|_| r"C:\Program Files\Common Files".into());
        let _ = std::process::Command::new(format!(r"{files}\microsoft shared\ink\TabTip.exe")).spawn();
    }
}
pub use tip::toggle_touch_keyboard;

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    callback: u32,
    added: bool,
}

impl Tray {
    pub fn new(hwnd: HWND, callback: u32, icon: HICON) -> Tray {
        let mut t = Tray { hwnd, icon, callback, added: false };
        t.add();
        t
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }

    pub fn add(&mut self) {
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        d.uCallbackMessage = self.callback;
        d.hIcon = self.icon;
        copy(&mut d.szTip, &format!("Best Start {VERSION}"));
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &d) }.as_bool();
    }

    pub fn notify(&self, title: &str, text: &str) {
        if !self.added {
            unsafe {
                MessageBoxW(Some(self.hwnd), &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONWARNING);
            }
            return;
        }
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = NIIF_WARNING;
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    pub fn remove(&mut self) {
        if self.added {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            }
            self.added = false;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
    }
}

fn copy(dst: &mut [u16], s: &str) {
    let units: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..units.len()].copy_from_slice(&units);
    dst[units.len()] = 0;
}

// --- Права администратора -------------------------------------------------------------------

/// Best Start запущен с правами администратора.
pub fn elevated() -> bool {
    use std::sync::OnceLock;
    static E: OnceLock<bool> = OnceLock::new();
    *E.get_or_init(|| unsafe {
        use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenElevation, Some(&mut e as *mut _ as *mut _), size_of::<TOKEN_ELEVATION>() as u32, &mut len).is_ok();
        let _ = CloseHandle(token);
        ok && e.TokenIsElevated != 0
    })
}

/// Имя задачи планировщика, которая запускает Best Start с правами администратора без запроса.
const TASK: &str = "Best Start";
const NO_WINDOW: u32 = 0x0800_0000;
/// Ключ, с которым программу запускает задача: второй раз права не просим (защита от зацикливания).
pub const FROM_TASK: &str = "--from-task";

/// У пользователя есть права администратора, просто программа запущена без них (обычный UAC).
fn can_elevate() -> bool {
    unsafe {
        use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType, TokenElevationTypeLimited};
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut t = TOKEN_ELEVATION_TYPE::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenElevationType, Some(&mut t as *mut _ as *mut _), size_of::<TOKEN_ELEVATION_TYPE>() as u32, &mut len).is_ok();
        let _ = CloseHandle(token);
        ok && t == TokenElevationTypeLimited
    }
}

fn schtasks(args: &[&str]) -> Option<std::process::Output> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks.exe").args(args).creation_flags(NO_WINDOW).output().ok()
}

/// Задача есть и запускает именно эту программу (архив могли перенести в другую папку).
fn task_text() -> Option<String> {
    let out = schtasks(&["/Query", "/TN", TASK, "/XML"])?;
    if !out.status.success() {
        return None;
    }
    let b = &out.stdout;
    let text = if b.len() > 1 && b.iter().skip(1).step_by(2).take(64).all(|&c| c == 0) {
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(b).into_owned()
    };
    Some(text.to_lowercase())
}

fn task_matches(exe: &std::path::Path) -> bool {
    let Some(text) = task_text() else { return false };
    text.contains(&xml_escape(&exe.display().to_string()).to_lowercase()) && text.contains(FROM_TASK)
}

/// Задача запускает Best Start при входе в Windows.
fn task_at_logon() -> bool {
    task_text().is_some_and(|t| t.contains("<logontrigger"))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Задача по требованию: этого пользователя, с наивысшими правами, без ограничения по времени
/// и без остановки от батареи (у задач по умолчанию — 3 дня и «только от сети»).
fn task_xml(exe: &std::path::Path, logon: bool) -> String {
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(d), Ok(u)) => format!("{d}\\{u}"),
        (_, Ok(u)) => u,
        _ => String::new(),
    };
    let dir = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let user = xml_escape(&user);
    // При входе — без задержки: меню готово так же быстро, как панель задач.
    let triggers = if logon { format!("<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>") } else { String::new() };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Best Start с правами администратора: меню открывается везде, и над играми и программами, запущенными от имени администратора. Запускается самим Best Start.</Description></RegistrationInfo>
  {triggers}
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>"{exe}"</Command><Arguments>{from}</Arguments><WorkingDirectory>{dir}</WorkingDirectory></Exec></Actions>
</Task>
"#,
        exe = xml_escape(&exe.display().to_string()),
        dir = xml_escape(&dir),
        from = FROM_TASK,
    )
}

/// Ключ, с которым программа запускается с правами после вопроса Windows: создать задачу и работать.
pub const REGISTER_TASK: &str = "--register-task";

/// Уже с правами: создать (или обновить) задачу планировщика для запуска без вопросов.
/// Автозапуск, который уже был (в задаче или в разделе Run), сохраняется — уже в задаче.
pub fn register_task() {
    let logon = task_at_logon() || run_key_set();
    if register_task_with(logon) && logon {
        let _ = set_run_key(false);
    }
}

fn register_task_with(logon: bool) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let path = std::env::temp_dir().join("BestStart-task.xml");
    let mut bytes = vec![0xFF, 0xFE];
    for u in task_xml(&exe, logon).encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let mut ok = false;
    if std::fs::write(&path, bytes).is_ok() {
        let p = path.display().to_string();
        ok = schtasks(&["/Create", "/F", "/TN", TASK, "/XML", &p]).is_some_and(|o| o.status.success());
        let _ = std::fs::remove_file(&path);
    }
    ok
}

/// Сама программа с правами администратора: Windows спросит разрешение от имени Best Start.
fn run_self_elevated() -> Result<(), windows::core::Error> {
    let exe = std::env::current_exe().map_err(|_| windows::core::Error::from_thread())?;
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let params: Vec<u16> = REGISTER_TASK.encode_utf16().chain(std::iter::once(0)).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

/// Как в Start11: меню всегда работает с правами администратора, иначе Windows не даёт ему открываться
/// над играми и окнами администратора. Без прав — перезапускаемся с ними через задачу планировщика
/// (без запроса). Задачи ещё нет — Windows один раз спросит разрешение, и задача создаётся.
/// `ask` — можно ли спросить (после отказа не спрашиваем при каждом запуске).
/// `Ok(true)` — копия с правами уже запускается, эту надо закрыть. `Err(true)` — разрешение не дали.
pub fn relaunch_elevated(from_task: bool, ask: bool) -> Result<bool, bool> {
    if elevated() || from_task || !can_elevate() {
        return Ok(false);
    }
    let Ok(exe) = std::env::current_exe() else { return Ok(false) };
    if task_matches(&exe) && schtasks(&["/Run", "/TN", TASK]).is_some_and(|o| o.status.success()) {
        return Ok(true);
    }
    if !ask {
        return Ok(false);
    }
    match run_self_elevated() {
        Ok(()) => Ok(true),
        // ERROR_CANCELLED — в окне Windows нажали «Нет».
        Err(e) if e.code() == windows::Win32::Foundation::ERROR_CANCELLED.to_hresult() => Err(true),
        Err(_) => Ok(false),
    }
}

/// Перезапуск: новая копия стартует через секунду, когда эта закроется, и сама попросит права.
pub fn restart_elevated() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new("cmd.exe")
        .raw_arg(format!("/c timeout /t 1 /nobreak >nul & start \"\" \"{}\"", exe.display()))
        .creation_flags(NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// --- Панель задач над полноэкранной игрой ---------------------------------------------------

/// Окно занимает весь свой монитор (игра, видео на весь экран): панель задач под ним спрятана.
pub fn fullscreen(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let class = class_of(hwnd);
    // Переключатель Alt+Tab, обзор задач, обычный «Пуск» и поиск тоже бывают во весь экран, но панель задач не прячут.
    if matches!(
        class.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "MultitaskingViewFrame" | "ForegroundStaging" | "Windows.UI.Core.CoreWindow"
    ) {
        return false;
    }
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

/// Если окно `fg` (игра на весь экран или окно без рамки) закрывает панель задач, эту панель
/// поднимаем наверх, как это делает обычный «Пуск». Возвращает поднятые панели, чтобы потом
/// вернуть их на место.
pub fn raise_taskbars(fg: HWND) -> Vec<isize> {
    if fg.is_invalid() {
        return Vec::new();
    }
    let class = class_of(fg);
    if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return Vec::new();
    }
    let mut fr = RECT::default();
    if unsafe { GetWindowRect(fg, &mut fr) }.is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    unsafe {
        let mut bars = Vec::new();
        if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), None) {
            bars.push(h);
        }
        let mut after = None;
        while let Ok(h) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
            bars.push(h);
            after = Some(h);
        }
        for bar in bars {
            let mut br = RECT::default();
            if GetWindowRect(bar, &mut br).is_err() {
                continue;
            }
            // Окно заходит на место панели задач — значит, закрывает её (обычное развёрнутое окно до неё не доходит).
            let covers = fr.left < br.right && br.left < fr.right && fr.top < br.bottom && br.top < fr.bottom;
            if covers || (fullscreen(fg) && MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)) {
                out.push(bar.0 as isize);
            }
        }
    }
    // Какие панели были опущены (не поверх всех): только их потом и опускаем обратно.
    if let Ok(mut low) = WAS_LOW.lock() {
        for &b in &out {
            let ex = unsafe { GetWindowLongW(HWND(b as *mut _), GWL_EXSTYLE) } as u32;
            if ex & WS_EX_TOPMOST.0 == 0 && !low.contains(&b) {
                low.push(b);
            }
        }
    }
    reraise_taskbars(&out, fg.0 as isize);
    out
}

static WAS_LOW: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

/// Поднять панели, если Проводник опустил их под игру. Панель, которая и так сверху, не трогаем:
/// иначе она перекрывала бы свои же списки и подсказки.
/// `false` — Проводник не дал поднять панель: SetWindowPos отвечает успехом, но панель остаётся внизу.
pub fn reraise_taskbars(bars: &[isize], game: isize) -> bool {
    let up = |bar: HWND| unsafe { GetWindowLongW(bar, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 && IsWindowVisible(bar).as_bool() && above(bar, HWND(game as *mut _)) };
    let mut refused = false;
    for &b in bars {
        let bar = HWND(b as *mut _);
        unsafe {
            if up(bar) {
                continue;
            }
            let _ = ShowWindow(bar, SW_SHOWNA);
            let _ = SetWindowPos(bar, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        refused |= !up(bar);
    }
    !refused
}

/// Окно `a` лежит выше окна `b`.
fn above(a: HWND, b: HWND) -> bool {
    let mut w = b;
    for _ in 0..4000 {
        match unsafe { GetWindow(w, GW_HWNDPREV) } {
            Ok(h) if h == a => return true,
            Ok(h) if !h.is_invalid() => w = h,
            _ => return false,
        }
    }
    false
}

/// Кто впереди после закрытия меню, открытого над игрой.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Front {
    /// Никто: фокус как раз переходит.
    Nobody,
    Game,
    /// Панель задач, её меню и списки, часы, громкость.
    Shell,
    /// Другая программа, которую открыли с панели задач.
    Other,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Linger {
    /// Панель остаётся над игрой.
    Keep,
    /// Вернулись в игру: панель — под неё.
    Lower,
    /// Открыли другую программу: дальше панелью занимается Проводник.
    Release,
}

/// Что делать с панелью задач над игрой, когда меню потеряло фокус `ms` миллисекунд назад.
/// Как у обычного «Пуска»: щелчок по панели закрывает меню, но панель остаётся, пока не вернутся в игру.
pub fn linger(front: Front, over_bar: bool, pressed: bool, ms: u64) -> Linger {
    match front {
        Front::Shell => Linger::Keep,
        Front::Nobody if ms < 3000 => Linger::Keep,
        // Меню прячется, и фокус на миг достаётся игре, а щелчок по панели ещё не закончен.
        Front::Game if over_bar && (pressed || ms < 700) => Linger::Keep,
        Front::Nobody | Front::Game => Linger::Lower,
        Front::Other => Linger::Release,
    }
}

pub fn front(game: isize) -> Front {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return Front::Nobody;
    }
    if fg.0 as isize == game {
        return Front::Game;
    }
    let exe = exe_of_pid(pid_of(fg)).unwrap_or_default().to_lowercase();
    let folder = matches!(class_of(fg).as_str(), "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW");
    match exe.as_str() {
        "explorer.exe" if !folder => Front::Shell,
        "shellexperiencehost.exe" | "shellhost.exe" | "startmenuexperiencehost.exe" | "searchhost.exe" | "textinputhost.exe" => Front::Shell,
        _ => Front::Other,
    }
}

/// Указатель над одной из этих панелей.
pub fn cursor_over(bars: &[isize]) -> bool {
    let pt = cursor();
    bars.iter().any(|&b| {
        let mut r = RECT::default();
        unsafe { GetWindowRect(HWND(b as *mut _), &mut r).is_ok() && pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom }
    })
}

pub fn mouse_pressed() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
}

/// Меню закрылось: панели, поднятые над игрой, — обратно (игра снова закроет их, как было).
pub fn lower_taskbars(bars: &[isize], game: isize) {
    let low = WAS_LOW.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default();
    // Панель, которая и так была поверх всех (обычный рабочий стол), не трогаем.
    for &b in bars.iter().filter(|b| low.contains(b)) {
        let (bar, game, flags) = (HWND(b as *mut _), HWND(game as *mut _), SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        unsafe {
            let _ = SetWindowPos(bar, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
            // Снятое «поверх всех» оставляет панель над всеми обычными окнами, и над игрой тоже: кладём её под игру.
            if GetForegroundWindow() == game && GetWindowLongW(game, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 {
                let _ = SetWindowPos(bar, Some(game), 0, 0, 0, 0, flags);
            }
        }
    }
}

/// Миллисекунды с запуска программы (точнее, чем GetTickCount: для скорости свайпа).
pub fn now_ms() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// Номер выпуска: при сборке выпуска — его тег (BEST_START_VERSION), иначе версия из Cargo.toml.
pub const VERSION: &str = match option_env!("BEST_START_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

// --- Панель задач и «грубые» окна --------------------------------------------------------
//
// Прячет панель задач под игрой не сама панель, а «диспетчер грубых окон» Проводника
// (twinui CGlobalRudeWindowManager): если самое верхнее окно на мониторе — из его списка окон
// на весь экран, панель теряет «поверх всех». Список пополняется сообщениями оболочки
// (HSHELL 0x35 — окно вошло в полноэкранный режим, 0x36 — вышло), пересчёт — по сообщениям
// оболочки, а окна со свойством NonRudeHWND он не считает. Так устроено по разбору
// RudeWindowFixer (github.com/dechamps/RudeWindowFixer); это не документировано Microsoft.
// Поэтому, пока открыто меню, игра помечается «не грубой» и выводится из списка, а после
// закрытия меню всё возвращается как было.

const NON_RUDE: PCWSTR = w!("NonRudeHWND");
const HSHELL_FULLSCREEN_ENTER: usize = 0x35;
const HSHELL_FULLSCREEN_EXIT: usize = 0x36;
const HSHELL_MONITORCHANGED: usize = 16;

fn shell_broadcast(wp: usize, lp: isize) {
    use windows::Win32::System::StationsAndDesktops::*;
    unsafe {
        let msg = RegisterWindowMessageW(w!("SHELLHOOK"));
        if msg == 0 {
            return;
        }
        let mut to = BSM_APPLICATIONS.0;
        let _ = BroadcastSystemMessageW(BSF_POSTMESSAGE | BSF_IGNORECURRENTTASK, Some(&mut to as *mut u32 as *mut BROADCAST_SYSTEM_MESSAGE_INFO), msg, WPARAM(wp), LPARAM(lp));
    }
}

/// Видимые окна во весь монитор, на котором стоит `game`. Кроме самой игры это бывают прозрачные окна
/// поверх неё (GeForce, Discord, RivaTuner, запись экрана): Проводник прячет панель задач и под ними.
fn fullscreen_around(game: HWND) -> Vec<HWND> {
    extern "system" fn each(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        let out = unsafe { &mut *(lp.0 as *mut Vec<HWND>) };
        let mut cloaked = 0u32;
        unsafe {
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            if IsWindowVisible(h).as_bool() && cloaked == 0 && !IsIconic(h).as_bool() && pid_of(h) != std::process::id() && fullscreen(h) {
                out.push(h);
            }
        }
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        let mon = MonitorFromWindow(game, MONITOR_DEFAULTTONEAREST);
        all.retain(|h| MonitorFromWindow(*h, MONITOR_DEFAULTTONEAREST) == mon);
    }
    all
}

/// Меню открывается над окном `fg` на весь экран: Проводник перестаёт прятать под ним панель задач.
/// Помеченные окна добавляются в `marked`, чтобы потом вернуть как было. Можно звать ещё раз, пока меню
/// открыто: помечает новые окна и напоминает Проводнику про старые.
pub fn taskbar_over_fullscreen(fg: HWND, marked: &mut Vec<isize>) {
    if !fullscreen(fg) {
        return;
    }
    for h in fullscreen_around(fg) {
        let key = h.0 as isize;
        unsafe {
            // Помеченное кем-то другим не трогаем и потом не снимаем.
            if !marked.contains(&key) && GetPropW(h, NON_RUDE).0.is_null() && SetPropW(h, NON_RUDE, Some(HANDLE(-1isize as *mut _))).is_ok() {
                marked.push(key);
            }
        }
    }
    for &h in marked.iter() {
        shell_broadcast(HSHELL_FULLSCREEN_EXIT, h);
    }
    shell_broadcast(HSHELL_MONITORCHANGED, 0);
}

/// Меню закрылось: окна снова «на весь экран» для Проводника, панель уходит под них.
pub fn taskbar_back(marked: &[isize]) {
    if marked.is_empty() {
        return;
    }
    for &key in marked {
        let h = HWND(key as *mut _);
        unsafe {
            if !IsWindow(Some(h)).as_bool() {
                continue;
            }
            let _ = RemovePropW(h, NON_RUDE);
        }
        if fullscreen(h) {
            shell_broadcast(HSHELL_FULLSCREEN_ENTER, key);
        }
    }
    shell_broadcast(HSHELL_MONITORCHANGED, 0);
}

/// Своё окно на весь экран (пипетка): Проводник не прячет из-за него панель задач.
pub fn mark_non_rude(h: HWND) {
    unsafe {
        let _ = SetPropW(h, NON_RUDE, Some(HANDLE(-1isize as *mut _)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taskbar_stays_over_game_while_it_is_used() {
        // Щелчок по панели: фокус у неё, у её списка (ПКМ) или ещё ни у кого.
        assert_eq!(linger(Front::Shell, true, true, 0), Linger::Keep);
        assert_eq!(linger(Front::Shell, false, false, 60_000), Linger::Keep);
        assert_eq!(linger(Front::Nobody, true, false, 100), Linger::Keep);
        // Фокус на миг вернулся игре, а кнопка мыши ещё нажата над панелью.
        assert_eq!(linger(Front::Game, true, true, 5000), Linger::Keep);
        assert_eq!(linger(Front::Game, true, false, 100), Linger::Keep);
    }

    #[test]
    fn taskbar_goes_away_after_returning_to_game() {
        assert_eq!(linger(Front::Game, false, true, 0), Linger::Lower);
        assert_eq!(linger(Front::Game, true, false, 800), Linger::Lower);
        assert_eq!(linger(Front::Nobody, false, false, 3000), Linger::Lower);
        assert_eq!(linger(Front::Other, true, false, 100), Linger::Release);
    }
}
