//! Оболочка Windows: объекты по имени, значки, запуск, список программ, окна выбора файлов, питание.

use crate::gfx::Bgra;
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HWND, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemServices::{SFGAO_FLAGS, SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO, SW_SHOWNORMAL};
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, w};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

/// Объект оболочки по имени: путь, `shell:Папка`, `shell:AppsFolder\…`, `::{CLSID}`, `%ПЕРЕМЕННАЯ%`.
pub fn parse_item(s: &str) -> Option<IShellItem> {
    let s = crate::config::expand_env(s.trim());
    if s.is_empty() {
        return None;
    }
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(s.as_str()), None).ok() }
}

pub fn display_name(item: &IShellItem, kind: SIGDN) -> String {
    unsafe { item.GetDisplayName(kind).map(take_pwstr).unwrap_or_default() }
}

/// Имя для подписи по умолчанию.
pub fn name_of(target: &str) -> String {
    match parse_item(target) {
        Some(i) => {
            let n = display_name(&i, SIGDN_NORMALDISPLAY);
            // Ярлык «Блокнот.lnk» показываем как «Блокнот».
            n.strip_suffix(".lnk").map(str::to_string).unwrap_or(n)
        }
        None => Path::new(target).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| target.to_string()),
    }
}

pub fn is_folder(item: &IShellItem) -> bool {
    unsafe {
        let a = item.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM).unwrap_or(SFGAO_FLAGS(0));
        // Архивы ZIP — и папка, и файл: открываем как файл.
        a.0 & SFGAO_FOLDER.0 != 0 && a.0 & SFGAO_STREAM.0 == 0
    }
}

/// Значок объекта оболочки размером `px` (без миниатюр содержимого — быстро и без скачивания из облака).
pub fn item_icon(item: &IShellItem, px: u32) -> Option<Bgra> {
    unsafe {
        let f: IShellItemImageFactory = item.cast().ok()?;
        let size = SIZE { cx: px as i32, cy: px as i32 };
        let hbmp = f.GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let img = hbitmap_to_bgra(hbmp);
        let _ = DeleteObject(hbmp.into());
        img
    }
}

/// Значок номер `index` из exe, dll или ico.
pub fn extract_icon(path: &Path, index: i32, px: u32) -> Option<Bgra> {
    let p = HSTRING::from(path.as_os_str());
    let mut large = HICON::default();
    unsafe {
        SHDefExtractIconW(&p, index, 0, Some(&mut large), None, px & 0xFFFF).ok().ok()?;
        if large.is_invalid() {
            return None;
        }
        let img = hicon_to_bgra(large);
        let _ = DestroyIcon(large);
        img
    }
}

pub fn hicon_to_bgra(icon: HICON) -> Option<Bgra> {
    unsafe {
        let mut ii = ICONINFO::default();
        GetIconInfo(icon, &mut ii).ok()?;
        let mut img = if ii.hbmColor.is_invalid() { None } else { read_dib(ii.hbmColor) };
        if let Some(img) = &mut img {
            // Старый значок без прозрачности: прозрачность берём из маски.
            if img.px.chunks_exact(4).all(|p| p[3] == 0) {
                if let Some(mask) = read_dib(ii.hbmMask) {
                    for (p, m) in img.px.chunks_exact_mut(4).zip(mask.px.chunks_exact(4)) {
                        p[3] = if m[0] == 0 { 255 } else { 0 };
                        if p[3] == 0 {
                            p[..3].fill(0);
                        }
                    }
                }
            } else {
                premultiply_if_needed(&mut img.px);
            }
        }
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask.into());
        }
        img
    }
}

pub fn hbitmap_to_bgra(hbmp: HBITMAP) -> Option<Bgra> {
    let mut img = read_dib(hbmp)?;
    if img.px.chunks_exact(4).all(|p| p[3] == 0) {
        for p in img.px.chunks_exact_mut(4) {
            p[3] = 255;
        }
    } else {
        premultiply_if_needed(&mut img.px);
    }
    Some(img)
}

