//! Мелочи Windows: окна и процессы, передний план, панель задач, оформление окна, автозапуск, значок в трее.

use crate::gfx::Bgra;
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

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_NAME: PCWSTR = w!("Best Start");

/// Запуск вместе с Windows (раздел Run пользователя: права администратора не нужны).
pub fn autostart_enabled() -> bool {
    let mut size = 0u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, RRF_RT_REG_SZ, None, None, Some(&mut size)).is_ok() }
}

pub fn set_autostart(on: bool) -> Result<(), String> {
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
        copy(&mut d.szTip, "Best Start");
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

/// Имя задачи планировщика, которая запускает Best Start с правами администратора при входе в Windows.
const TASK: &str = "Best Start";
const NO_WINDOW: u32 = 0x0800_0000;

/// Есть ли задача запуска с правами администратора (запоминается: проверка запускает schtasks).
pub fn admin_task(refresh: bool) -> bool {
    use std::os::windows::process::CommandExt;
    use std::sync::atomic::{AtomicU8, Ordering};
    static STATE: AtomicU8 = AtomicU8::new(2);
    if refresh || STATE.load(Ordering::Relaxed) == 2 {
        let ok = std::process::Command::new("schtasks.exe").args(["/Query", "/TN", TASK]).creation_flags(NO_WINDOW).output().is_ok_and(|o| o.status.success());
        STATE.store(ok as u8, Ordering::Relaxed);
    }
    STATE.load(Ordering::Relaxed) == 1
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Описание задачи: при входе этого пользователя, с наивысшими правами, без ограничения по времени
/// и без остановки от батареи (у задач по умолчанию — 3 дня и «только от сети»).
fn task_xml(exe: &std::path::Path) -> String {
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(d), Ok(u)) => format!("{d}\\{u}"),
        (_, Ok(u)) => u,
        _ => String::new(),
    };
    let dir = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let user = xml_escape(&user);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Best Start с правами администратора при входе в Windows: меню открывается и над играми и программами, запущенными от имени администратора.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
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
  <Actions Context="Author"><Exec><Command>"{exe}"</Command><WorkingDirectory>{dir}</WorkingDirectory></Exec></Actions>
</Task>
"#,
        exe = xml_escape(&exe.display().to_string()),
        dir = xml_escape(&dir),
    )
}

/// Команда в окне консоли с правами администратора (Windows один раз спросит разрешение).
fn run_elevated_cmd(cmd: &str) -> Result<(), String> {
    let params: Vec<u16> = format!("/c {cmd}").encode_utf16().chain(std::iter::once(0)).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: w!("cmd.exe"),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| e.message())?;
        // Ждём, пока команда выполнится (при включении она закроет и этот экземпляр).
        if !info.hProcess.is_invalid() {
            let _ = windows::Win32::System::Threading::WaitForSingleObject(info.hProcess, 15_000);
            let _ = CloseHandle(info.hProcess);
        }
    }
    Ok(())
}

/// Включить: задача в планировщике, обычный автозапуск убрать, Best Start перезапустить уже с правами.
/// Выключить: задачу удалить, вернуть обычный автозапуск и перезапуститься без прав.
/// Возвращает `true`, если Best Start сейчас перезапустится (и этот экземпляр надо закрыть).
pub fn set_admin_mode(on: bool) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if on {
        let path = std::env::temp_dir().join("BestStart-task.xml");
        let mut bytes = vec![0xFF, 0xFE];
        for u in task_xml(&exe).encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let cmd = format!(
            "schtasks /Create /F /TN \"{TASK}\" /XML \"{}\" && (reg delete \"HKCU\\{}\" /v \"Best Start\" /f >nul 2>&1 & taskkill /f /im BestStart.exe >nul 2>&1 & schtasks /Run /TN \"{TASK}\")",
            path.display(),
            r"Software\Microsoft\Windows\CurrentVersion\Run"
        );
        run_elevated_cmd(&cmd)?;
        admin_task(true);
        Ok(false)
    } else {
        run_elevated_cmd(&format!("schtasks /Delete /F /TN \"{TASK}\""))?;
        set_autostart(true)?;
        admin_task(true);
        if elevated() {
            // Перезапуск без прав: через Проводник, после того как этот экземпляр закроется.
            let start = format!("/c timeout /t 2 /nobreak >nul & start \"\" \"{}\"", exe.display());
            crate::shell::run_as_user("cmd.exe", &start, "", SW_HIDE.0)?;
            return Ok(true);
        }
        Ok(false)
    }
}

// --- Панель задач над полноэкранной игрой ---------------------------------------------------

/// Окно занимает весь свой монитор (игра, видео на весь экран): панель задач под ним спрятана.
fn fullscreen(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let class = class_of(hwnd);
    if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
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

/// Если на экране игра на весь экран, панель задач на её мониторе поднимаем наверх, как это делает
/// обычный «Пуск». Возвращает поднятые панели, чтобы потом вернуть их на место.
pub fn raise_taskbars() -> Vec<isize> {
    let fg = unsafe { GetForegroundWindow() };
    if !fullscreen(fg) {
        return Vec::new();
    }
    let mon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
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
            if MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST) == mon {
                let _ = SetWindowPos(bar, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                out.push(bar.0 as isize);
            }
        }
    }
    out
}

/// Меню закрылось: панели, поднятые над игрой, — обратно (игра снова закроет их, как было).
pub fn lower_taskbars(bars: &[isize]) {
    for &b in bars {
        unsafe {
            let _ = SetWindowPos(HWND(b as *mut _), Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}