/// Если где-то цвет ярче прозрачности — пиксели без премультипликации: делаем её.
fn premultiply_if_needed(px: &mut [u8]) {
    if px.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]) {
        for p in px.chunks_exact_mut(4) {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = (*c as u32 * a / 255) as u8;
            }
        }
    }
}

fn read_dib(hbmp: HBITMAP) -> Option<Bgra> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(hbmp.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void)) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(dc, hbmp, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut bmi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        (lines == h).then_some(Bgra { w: w as u32, h: h as u32, px })
    }
}

/// Запуск ярлыка, файла, программы из списка, ссылки или любого объекта оболочки.
pub fn launch(owner: HWND, target: &str, args: &str, workdir: &str, admin: bool) -> Result<(), String> {
    launch_ex(owner, target, args, workdir, admin, false)
}

/// Запуск от имени обычного пользователя, когда сам Best Start работает с правами администратора:
/// файл открывает Проводник (он без прав) — как из обычного «Пуска». Иначе игры и программы
/// унаследовали бы права администратора.
pub fn run_as_user(file: &str, args: &str, dir: &str, show: i32) -> Result<(), String> {
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::BSTR;
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER).map_err(|e| e.message())?;
        let (loc, root) = (VARIANT::from(CSIDL_DESKTOP as i32), VARIANT::default());
        let mut hwnd = 0i32;
        let disp = windows.FindWindowSW(&loc, &root, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH).map_err(|e| e.message())?;
        let sp: IServiceProvider = disp.cast().map_err(|e| e.message())?;
        let browser: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser).map_err(|e| e.message())?;
        let view = browser.QueryActiveShellView().map_err(|e| e.message())?;
        let bg: windows::Win32::System::Com::IDispatch = view.GetItemObject(SVGIO_BACKGROUND).map_err(|e| e.message())?;
        let folder_view: IShellFolderViewDual = bg.cast().map_err(|e| e.message())?;
        let app: IShellDispatch2 = folder_view.Application().map_err(|e| e.message())?.cast().map_err(|e| e.message())?;
        let v = |t: &str| if t.is_empty() { VARIANT::default() } else { VARIANT::from(BSTR::from(t)) };
        app.ShellExecute(&BSTR::from(file), &v(args), &v(dir), &VARIANT::default(), &VARIANT::from(show)).map_err(|e| e.message())
    }
}

/// `quiet` — без окна ошибки Windows (ошибку покажет само меню).
fn launch_ex(owner: HWND, target: &str, args: &str, workdir: &str, admin: bool, quiet: bool) -> Result<(), String> {
    let target_x = crate::config::expand_env(target.trim());
    let args = crate::config::expand_env(args);
    let workdir = crate::config::expand_env(workdir);
    if !admin && crate::winutil::elevated() && run_as_user(&target_x, &args, &workdir, SW_SHOWNORMAL.0).is_ok() {
        return Ok(());
    }
    let verb = if admin { w!("runas") } else { PCWSTR::null() };
    let plain = !target_x.to_lowercase().starts_with("shell:") && !target_x.starts_with("::");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_LOG_USAGE | SEE_MASK_NOASYNC,
        hwnd: owner,
        lpVerb: verb,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if quiet {
        info.fMask |= SEE_MASK_FLAG_NO_UI;
    }
    let (f, a, d) = (wide(&target_x), wide(&args), wide(&workdir));
    if !args.is_empty() {
        info.lpParameters = PCWSTR(a.as_ptr());
    }
    if !workdir.is_empty() {
        info.lpDirectory = PCWSTR(d.as_ptr());
    }
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    if plain {
        info.lpFile = PCWSTR(f.as_ptr());
    } else {
        let item = parse_item(&target_x).ok_or_else(|| crate::lang::trf("Не найден объект: {}", &[&target]))?;
        pidl = unsafe { SHGetIDListFromObject(&item) }.map_err(|e| e.message())?;
        info.fMask |= SEE_MASK_IDLIST;
        info.lpIDList = pidl as *mut c_void;
    }
    let res = unsafe { ShellExecuteExW(&mut info) };
    if !pidl.is_null() {
        unsafe { CoTaskMemFree(Some(pidl as *const c_void)) };
    }
    res.map_err(|e| e.message())
}

/// Запуск объекта оболочки напрямую (из папки-меню): работает и для виртуальных и облачных папок.
pub fn launch_item(owner: HWND, item: &IShellItem) -> Result<(), String> {
    if crate::winutil::elevated() {
        let name = display_name(item, SIGDN_DESKTOPABSOLUTEPARSING);
        if !name.is_empty() && run_as_user(&name, "", "", SW_SHOWNORMAL.0).is_ok() {
            return Ok(());
        }
    }
    unsafe {
        let pidl = SHGetIDListFromObject(item).map_err(|e| e.message())?;
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_IDLIST | SEE_MASK_FLAG_LOG_USAGE | SEE_MASK_NOASYNC,
            hwnd: owner,
            nShow: SW_SHOWNORMAL.0,
            lpIDList: pidl as *mut c_void,
            ..Default::default()
        };
        let res = ShellExecuteExW(&mut info);
        CoTaskMemFree(Some(pidl as *const c_void));
        res.map_err(|e| e.message())
    }
}

/// Текст из поиска как в окне «Выполнить»: путь, адрес, программа с параметрами.
pub fn run_text(owner: HWND, text: &str) -> Result<(), String> {
    let text = text.trim();
    if launch_ex(owner, text, "", "", false, true).is_ok() {
        return Ok(());
    }
    let (file, rest) = if let Some(stripped) = text.strip_prefix('"') {
        match stripped.find('"') {
            Some(end) => (&stripped[..end], stripped[end + 1..].trim()),
            None => (stripped, ""),
        }
    } else {
        match text.split_once(' ') {
            Some((a, b)) => (a, b.trim()),
            None => (text, ""),
        }
    };
    launch_ex(owner, file, rest, "", false, true)
}

/// Открывает Проводник с выделенным файлом.
pub fn open_location(path: &str) {
    let path = crate::config::expand_env(path);
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
}

/// Открыть адрес в браузере пользователя. Best Start работает с правами администратора, а браузер
/// должен открыться с обычными правами — как из «Пуска», через Проводник.
pub fn open_url(url: &str) {
    if crate::winutil::elevated() && run_as_user(url, "", "", 1).is_ok() {
        return;
    }
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("\"{url}\"")).spawn();
}

pub fn open_in_explorer(target: &str) {
    let item = crate::config::expand_env(target);
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("\"{item}\"")).spawn();
}

/// Программа из списка «Все приложения».
#[derive(Clone)]
pub struct App {
    pub name: String,
    pub key: String,
    /// `shell:AppsFolder\…` — так запускаются и обычные программы, и программы из Магазина.
    pub target: String,
    /// Ярлык в главном меню (для «Открыть расположение»).
    pub location: Option<String>,
    pub icon: Option<std::sync::Arc<Bgra>>,
}

/// Все программы, как в «Пуске» Windows, со значками размером `px`. Вызывается в фоновом потоке.
pub fn enum_apps(px: u32) -> Vec<App> {
    let links = start_menu_links();
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return out };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut arr = [None];
            let mut got = 0u32;
            if en.Next(&mut arr, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(item) = arr[0].take() else { break };
            let name = display_name(&item, SIGDN_NORMALDISPLAY);
            let rel = display_name(&item, SIGDN_PARENTRELATIVEPARSING);
            if name.is_empty() || rel.is_empty() {
                continue;
            }
            let key = name.to_lowercase();
            let location = links.get(&key).map(|p| p.display().to_string());
            let icon = item_icon(&item, px).map(std::sync::Arc::new);
            out.push(App { name, key, target: format!("shell:AppsFolder\\{rel}"), location, icon });
        }
    }
    out.sort_by(|a, b| natural_cmp(&a.key, &b.key));
    out.dedup_by(|a, b| a.target == b.target);
    out
}

/// Ярлыки главного меню (общего и пользователя): имя → путь.
fn start_menu_links() -> HashMap<String, PathBuf> {
    let mut map = HashMap::new();
    let roots = [
        std::env::var("ProgramData").map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs")),
        std::env::var("APPDATA").map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs")),
    ];
    fn walk(dir: &Path, depth: u32, map: &mut HashMap<String, PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 4 {
                    walk(&p, depth + 1, map);
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                if let Some(stem) = p.file_stem() {
                    map.entry(stem.to_string_lossy().to_lowercase()).or_insert(p);
                }
            }
        }
    }
    for r in roots.into_iter().flatten() {
        walk(&r, 0, &mut map);
    }
    map
}

/// Сравнение как в Проводнике: «Файл 2» раньше «Файл 10».
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (wa, wb) = (wide(a), wide(b));
    let r = unsafe { windows::Win32::UI::Shell::StrCmpLogicalW(PCWSTR(wa.as_ptr()), PCWSTR(wb.as_ptr())) };
    r.cmp(&0)
}

/// Особые папки для меню «Добавить».
pub const SPECIAL: &[(&str, &str)] = &[
    ("Папка пользователя", "%USERPROFILE%"),
    ("Документы", "shell:Personal"),
    ("Загрузки", "shell:Downloads"),
    ("Рабочий стол", "shell:Desktop"),
    ("Изображения", "shell:My Pictures"),
    ("Музыка", "shell:My Music"),
    ("Видео", "shell:My Video"),
    ("Недавние файлы", "shell:Recent"),
    ("OneDrive", "shell:OneDrive"),
    ("Этот компьютер", "shell:MyComputerFolder"),
    ("Сеть", "shell:NetworkPlacesFolder"),
    ("Корзина", "shell:RecycleBinFolder"),
    ("Панель управления", "shell:ControlPanelFolder"),
    ("Все приложения (папка)", "shell:AppsFolder"),
    ("Главное меню", "shell:Programs"),
    ("Автозагрузка", "shell:Startup"),
    ("Шрифты", "shell:Fonts"),
];

pub enum Pick {
    File,
    Folder,
    Image,
    Layout,
}

/// Системное окно выбора. Возвращает путь или имя объекта оболочки (облачные и виртуальные папки тоже).
pub fn pick(owner: HWND, what: Pick) -> Option<String> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut opts = d.GetOptions().ok()?;
        let (title, filter): (&str, Option<(&str, String)>) = match what {
            Pick::File => {
                opts |= FOS_FILEMUSTEXIST | FOS_NODEREFERENCELINKS | FOS_ALLNONSTORAGEITEMS;
                (crate::lang::tr("Ярлык: программа или файл"), None)
            }
            Pick::Folder => {
                opts |= FOS_PICKFOLDERS | FOS_ALLNONSTORAGEITEMS;
                (crate::lang::tr("Папка, которая откроется как меню"), None)
            }
            Pick::Image => {
                opts |= FOS_FILEMUSTEXIST | FOS_NODEREFERENCELINKS;
                (crate::lang::tr("Картинка для ярлыка"), Some((crate::lang::tr("Картинки и значки"), crate::images::FILTER.to_string())))
            }
            Pick::Layout => {
                opts |= FOS_FILEMUSTEXIST;
                (crate::lang::tr("Раскладка Best Start"), Some((crate::lang::tr("Раскладка (*.toml)"), "*.toml".to_string())))
            }
        };
        let _ = d.SetOptions(opts);
        let _ = d.SetTitle(&HSTRING::from(title));
        let spec_store;
        if let Some((name, spec)) = &filter {
            spec_store = (wide(name), wide(spec), wide(crate::lang::tr("Все файлы")), wide("*.*"));
            let specs = [
                COMDLG_FILTERSPEC { pszName: PCWSTR(spec_store.0.as_ptr()), pszSpec: PCWSTR(spec_store.1.as_ptr()) },
                COMDLG_FILTERSPEC { pszName: PCWSTR(spec_store.2.as_ptr()), pszSpec: PCWSTR(spec_store.3.as_ptr()) },
            ];
            let _ = d.SetFileTypes(&specs);
        }
        d.Show(Some(owner)).ok()?;
        let item = d.GetResult().ok()?;
        let fs = display_name(&item, SIGDN_FILESYSPATH);
        Some(if fs.is_empty() { display_name(&item, SIGDN_DESKTOPABSOLUTEPARSING) } else { fs })
    }
}

pub fn save_as(owner: HWND, default_name: &str) -> Option<String> {
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = d.SetTitle(&HSTRING::from(crate::lang::tr("Сохранить в файл")));
        let _ = d.SetFileName(&HSTRING::from(default_name));
        let _ = d.SetDefaultExtension(w!("toml"));
        let (n, s) = (wide(crate::lang::tr("Раскладка (*.toml)")), wide("*.toml"));
        let _ = d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) }]);
        d.Show(Some(owner)).ok()?;
        let item = d.GetResult().ok()?;
        Some(display_name(&item, SIGDN_FILESYSPATH)).filter(|s| !s.is_empty())
    }
}

/// Значок системной кнопки из программы Windows (для тех, у кого он узнаваемее значка из шрифта).
pub fn sys_icon_file(s: crate::config::Sys) -> Option<String> {
    use crate::config::Sys;
    let win = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    match s {
        Sys::Explorer => Some(format!(r"{win}\explorer.exe")),
        Sys::TaskManager => Some(format!(r"{win}\System32\Taskmgr.exe")),
        Sys::ControlPanel => Some(format!(r"{win}\System32\control.exe")),
        _ => None,
    }
}

fn spawn_hidden(exe: &str, args: &[&str]) -> Result<(), String> {
    std::process::Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Выполняет системную кнопку (кроме тех, что показывают своё меню или список).
pub fn system(owner: HWND, s: crate::config::Sys) -> Result<(), String> {
    use crate::config::Sys;
        use windows::Win32::System::Shutdown::{EWX_LOGOFF, ExitWindowsEx, LockWorkStation, SHUTDOWN_REASON};
    match s {
        Sys::Settings => launch(owner, "ms-settings:", "", "", false),
        Sys::Explorer => launch(owner, "explorer.exe", "", "", false),
        Sys::TaskManager => launch(owner, "taskmgr.exe", "", "", false),
        Sys::ControlPanel => launch(owner, "control.exe", "", "", false),
        Sys::Run => launch(owner, "shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}", "", "", false),
        Sys::Shutdown => spawn_hidden("shutdown.exe", &["/s", "/hybrid", "/t", "0"]),
        Sys::Restart => spawn_hidden("shutdown.exe", &["/r", "/t", "0"]),
        Sys::Sleep => suspend(owner, false),
        Sys::Hibernate => suspend(owner, true),
        Sys::Lock => unsafe { LockWorkStation().map_err(|e| e.message()) },
        Sys::SignOut => unsafe { ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0)).map_err(|e| e.message()) },
        Sys::AllApps | Sys::Power | Sys::WindowsStart => Ok(()),
    }
}

/// Сон и гибернация. На планшетах с современным режимом ожидания (Modern Standby) классического сна нет:
/// там, как и кнопка питания, просто гасим экран — система сама уходит в ожидание.
fn suspend(owner: HWND, hibernate: bool) -> Result<(), String> {
    use windows::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES, SetSuspendState};
    use windows::Win32::UI::WindowsAndMessaging::{SC_MONITORPOWER, SendMessageW, WM_SYSCOMMAND};
    unsafe {
        let mut caps = SYSTEM_POWER_CAPABILITIES::default();
        if !hibernate && GetPwrCapabilities(&mut caps) && caps.AoAc {
            SendMessageW(owner, WM_SYSCOMMAND, Some(windows::Win32::Foundation::WPARAM(SC_MONITORPOWER as usize)), Some(windows::Win32::Foundation::LPARAM(2)));
            return Ok(());
        }
        enable_shutdown_privilege();
        if SetSuspendState(hibernate, false, false) { Ok(()) } else { Err(windows::core::Error::from_thread().message()) }
    }
}

fn enable_shutdown_privilege() {
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token).is_err() {
            return;
        }
        let mut tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
        if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut tp.Privileges[0].Luid).is_ok() {
            tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        }
        let _ = windows::Win32::Foundation::CloseHandle(token);
    }
}
