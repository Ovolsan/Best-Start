//! Приложение: окно меню, ввод (мышь, палец, перо, клавиатура), правка раскладки, команды.
//!
//! Всё работает в одном потоке. Окно создаётся при запуске и прячется, поэтому открывается сразу.
//! Обработчики берут состояние через `with_app`; меню и окна выбора файлов, у которых свой цикл
//! сообщений, показываются вне этого заимствования (через WM_APP_POPUP).

use crate::field::Field;
use crate::config::{self, Backdrop, Fit, Flow, FolderOpen, Item, Kind, LabelPos, Layout, Place, State, Sys};
use crate::gfx::{Gfx, Rect, Target};
use crate::hooks;
use crate::menus::{self, Choice, Entry as M};
use crate::shell::{self, Pick};
use crate::view::{Entry, ListGeo};
use crate::winutil::{self, Tray};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{ValidateRect, BeginPaint, EndPaint, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, PAINTSTRUCT, ScreenToClient};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::{EnableMouseInPointer, GetPointerInfo, GetPointerType, POINTER_INFO};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

pub const MAIN_CLASS: PCWSTR = w!("BestStart.Main");
const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_APPS: u32 = WM_APP + 2;
pub const WM_APP_SHOW: u32 = WM_APP + 3;
const WM_APP_POPUP: u32 = WM_APP + 4;
pub const WM_APP_EDIT: u32 = WM_APP + 5;

const TIMER_HOLD: usize = 1;
const TIMER_TOAST: usize = 2;
/// Список программ пришёл, пока открыто меню или идёт нажатие: применить чуть позже.
const TIMER_APPS: usize = 3;
pub(crate) const TIMER_DEACT: usize = 4;
const TIMER_KEEP: usize = 5;
const TIMER_WARM: usize = 6;
const TIMER_FLING: usize = 7;
const TIMER_RAISE: usize = 9;
/// Пока меню рисуется в неподвижном окне: не прервалось ли нажатие.
pub(crate) const TIMER_STAGE: usize = 10;
const WM_APP_CARET: u32 = WM_APP + 21;
/// WM_ACTIVATE пришёл, когда состояние было занято: проверить фокус ещё раз.
const WM_APP_DEACTIVATE: u32 = WM_APP + 6;
/// Значок в трее: показать всегда (не переключать).
const FROM_TRAY: usize = 4;

const WM_TABLET_QUERYSYSTEMGESTURESTATUS: u32 = 0x02CC;
/// Отключить «зажатие = правый клик» и флики: долгое касание обрабатываем сами.
const TABLET_FLAGS: isize = 0x0000_0001 | 0x0000_0008 | 0x0000_0010 | 0x0001_0000 | 0x0008_0000 | 0x0010_0000;
const PF_INCONTACT: u32 = 0x4;
const PF_FIRSTBUTTON: u32 = 0x10;
const PF_SECONDBUTTON: u32 = 0x20;
const PF_CANCELED: u32 = 0x8000;
const PT_MOUSE: i32 = 4;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// Список программ из фонового потока.
static APPS_RESULT: Mutex<Option<Vec<shell::App>>> = Mutex::new(None);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub(crate) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

pub fn fatal(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Best Start"), MB_OK | MB_ICONERROR);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ListSrc {
    Overlay,
    Item(usize),
}

pub enum Drag {
    None,
    /// Перенос ярлыка (и того, что внутри группы).
    Move(Vec<(usize, f32, f32)>),
    Resize(f32, f32),
    Label(f32, f32),
    /// Край меню: биты 1 — слева, 2 — сверху, 4 — справа, 8 — снизу.
    Edge(u8, f32, f32),
    Scroll(ListSrc, f32),
    /// Программу из списка тащат на поле.
    Pin { x: f32, y: f32, app: usize },
}

pub struct Press {
    pub id: u32,
    pub item: Option<usize>,
    pub list: Option<(ListSrc, usize)>,
    pub drag: Drag,
    pub start: (f32, f32),
    pub mouse: bool,
    pub moved: bool,
    pub undo_saved: bool,
    /// Правая кнопка мыши или кнопка на пере: меню на отпускании.
    pub right: bool,
    /// Точка нажатия на экране: окно меню само двигается, когда тащат его край.
    pub screen: POINT,
}

/// Команды из окна настроек, которым нужно системное окно (выбор файла) или Проводник.
pub enum PanelCmd {
    StartButton,
    Background,
    StartFolder,
    /// Сохранить в файл: только раскладку (страницы) или всё (раскладку, настройки, цвета).
    Export(bool),
    Import,
    Folder,
}

pub struct Input {
    pub title: String,
    pub field: Field,
    pub hint: String,
    pub what: InputFor,
}

#[derive(Clone, Copy)]
pub enum InputFor {
    Rename(usize),
    Args(usize),
    Target(usize),
    MenuSize,
    Accent,
    Font,
    PageName,
    LabelSize,
}

enum Popup {
    Menu { pt: POINT, items: Vec<M>, ctx: Ctx },
    Pick { what: PickFor },
    Export(bool),
}

#[derive(Clone, Copy)]
enum Ctx {
    Item(usize),
    App(usize),
    Empty(f32, f32),
    Power,
    Tray,
}

#[derive(Clone, Copy)]
enum PickFor {
    Shortcut(f32, f32),
    Folder(f32, f32),
    Image(usize),
    Import,
    /// Картинка кнопки «Пуск».
    StartButton,
    /// Картинка на фоне поля.
    Background,
}

pub struct App {
    pub(crate) hwnd: HWND,
    pub(crate) dir: PathBuf,
    pub(crate) layout: Layout,
    pub(crate) state: State,
    pub(crate) gfx: Gfx,
    pub(crate) target: Option<Target>,
    pub(crate) apps: Vec<shell::App>,
    pub(crate) apps_loading: bool,
    apps_time: Option<Instant>,
    pub(crate) names: RefCell<HashMap<String, String>>,
    pub(crate) visible: bool,
    pub(crate) page: usize,
    pub(crate) scale: f32,
    size_px: (i32, i32),
    pub(crate) edit: bool,
    pub(crate) search: Field,
    /// Открыта сетка букв поверх списка (по щелчку на букву).
    pub(crate) alphabet: Option<ListSrc>,
    pub(crate) overlay_apps: bool,
    pub(crate) hover: Option<usize>,
    pub(crate) hover_list: Option<(ListSrc, usize)>,
    pub(crate) press: Option<Press>,
    pub(crate) sel: Option<usize>,
    pub(crate) kb: usize,
    pub(crate) scroll: HashMap<ListSrc, f32>,
    pub(crate) undo: Vec<Layout>,
    pub(crate) input: Option<Input>,
    pub(crate) picker: Option<crate::picker::Picker>,
    pub(crate) folder: Option<crate::folderview::FolderView>,
    pub(crate) toast: Option<(String, Instant)>,
    popup: Option<Popup>,
    pub(crate) modal: u32,
    pub(crate) panel: Option<crate::settings::Panel>,
    hidden_at: Option<Instant>,
    tray: Option<Tray>,
    tray_icon: HICON,
    _allow_event: Option<HANDLE>,
    /// Последняя точка указателя на экране (у пера и пальца системный курсор может отставать).
    ptr_screen: POINT,
    /// Где был указатель, когда меню открыли: от этого зависят монитор и место меню.
    pub(crate) opened_at: POINT,
    /// Неподвижное окно, в котором меню рисуется, пока его растягивают.
    pub(crate) stage: Option<crate::stage::Stage>,
    /// «Не закрывать после запуска»: до этого времени меню возвращает себе фокус у только что запущенной программы.
    keep_until: Option<Instant>,
    /// Закрыть ли меню после этого запуска: правило ярлыка, группы или списка, с которого запускают.
    pub(crate) close_hint: Option<bool>,
    /// Панели задач, поднятые над игрой на весь экран, пока открыто меню.
    pub(crate) raised_bars: Vec<isize>,
    /// Окна, у которых фокус уже забирали (по одному разу на окно).
    reclaimed: Vec<isize>,
    /// После замены открывшегося обычного «Пуска» наш же Esc не должен закрыть меню.
    ignore_esc_until: Option<Instant>,
    /// Прокрутка списка по инерции после свайпа: какой список, скорость, время прошлого кадра.
    fling: Option<(ListSrc, crate::geom::Fling, f64)>,
    fling_track: crate::geom::Fling,
    /// Своя кнопка «Пуск» на каждой панели задач.
    pub(crate) start_btns: Vec<crate::startbtn::Btn>,
    pub(crate) start_img: Option<(String, crate::gfx::Bgra)>,
    /// До этого времени (мс, winutil::now_ms) уход фокуса не закрывает меню.
    pub(crate) focus_grace_until: f64,
    /// Окна на весь экран (игра и оверлеи над ней), которые на время меню пометили для Проводника «не на весь экран».
    rude: Vec<isize>,
    /// Раскладка не поместилась на экран: какой её показали и какая она на самом деле.
    fitted: Option<(config::Geometry, config::Geometry)>,
    /// Окно, над которым подняты панели задач.
    raised_over: isize,
    /// Меню закрылось от щелчка мимо: панели задач пока остаются над игрой (с какого времени).
    linger: Option<Instant>,
    /// Сколько раз подождали, пока Windows решит, кому отдать фокус.
    focus_wait: u32,
    /// Плашка «Поддержать автора».
    pub(crate) support: Option<crate::support::Banner>,
}

/// Уже запущено: повторный запуск открывает меню (можно закрепить программу на панели задач).
unsafe fn already_running(edit: bool) -> windows::core::Result<Option<HANDLE>> {
    unsafe {
        let instance = CreateMutexW(None, false, w!("Local\\BestStart.Instance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(instance);
            if let Ok(main) = FindWindowW(MAIN_CLASS, None) {
                let _ = AllowSetForegroundWindow(winutil::pid_of(main));
                let _ = PostMessageW(Some(main), if edit { WM_APP_EDIT } else { WM_APP_SHOW }, WPARAM(0), LPARAM(0));
            }
            return Ok(None);
        }
        Ok(Some(instance))
    }
}

/// Указатель над краем меню (см. `App::edge_at`).
fn edge_cursor(e: u8) -> PCWSTR {
    match e {
        1 | 4 => IDC_SIZEWE,
        2 | 8 => IDC_SIZENS,
        3 | 12 => IDC_SIZENWSE,
        6 | 9 => IDC_SIZENESW,
        _ => IDC_ARROW,
    }
}

pub fn run(dir: PathBuf, edit: bool, from_task: bool) -> windows::core::Result<()> {
    unsafe {
        let Some(instance) = already_running(edit)? else { return Ok(()) };
        // Как в Start11 — всегда с правами администратора: перезапуск через задачу планировщика.
        // На время перезапуска «уже запущено» снимаем, чтобы копия с правами смогла стартовать.
        let declined = dir.join("no-admin");
        if !winutil::elevated() && !from_task {
            let _ = CloseHandle(instance);
            match winutil::relaunch_elevated(from_task, !declined.exists()) {
                Ok(true) => {
                    // Ждём, пока появится меню с правами; не появилось — работаем сами, без прав.
                    for _ in 0..50 {
                        if FindWindowW(MAIN_CLASS, None).is_ok() {
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                Ok(false) => {}
                Err(_) => {
                    let _ = std::fs::write(&declined, crate::lang::tr("Windows не дал прав администратора; Best Start работает без них.\n"));
                }
            }
            if already_running(edit)?.is_none() {
                return Ok(());
            }
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = EnableMouseInPointer(true);
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            // Без CS_DROPSHADOW: у меню не должно быть тени.
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: MAIN_CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let wc2 = WNDCLASSEXW { lpfnWndProc: Some(crate::settings::wnd_proc), lpszClassName: crate::settings::CLASS, ..wc };
        if RegisterClassExW(&wc2) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let wc3 = WNDCLASSEXW { lpfnWndProc: Some(crate::folderview::wnd_proc), lpszClassName: crate::folderview::CLASS, ..wc };
        if RegisterClassExW(&wc3) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let wc4 = WNDCLASSEXW { lpfnWndProc: Some(crate::picker::wnd_proc), lpszClassName: crate::picker::CLASS, ..wc };
        let wc5 = WNDCLASSEXW { lpfnWndProc: Some(crate::picker::drop_proc), lpszClassName: crate::picker::DROP_CLASS, hCursor: LoadCursorW(None, IDC_CROSS)?, ..wc };
        let wc6 = WNDCLASSEXW { lpfnWndProc: Some(crate::startbtn::wnd_proc), lpszClassName: crate::startbtn::CLASS, ..wc };
        let wc7 = WNDCLASSEXW { lpfnWndProc: Some(crate::support::wnd_proc), lpszClassName: crate::support::CLASS, ..wc };
        if RegisterClassExW(&wc4) == 0 || RegisterClassExW(&wc5) == 0 || RegisterClassExW(&wc6) == 0 || RegisterClassExW(&wc7) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let wc8 = WNDCLASSEXW { lpfnWndProc: Some(crate::stage::wnd_proc), lpszClassName: crate::stage::CLASS, ..wc };
        RegisterClassExW(&wc8);
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, MAIN_CLASS, w!("Best Start"), WS_POPUP, 0, 0, 720, 640, None, None, Some(hinst), None)?;
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
        DragAcceptFiles(hwnd, true);
        // Сообщения от Проводника и мода доходят, даже если Best Start запущен от администратора.
        for m in [hooks::toggle_message(), taskbar_created, WM_DROPFILES, WM_COPYDATA, 0x0049, WM_APP_SHOW, WM_APP_EDIT] {
            let _ = ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, None);
        }
        // Событие, по которому мод Windhawk один раз пропускает обычный «Пуск» (пункт «Пуск Windows»).
        let allow = CreateEventW(None, false, false, &HSTRING::from(hooks::ALLOW_EVENT)).ok();
        menus::enable_dark(true);

        let app = App::new(hwnd, dir, allow)?;
        APP.with(|c| *c.borrow_mut() = Some(app));
        hooks::start(hwnd);
        crate::view::caret_thread(hwnd, WM_APP_CARET);
        // Автозапуск через раздел Run (так ставит установщик) — в задачу при входе: запуск сразу при входе.
        std::thread::spawn(winutil::migrate_autostart);
        hooks::start_button_poller(hwnd, crate::startbtn::WM_APP_BARS);
        with_app(|a| {
            a.apply_settings();
            a.load_apps();
            let _ = SetTimer(Some(a.hwnd), TIMER_WARM, 400, None);
            if edit {
                a.show();
                a.set_edit(true);
            }
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|c| c.borrow_mut().take());
    }
    Ok(())
}

impl App {
    fn new(hwnd: HWND, dir: PathBuf, allow: Option<HANDLE>) -> windows::core::Result<App> {
        let (layout, err) = config::load(&dir);
        let state = config::load_state(&dir);
        let gfx = Gfx::new(&layout.settings.font)?;
        let target = Target::new(&gfx, hwnd, 1, 1, 96.0).ok();
        let accent = view_accent(&layout);
        let tray_icon = winutil::bgra_to_hicon(&winutil::app_icon(32, accent)).unwrap_or_default();
        let page = state.page.min(layout.pages.len().saturating_sub(1));
        let mut app = App {
            hwnd,
            dir,
            layout,
            state,
            gfx,
            target,
            apps: Vec::new(),
            apps_loading: false,
            apps_time: None,
            names: RefCell::default(),
            visible: false,
            page,
            scale: 1.0,
            size_px: (0, 0),
            edit: false,
            search: Field::default(),
            alphabet: None,
            overlay_apps: false,
            hover: None,
            hover_list: None,
            press: None,
            sel: None,
            kb: 0,
            scroll: HashMap::new(),
            undo: Vec::new(),
            folder: None,
            picker: None,
            input: None,
            toast: None,
            popup: None,
            modal: 0,
            panel: None,
            hidden_at: None,
            tray: None,
            tray_icon,
            _allow_event: allow,
            ptr_screen: POINT::default(),
            opened_at: winutil::cursor(),
            stage: None,
            keep_until: None,
            close_hint: None,
            raised_bars: Vec::new(),
            reclaimed: Vec::new(),
            ignore_esc_until: None,
            fling: None,
            fling_track: Default::default(),
            start_btns: Vec::new(),
            start_img: None,
            focus_grace_until: 0.0,
            rude: Vec::new(),
            fitted: None,
            raised_over: 0,
            linger: None,
            focus_wait: 0,
            support: None,
        };
        if !config::layout_path(&app.dir).exists() {
            app.save();
        }
        if let Some(e) = err {
            app.notify(&crate::lang::trf("Файл раскладки испорчен, открыта раскладка по умолчанию. Копия — layout.broken.toml.\n{}", &[&e]));
        }
        Ok(app)
    }

    pub(crate) fn items(&self) -> &Vec<Item> {
        &self.layout.pages[self.page].items
    }

    pub(crate) fn items_mut(&mut self) -> &mut Vec<Item> {
        &mut self.layout.pages[self.page].items
    }

    pub(crate) fn apply_settings(&mut self) {
        crate::lang::set(&self.layout.settings.lang);
        self.start_buttons_update();
        let s = &self.layout.settings;
        // Клавиша Win и кнопка «Пуск» открывают это меню всегда: это замена «Пуска», а не дополнение.
        hooks::CATCH_WIN.store(true, Ordering::Relaxed);
        hooks::CATCH_BUTTON.store(true, Ordering::Relaxed);
        self.gfx.set_font(&s.font);
        let want_tray = s.tray_icon;
        if want_tray && self.tray.is_none() {
            self.tray = Some(Tray::new(self.hwnd, WM_APP_TRAY, self.tray_icon));
        } else if !want_tray {
            self.tray = None;
        }
        let th = self.th();
        // Непрозрачность — только у фона: значки и подписи остаются чёткими. Размытый фон — акрил Windows.
        let alpha = s.opacity as f32 / 255.0;
        let backdrop = if self.blurred() {
            winutil::Backdrop::Blur(winutil::abgr(th.bg, alpha))
        } else if s.opacity < 255 {
            winutil::Backdrop::Tint(winutil::abgr(th.bg, alpha))
        } else {
            winutil::Backdrop::None
        };
        let round = s.style.round_window();
        winutil::style_window(self.hwnd, th.line, backdrop, round);
        unsafe {
            // Раньше прозрачность делалась прозрачностью всего окна — с ней размытие не работает.
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED.0 as isize != 0 {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
            }
        }
    }

    fn notify(&mut self, text: &str) {
        match &self.tray {
            Some(t) if !self.visible => t.notify("Best Start", text),
            _ if self.visible => self.toast(text),
            _ => fatal(text),
        }
    }

    pub(crate) fn toast(&mut self, text: &str) {
        self.toast = Some((text.to_string(), Instant::now()));
        unsafe { SetTimer(Some(self.hwnd), TIMER_TOAST, 4000, None) };
        self.render();
    }

    // --- Список программ -------------------------------------------------------------------

    fn load_apps(&mut self) {
        if self.apps_loading {
            return;
        }
        self.apps_loading = true;
        let px = ((32.0 * self.scale.max(1.0)) / 8.0).ceil() as u32 * 8;
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let apps = shell::enum_apps(px);
            if let Ok(mut g) = APPS_RESULT.lock() {
                *g = Some(apps);
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP_APPS, WPARAM(0), LPARAM(0));
            }
        });
    }

    /// Отпустить текущее нажатие: раскладка меняется, и номера ярлыков в нём устарели.
    pub(crate) fn stop_fling(&mut self) {
        self.fling_track.stop();
        if self.fling.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_FLING);
            }
        }
    }

    fn fling_tick(&mut self) {
        let Some((src, mut f, t0)) = self.fling.take() else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_FLING);
            }
            return;
        };
        let t = winutil::now_ms();
        let d = f.step((t - t0) as f32);
        let cur = self.scroll.get(&src).copied().unwrap_or(0.0);
        self.scroll.insert(src, (cur + d).max(0.0));
        let mut at_end = cur + d <= 0.0;
        if let Some((geo, _)) = self.list_geo(src) {
            at_end |= geo.scroll >= geo.max_scroll() && d > 0.0;
            self.scroll.insert(src, geo.scroll);
        }
        if f.active() && !at_end && self.visible {
            self.fling = Some((src, f, t));
        } else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_FLING);
            }
        }
        self.render();
    }

    fn cancel_press(&mut self) {
        if self.press.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
                let _ = KillTimer(Some(self.hwnd), TIMER_HOLD);
            }
        }
    }

    fn apps_loaded(&mut self) {
        if self.modal > 0 || self.press.is_some() {
            // Номера программ в открытом меню или в перетаскивании не должны поменяться под рукой.
            unsafe { SetTimer(Some(self.hwnd), TIMER_APPS, 400, None) };
            return;
        }
        self.apps_loading = false;
        if let Some(apps) = APPS_RESULT.lock().ok().and_then(|mut g| g.take()) {
            self.apps = apps;
            self.apps_time = Some(Instant::now());
            if let Some(t) = &self.target {
                t.forget("app:");
            }
            self.render();
        }
    }

    // --- Показ и размещение ----------------------------------------------------------------

    /// Раскладка — снова полного размера, если под прошлый экран её пришлось уменьшить.
    fn unfit(&mut self) {
        if let Some((fit, full)) = self.fitted.take() {
            if config::Geometry::of(&self.layout) == fit {
                full.apply(&mut self.layout);
            }
        }
    }

    /// Самое большое меню на экране с рабочей областью `work`, в точках раскладки.
    fn screen_limit(&self, work: &RECT) -> (f32, f32) {
        let margin = (self.layout.settings.margin * self.scale).round() as i32;
        let fit = |px: i32, least: f32| ((px - 2 * margin) as f32 / self.scale).floor().max(least);
        (fit(work.right - work.left, 240.0), fit(work.bottom - work.top, 200.0))
    }

    pub(crate) fn place(&mut self) -> (i32, i32, i32, i32) {
        let s = &self.layout.settings;
        // Открытое меню остаётся там, где его открыли, куда бы ни ушёл указатель, пока меняют размер.
        let pt = self.opened_at;
        let (mon, work) = winutil::monitor_at(pt);
        let dpi = unsafe {
            let m = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let (mut x, mut y) = (96u32, 96u32);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            x
        };
        self.scale = dpi as f32 / 96.0;
        let k = self.scale;
        let margin = (s.margin * k).round() as i32;
        let (ww, wh) = (work.right - work.left, work.bottom - work.top);
        // Меню не больше экрана: иначе «Готово», края и точки страниц окажутся за его пределами. Ярлыки — тоже
        // на экране. Прежние места помним: на большом экране всё вернётся.
        let (max_w, max_h) = self.screen_limit(&work);
        let full = config::Geometry::of(&self.layout);
        config::fit_screen(&mut self.layout, max_w, max_h);
        let fit = config::Geometry::of(&self.layout);
        if fit != full {
            self.fitted = Some((fit, full));
        }
        let s = &self.layout.settings;
        let w = ((s.width * k).round() as i32).clamp(200, (ww - 2 * margin).max(200));
        let h = ((s.height * k).round() as i32).clamp(160, (wh - 2 * margin).max(160));
        let (x, y) = self.corner(&mon, &work, w as f32, h as f32);
        (x.floor() as i32, y.floor() as i32, w, h)
    }

    /// Левый верхний угол меню размером `w`×`h` на экране (всё в точках экрана).
    fn corner(&self, mon: &RECT, work: &RECT, w: f32, h: f32) -> (f32, f32) {
        let s = &self.layout.settings;
        let sides = |r: &RECT| [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
        let cursor = (self.opened_at.x as f32, self.opened_at.y as f32);
        config::corner(s.place, sides(mon), sides(work), (s.margin * self.scale).round(), winutil::taskbar_centered(), cursor, (w, h))
    }

    /// Насколько сдвинется каждый край меню размером `w`×`h`, если оно вырастет на точку (см. `config::shares`).
    fn edge_shares(&self, w: f32, h: f32) -> [f32; 4] {
        let (mon, work) = winutil::monitor_at(self.opened_at);
        let k = self.scale;
        config::shares((w, h), |w, h| {
            let (x, y) = self.corner(&mon, &work, w * k, h * k);
            (x / k, y / k)
        })
    }

    /// Края, за которые можно тянуть. Край у панели задач или у границы экрана закреплён: вместо него
    /// двигался бы противоположный.
    pub(crate) fn free_edges(&self) -> u8 {
        let s = &self.layout.settings;
        self.edge_shares(s.width, s.height).iter().enumerate().filter(|(_, v)| **v > 0.0).map(|(i, _)| 1 << i).sum()
    }

    /// Меняет размер меню, не двигая ярлыки на экране.
    pub(crate) fn resize_menu(&mut self, w: f32, h: f32) {
        let (mon, work) = winutil::monitor_at(self.opened_at);
        let (k, most) = (self.scale, self.screen_limit(&work));
        let mut l = std::mem::take(&mut self.layout);
        // Место меню зависит от настроек, а не от ярлыков.
        self.layout.settings = l.settings.clone();
        config::resize(&mut l, (w, h), most, |w, h| {
            let (x, y) = self.corner(&mon, &work, w * k, h * k);
            (x / k, y / k)
        });
        self.layout = l;
    }

    fn show(&mut self) {
        self.press = None;
        self.unfit();
        self.opened_at = winutil::cursor();
        let (x, y, w, h) = self.place();
        self.size_px = (w, h);
        self.search.clear();
        self.overlay_apps = false;
        self.close_hint = None;
        self.kb = 0;
        self.hover = None;
        self.hover_list = None;
        if let Some(t) = &self.target {
            t.resize(w as u32, h as u32, 96.0 * self.scale);
        }
        // Окно показываем невидимым, рисуем кадр и только потом открываем глазу:
        // первый же видимый кадр — готовое меню, а не пустой серый прямоугольник.
        self.visible = true;
        // Поверх игры на весь экран — показываем и панель задач, как обычный «Пуск». Окно, которое было
        // впереди до меню, запоминаем сейчас: потом впереди будет само меню.
        // Снова открыли с оставшейся над игрой панели — она уже поднята.
        self.linger = None;
        if self.raised_bars.is_empty() {
            let fg = unsafe { GetForegroundWindow() };
            self.raised_over = fg.0 as isize;
            winutil::taskbar_over_fullscreen(fg, &mut self.rude);
            self.raised_bars = winutil::raise_taskbars(fg);
        }
        winutil::cloak(self.hwnd, true);
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), x, y, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
        }
        if !self.render() {
            self.render();
        }
        winutil::dwm_flush();
        winutil::cloak(self.hwnd, false);
        winutil::force_foreground(self.hwnd);
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        self.support_show((x, y, w));
        self.start_buttons_repaint();
        if !self.raised_bars.is_empty() {
            // Проводник опускает панель обратно под игру — поднимаем, пока меню открыто.
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_RAISE, 100, None);
            }
        }
        if self.apps_time.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) {
            self.load_apps();
        }
    }

    /// Меню потеряло фокус: щёлкнули мимо него, может быть — по панели задач над игрой. Панель остаётся
    /// поднятой, пока ею пользуются; иначе она исчезла бы раньше, чем щелчок сработает.
    fn hide_unfocused(&mut self) {
        if self.visible && !self.raised_bars.is_empty() {
            self.linger = Some(Instant::now());
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_RAISE, 100, None);
            }
        }
        self.hide();
    }

    /// Держит панели задач над игрой. `false` — больше не нужно.
    fn raise_tick(&mut self) -> bool {
        if self.raised_bars.is_empty() {
            return false;
        }
        if !self.visible {
            let Some(since) = self.linger else { return false };
            let ms = since.elapsed().as_millis() as u64;
            let front = winutil::front(self.raised_over);
            match winutil::linger(front, winutil::cursor_over(&self.raised_bars), winutil::mouse_pressed(), ms) {
                winutil::Linger::Keep => {}
                next => {
                    self.release_bars(next == winutil::Linger::Lower);
                    return false;
                }
            }
        }
        if !winutil::reraise_taskbars(&self.raised_bars, self.raised_over) {
            // Проводник не пускает панель наверх: игру снова сделали активной или над ней появилось ещё одно
            // окно на весь экран.
            winutil::taskbar_over_fullscreen(HWND(self.raised_over as *mut _), &mut self.rude);
        }
        true
    }

    /// Игра для Проводника снова «на весь экран»; `lower` — сразу опустить под неё панели задач.
    fn release_bars(&mut self, lower: bool) {
        self.linger = None;
        let bars = std::mem::take(&mut self.raised_bars);
        winutil::lower_taskbars(if lower { &bars } else { &[] }, self.raised_over);
        winutil::taskbar_back(&std::mem::take(&mut self.rude));
        self.start_buttons_sync();
    }

    pub(crate) fn hide(&mut self) {
        if !self.visible {
            return;
        }
        if self.edit {
            self.set_edit(false);
        }
        if self.keep_until.take().is_some() {
            winutil::drop_topmost(self.hwnd);
        }
        self.picker_cancel();
        self.close_folder_quiet();
        self.close_panel();
        self.visible = false;
        self.support_hide();
        if self.linger.is_none() {
            self.release_bars(true);
        }
        self.input = None;
        self.press = None;
        self.hidden_at = Some(Instant::now());
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = KillTimer(Some(self.hwnd), TIMER_HOLD);
        }
        self.stop_fling();
        self.start_buttons_repaint();
        if self.state.page != self.page {
            self.state.page = self.page;
            config::save_state(&self.dir, &self.state);
        }
    }

    /// Команда «показать/спрятать» от мода Windhawk, перехватов или повторного запуска.
    fn toggle(&mut self, source: usize) {
        if self.visible {
            if source != hooks::FROM_STOCK && source != FROM_TRAY {
                self.hide();
            }
            return;
        }
        // Щелчок или касание кнопки «Пуск» при открытом меню сначала закрывает его (окно теряет фокус),
        // а потом приходит сам щелчок — он не должен открыть меню снова.
        if source != FROM_TRAY && self.hidden_at.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
            return;
        }
        if source == hooks::FROM_STOCK {
            self.ignore_esc_until = Some(Instant::now() + Duration::from_millis(400));
        }
        self.show();
    }

    /// Ярлыки этой страницы, наложенные на другие (рамки групп не считаются).
    pub(crate) fn overlaps(&self) -> Vec<bool> {
        let rects: Vec<Option<Rect>> = self.items().iter().map(|it| (!it.is_group()).then(|| Rect::xywh(it.x, it.y, it.w, it.h))).collect();
        crate::geom::overlapping(&rects)
    }

    pub(crate) fn has_overlaps(&self) -> bool {
        self.overlaps().into_iter().any(|o| o)
    }

    /// Выйти из правки. Ярлыки наложены — «Готово» не сохраняет и не выходит.
    pub(crate) fn finish_edit(&mut self) {
        if self.has_overlaps() {
            self.toast(crate::lang::tr("Ярлыки наложены друг на друга (они красные). Разведите их, чтобы сохранить раскладку"));
            return;
        }
        self.set_edit(false);
    }

    pub(crate) fn set_edit(&mut self, on: bool) {
        self.cancel_press();
        if !on && self.edit && self.has_overlaps() {
            // Наложенные ярлыки не сохраняются: раскладка — как была до правки (последняя сохранённая).
            let (l, _) = config::load(&self.dir);
            self.layout = l;
            self.fitted = None;
            self.page = self.page.min(self.layout.pages.len().saturating_sub(1));
            self.apply_settings();
            self.apply_size();
        }
        self.edit = on;
        self.sel = None;
        self.search.clear();
        self.overlay_apps = false;
        if !on {
            self.input = None;
            self.save();
        }
        self.render();
        if on {
            self.stage_prepare();
        } else {
            self.stage = None;
        }
    }

    /// Рисует кадр. `false` — цель рисования пришлось пересоздать, кадра нет.
    pub(crate) fn render(&mut self) -> bool {
        if !self.visible {
            return true;
        }
        if self.staged() {
            if matches!(self.press, Some(Press { drag: Drag::Edge(..), .. })) && self.stage_draw() {
                return true;
            }
            // Край отпустили (или нажатие прервалось) — дальше снова само меню.
            self.stage_end();
            return true;
        }
        self.draw_main()
    }

    /// Кадр в окне самого меню.
    pub(crate) fn draw_main(&mut self) -> bool {
        if self.target.is_none() {
            let (w, h) = self.size_px;
            self.target = Target::new(&self.gfx, self.hwnd, w as u32, h as u32, 96.0 * self.scale).ok();
        }
        let ok = match &self.target {
            Some(t) => t.draw(&self.gfx, |p| self.paint(p)),
            None => true,
        };
        if !ok {
            self.target = None;
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.hwnd), None, false);
            }
            return false;
        }
        unsafe {
            let _ = ValidateRect(Some(self.hwnd), None);
        }
        true
    }

    /// Заранее рисует меню невидимым, пока его никто не открыл: значки ярлыков и шрифты
    /// загружаются сейчас, а не при первом нажатии «Пуска».
    fn warm(&mut self) {
        if self.visible {
            return;
        }
        self.unfit();
        self.opened_at = winutil::cursor();
        let (x, y, w, h) = self.place();
        self.size_px = (w, h);
        if let Some(t) = &self.target {
            t.resize(w as u32, h as u32, 96.0 * self.scale);
        }
        self.visible = true;
        winutil::cloak(self.hwnd, true);
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_BOTTOM), x, y, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
        }
        if !self.render() {
            self.render();
        }
        self.visible = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        winutil::cloak(self.hwnd, false);
    }

    // --- Сохранение и отмена ---------------------------------------------------------------

    fn save(&mut self) {
        // В правке с наложенными ярлыками не сохраняем: сначала их нужно развести.
        if self.edit && self.has_overlaps() {
            return;
        }
        // Раскладку, уменьшенную под маленький экран, пишем в полном размере, пока на нём ничего не подвинули.
        let now = config::Geometry::of(&self.layout);
        let full = match &self.fitted {
            Some((fit, full)) if *fit == now => {
                let mut l = self.layout.clone();
                full.apply(&mut l);
                Some(l)
            }
            _ => None,
        };
        if full.is_none() {
            self.fitted = None;
        }
        if let Err(e) = config::save(&self.dir, full.as_ref().unwrap_or(&self.layout)) {
            self.notify(&crate::lang::trf("Не удалось сохранить раскладку: {}", &[&e]));
        }
    }

    pub(crate) fn snapshot(&mut self) {
        self.undo.push(self.layout.clone());
        if self.undo.len() > 60 {
            self.undo.remove(0);
        }
    }

    fn undo(&mut self) {
        self.cancel_press();
        if let Some(l) = self.undo.pop() {
            self.layout = l;
            self.page = self.page.min(self.layout.pages.len() - 1);
            self.sel = None;
            self.after_layout_change();
        }
    }

    pub(crate) fn after_layout_change(&mut self) {
        config::keep_inside(&mut self.layout);
        self.save();
        self.apply_settings();
        if let Some(t) = &self.target {
            t.forget("img:");
        }
        self.apply_size();
        self.render();
    }

    /// Картинка меню — размером `w`×`h` точек экрана.
    pub(crate) fn resize_main(&mut self, w: i32, h: i32) {
        self.size_px = (w, h);
        if let Some(t) = &self.target {
            t.resize(w as u32, h as u32, 96.0 * self.scale);
        }
    }

    /// Открытое меню — по размеру раскладки.
    pub(crate) fn apply_size(&mut self) {
        if self.visible {
            let (x, y, w, h) = self.place();
            self.resize_main(w, h);
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), x, y, w, h, SWP_NOACTIVATE);
            }
        }
    }

    fn snap(&self, v: f32) -> f32 {
        let g = self.layout.settings.grid;
        if g > 0.0 { (v / g).round() * g } else { v.round() }
    }

    // --- Попадание ------------------------------------------------------------------------

    /// Ярлык под точкой: сначала обычные (верхние позже нарисованы — значит, сверху), потом группы.
    fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        let items = self.items();
        let top = items.iter().enumerate().rev().filter(|(_, it)| !it.is_group()).find(|(_, it)| it.contains(x, y)).map(|(i, _)| i);
        top.or_else(|| {
            items.iter().enumerate().rev().filter(|(_, it)| it.is_group()).find(|(_, it)| it.contains(x, y)).map(|(i, _)| i).filter(|_| self.edit)
        })
    }

    fn list_at(&self, x: f32, y: f32) -> Option<(ListSrc, ListGeo, Vec<Entry>)> {
        if let Some(r) = self.overlay_rect() {
            if r.contains(x, y) {
                let (geo, entries) = self.list_geo(ListSrc::Overlay)?;
                return Some((ListSrc::Overlay, geo, entries));
            }
            return None;
        }
        let i = self.item_at(x, y)?;
        if !matches!(self.items()[i].kind, Kind::Apps { .. }) || self.edit {
            return None;
        }
        let (geo, entries) = self.list_geo(ListSrc::Item(i))?;
        Some((ListSrc::Item(i), geo, entries))
    }

    /// Край меню под точкой (в режиме правки): ручки или полоса шириной 12 точек вдоль края.
    fn edge_at(&self, x: f32, y: f32) -> u8 {
        if let Some((e, _)) = self.grips().into_iter().find(|(_, g)| g.inset(-6.0).contains(x, y)) {
            return e;
        }
        let s = &self.layout.settings;
        let d = 12.0;
        let mut e = 0u8;
        if x < d {
            e |= 1;
        }
        if y < d {
            e |= 2;
        }
        if x > s.width - d {
            e |= 4;
        }
        if y > s.height - d {
            e |= 8;
        }
        e & self.free_edges()
    }

    fn to_dip(&self, sx: i32, sy: i32) -> (f32, f32) {
        let mut pt = POINT { x: sx, y: sy };
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut pt);
        }
        (pt.x as f32 / self.scale, pt.y as f32 / self.scale)
    }

    fn to_screen(&self, x: f32, y: f32) -> POINT {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rc);
        }
        POINT { x: rc.left + (x * self.scale).round() as i32, y: rc.top + (y * self.scale).round() as i32 }
    }

    // --- Указатель ------------------------------------------------------------------------

    fn pointer(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) {
        let id = (wp.0 & 0xFFFF) as u32;
        let flags = ((wp.0 >> 16) & 0xFFFF) as u32;
        let (sx, sy) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
        self.ptr_screen = POINT { x: sx, y: sy };
        let (x, y) = self.to_dip(sx, sy);
        match msg {
            WM_POINTERDOWN => self.down(id, flags, x, y),
            WM_POINTERUPDATE => self.moved(id, flags, x, y),
            WM_POINTERUP => self.up(id, flags, x, y),
            WM_POINTERLEAVE => {
                if self.press.is_none() && (self.hover.is_some() || self.hover_list.is_some()) {
                    self.hover = None;
                    self.hover_list = None;
                    self.render();
                }
            }
            WM_POINTERCAPTURECHANGED => {
                // Пока тянут край, окно само двигается — Windows может сообщить о смене захвата, это не отмена.
                if self.press.as_ref().is_some_and(|p| p.id == id && !matches!(p.drag, Drag::Edge(..))) {
                    self.press = None;
                    self.render();
                }
            }
            _ => {}
        }
    }

    fn down(&mut self, id: u32, flags: u32, x: f32, y: f32) {
        self.stop_fling();
        let mut kind = 0i32;
        unsafe {
            let mut t = windows::Win32::UI::WindowsAndMessaging::POINTER_INPUT_TYPE::default();
            if GetPointerType(id, &mut t).is_ok() {
                kind = t.0;
            }
        }
        let mouse = kind == PT_MOUSE;
        if self.input.is_some() {
            let (frame, field, ok, cancel) = self.input_rects();
            if ok.contains(x, y) {
                self.input_done();
            } else if cancel.contains(x, y) || !frame.contains(x, y) {
                // Щелчок мимо окна ввода — отмена.
                self.input = None;
            } else if field.contains(x, y) {
                let gfx = &self.gfx;
                if let Some(inp) = &mut self.input {
                    crate::view::place_caret(gfx, field, &mut inp.field, x);
                }
                if !mouse && self.layout.settings.touch_keyboard {
                    winutil::toggle_touch_keyboard();
                }
            }
            self.render();
            return;
        }
        // Сетка букв: выбрать букву — перейти к ней; мимо — закрыть.
        if let Some(src) = self.alphabet.take() {
            if let Some((_, _, i)) = self.alphabet_cells(src).into_iter().find(|(_, r, _)| r.contains(x, y)) {
                if let Some((geo, _)) = self.list_geo(src) {
                    let v = geo.scroll_to(i);
                    self.scroll.insert(src, v);
                }
            }
            self.render();
            return;
        }
        if flags & PF_SECONDBUTTON != 0 && flags & PF_FIRSTBUTTON == 0 {
            // Правая кнопка мыши или кнопка на пере — меню (на отпускании).
            self.press = Some(Press { id, item: None, list: None, drag: Drag::None, start: (x, y), mouse, moved: false, undo_saved: true, right: true, screen: self.ptr_screen });
            return;
        }
        // Долгое касание открывает меню; на ручках правки — нет, там пером держат и тянут.
        let on_grip = self.edit && (self.edge_at(x, y) != 0 || self.item_at(x, y).is_some_and(|i| self.handle_rect(&self.items()[i]).contains(x, y)));
        if mouse {
            unsafe { SetCapture(self.hwnd) };
        } else if !on_grip {
            unsafe { SetTimer(Some(self.hwnd), TIMER_HOLD, 550, None) };
        }
        let mut press = Press { id, item: None, list: None, drag: Drag::None, start: (x, y), mouse, moved: false, undo_saved: false, right: false, screen: self.ptr_screen };
        if self.edit {
            if self.done_rect().contains(x, y) {
                self.finish_edit();
                return;
            }
            let item = self.item_at(x, y);
            let edge = self.edge_at(x, y);
            if edge != 0 && item.is_none_or(|i| !self.handle_rect(&self.items()[i]).contains(x, y)) {
                let s = &self.layout.settings;
                press.drag = Drag::Edge(edge, s.width, s.height);
            } else if let Some(i) = item {
                self.sel = Some(i);
                let it = &self.items()[i];
                let label = crate::view::parts(it, self.label_size(it), self.has_label(it)).1;
                press.item = Some(i);
                press.drag = if self.handle_rect(it).contains(x, y) {
                    Drag::Resize(it.w, it.h)
                } else if label.is_some_and(|l| l.contains(x, y)) && !matches!(it.kind, Kind::Text) {
                    Drag::Label(it.label_dx, it.label_dy)
                } else {
                    let mut moving = vec![(i, it.x, it.y)];
                    if let Kind::Group { move_contents: true } = it.kind {
                        for (j, other) in self.items().iter().enumerate() {
                            if j != i && !other.is_group() && other.inside(it) {
                                moving.push((j, other.x, other.y));
                            }
                        }
                    }
                    Drag::Move(moving)
                };
            } else {
                self.sel = None;
            }
            self.press = Some(press);
            self.render();
            return;
        }
        // Обычный режим.
        if let Some(r) = self.overlay_rect() {
            if self.overlay_apps && self.search.trim().is_empty() && y >= r.t && y < r.t + 32.0 && x < r.l + 200.0 {
                self.overlay_apps = false;
                self.render();
                return;
            }
        }
        // Строка поиска: щелчок ставит курсор, касание пером или пальцем — экранная клавиатура (если включена).
        if let Some(sr) = self.search_rect().filter(|r| r.contains(x, y)) {
            if !self.search.is_empty() {
                let tr = Rect { l: sr.l + sr.h() - 6.0, ..sr };
                let gfx = &self.gfx;
                crate::view::place_caret(gfx, tr, &mut self.search, x);
            }
            if !mouse && self.layout.settings.touch_keyboard {
                winutil::toggle_touch_keyboard();
            }
            self.render();
            return;
        }
        for (i, d) in self.page_dots().into_iter().enumerate() {
            if d.inset(-4.0).contains(x, y) {
                self.go_page(i);
                return;
            }
        }
        if let Some((src, geo, entries)) = self.list_at(x, y) {
            let _ = &entries;
            press.list = geo.entry_at(x, y).map(|e| (src, e));
            press.item = match src {
                ListSrc::Item(i) => Some(i),
                ListSrc::Overlay => None,
            };
            if press.list.is_none() {
                press.drag = Drag::Scroll(src, geo.scroll);
            }
        } else if self.overlay_rect().is_none() {
            press.item = self.item_at(x, y);
        }
        self.press = Some(press);
        self.render();
    }

    fn moved(&mut self, id: u32, flags: u32, x: f32, y: f32) {
        let Some(press) = &self.press else {
            // Мышь или перо над меню без нажатия — подсветка.
            if flags & PF_INCONTACT == 0 && !self.edit {
                let list = self.list_at(x, y).and_then(|(src, geo, _)| geo.entry_at(x, y).map(|i| (src, i)));
                let hover = if list.is_some() || self.overlay_rect().is_some() { None } else { self.item_at(x, y) };
                if hover != self.hover || list != self.hover_list {
                    self.hover = hover;
                    self.hover_list = list;
                    self.render();
                }
            }
            if self.edit {
                let cur = edge_cursor(self.edge_at(x, y));
                unsafe {
                    if let Ok(c) = LoadCursorW(None, cur) {
                        SetCursor(Some(c));
                    }
                }
            }
            return;
        };
        if press.id != id || press.right {
            return;
        }
        let (sx, sy) = press.start;
        let (dx, dy) = (x - sx, y - sy);
        let slop = if press.mouse { 4.0 } else { 9.0 };
        if !press.moved && dx.abs() < slop && dy.abs() < slop {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HOLD);
        }
        let first = !press.moved;
        let mouse = press.mouse;
        if let Some(p) = &mut self.press {
            p.moved = true;
        }
        // Первое движение по программе в списке: пальцем или пером вдоль списка — прокрутка, иначе — перенос на поле.
        if first && !self.edit {
            let p = self.press.as_ref().unwrap();
            if let (Some((src, e)), Drag::None) = (p.list, &p.drag) {
                let (horizontal, entries) = self.list_geo(src).map(|(g, e)| (g.horizontal(), e)).unwrap_or((false, Vec::new()));
                let along = if horizontal { dx.abs() > dy.abs() } else { dy.abs() > dx.abs() };
                let scroll_axis = !mouse && along;
                let drag = match entries.get(e) {
                    Some(Entry::App(a)) if !scroll_axis => Drag::Pin { x, y, app: *a },
                    _ => Drag::Scroll(src, self.scroll.get(&src).copied().unwrap_or(0.0)),
                };
                let p = self.press.as_mut().unwrap();
                p.drag = drag;
                p.list = None;
            } else if p.list.is_none() && matches!(p.drag, Drag::None) {
                // По ярлыку провели — это не щелчок.
                self.press.as_mut().unwrap().item = None;
            }
        }
        if self.edit && !self.press.as_ref().unwrap().undo_saved && !matches!(self.press.as_ref().unwrap().drag, Drag::None) {
            self.snapshot();
            self.press.as_mut().unwrap().undo_saved = true;
        }
        let grid_snap = |app: &App, v: f32| app.snap(v);
        let s_w = self.layout.settings.width;
        let s_h = self.layout.settings.height;
        let drag = std::mem::replace(&mut self.press.as_mut().unwrap().drag, Drag::None);
        let mut keep = drag;
        match &mut keep {
            Drag::Move(list) => {
                let (ox, oy) = (list[0].1, list[0].2);
                let Some(first) = self.items().get(list[0].0) else { return };
                let (w, h) = (first.w, first.h);
                let nx = grid_snap(self, ox + dx).clamp(0.0, (s_w - w).max(0.0));
                let ny = grid_snap(self, oy + dy).clamp(0.0, (s_h - h).max(0.0));
                let (mx, my) = (nx - ox, ny - oy);
                let list = list.clone();
                for (j, x0, y0) in list {
                    if let Some(it) = self.items_mut().get_mut(j) {
                        it.x = x0 + mx;
                        it.y = y0 + my;
                    }
                }
            }
            Drag::Resize(w0, h0) => {
                let (w0, h0) = (*w0, *h0);
                if let Some(i) = self.press.as_ref().unwrap().item.filter(|&i| i < self.items().len()) {
                    let (ix, iy) = (self.items()[i].x, self.items()[i].y);
                    let nw = (grid_snap(self, ix + w0 + dx) - ix).max(16.0).min(s_w - ix);
                    let nh = (grid_snap(self, iy + h0 + dy) - iy).max(16.0).min(s_h - iy);
                    let it = &mut self.items_mut()[i];
                    it.w = nw;
                    it.h = nh;
                }
            }
            Drag::Label(lx, ly) => {
                let (lx, ly) = (*lx, *ly);
                if let Some(i) = self.press.as_ref().unwrap().item.filter(|&i| i < self.items().len()) {
                    let it = &mut self.items_mut()[i];
                    it.label_dx = (lx + dx).round();
                    it.label_dy = (ly + dy).round();
                }
            }
            Drag::Edge(e, w0, h0) => {
                let (e, w0, h0) = (*e, *w0, *h0);
                // Картинка та же, что была: подмена не видна. Размер меняется уже в неподвижном окне.
                self.stage_begin();
                let (scr, cur, k) = (self.press.as_ref().unwrap().screen, self.ptr_screen, self.scale);
                let (dx, dy) = ((cur.x - scr.x) as f32 / k, (cur.y - scr.y) as f32 / k);
                // Меню по центру растёт в обе стороны: чтобы край шёл за указателем, размер меняется вдвое.
                let shares = self.edge_shares(w0, h0);
                let speed = |before: u8, after: usize| 1.0 / shares[if e & before != 0 { after - 2 } else { after }].max(0.5);
                let (kx, ky) = (speed(1, 2), speed(2, 3));
                let grid = self.layout.settings.grid;
                let snap = |v: f32| if grid > 0.0 { (v / grid).round() * grid } else { v.round() };
                let (dx, dy) = (snap(dx) * kx, snap(dy) * ky);
                let (now_w, now_h) = (self.layout.settings.width, self.layout.settings.height);
                let want_w = if e & 1 != 0 { w0 - dx } else if e & 4 != 0 { w0 + dx } else { now_w };
                let want_h = if e & 2 != 0 { h0 - dy } else if e & 8 != 0 { h0 + dy } else { now_h };
                self.resize_menu(want_w, want_h);
                unsafe {
                    if let Ok(c) = LoadCursorW(None, edge_cursor(e)) {
                        SetCursor(Some(c));
                    }
                }
                // Неподвижное окно не создалось — двигаем само меню.
                if !self.staged() {
                    self.apply_size();
                }
            }
            Drag::Scroll(src, s0) => {
                let (src, s0) = (*src, *s0);
                let d = if self.list_geo(src).is_some_and(|(g, _)| g.horizontal()) { dx } else { dy };
                self.scroll.insert(src, (s0 - d).max(0.0));
                if let Some((geo, _)) = self.list_geo(src) {
                    self.scroll.insert(src, geo.scroll);
                }
                self.fling_track.track(winutil::now_ms(), s0 - d);
            }
            Drag::Pin { x: px, y: py, .. } => {
                *px = x;
                *py = y;
            }
            Drag::None => {}
        }
        self.press.as_mut().unwrap().drag = keep;
        self.render();
    }

    fn up(&mut self, id: u32, flags: u32, x: f32, y: f32) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HOLD);
            let _ = ReleaseCapture();
        }
        let Some(press) = self.press.take() else { return };
        if press.id != id {
            self.press = Some(press);
            return;
        }
        if flags & PF_CANCELED != 0 {
            self.render();
            return;
        }
        if press.right {
            self.context_at(x, y);
            return;
        }
        if self.edit {
            if press.moved {
                self.save();
                if matches!(press.drag, Drag::Resize(..)) {
                    if let Some(t) = &self.target {
                        t.forget("img:");
                    }
                }
            }
            self.render();
            return;
        }
        match press.drag {
            Drag::Scroll(src, _) => {
                // Быстрый свайп — список листается дальше сам и плавно останавливается.
                let t = winutil::now_ms();
                let mut f = std::mem::take(&mut self.fling_track);
                if f.release(t) != 0.0 {
                    self.fling = Some((src, f, t));
                    unsafe { SetTimer(Some(self.hwnd), TIMER_FLING, 15, None) };
                }
            }
            Drag::Pin { app, .. } => {
                // Отпустили программу вне списка — закрепляем её на поле в этом месте.
                if self.list_at(x, y).is_none() && self.overlay_rect().is_none_or(|r| !r.contains(x, y)) {
                    if let Some(a) = self.apps.get(app) {
                        let target = a.target.clone();
                        self.pin_at(target, x - 40.0, y - 40.0);
                    }
                }
            }
            Drag::None if !press.moved => {
                if let Some((src, e)) = press.list {
                    self.activate_entry(src, e);
                } else if let Some(i) = press.item {
                    if self.item_at(x, y) == Some(i) {
                        self.activate(i);
                    }
                }
            }
            _ => {}
        }
        self.render();
    }

    /// Нажатие могло прерваться без сообщения: другое окно перехватило мышь (Alt+Tab, запрос прав), и кнопку
    /// отпустили уже там. Тогда край считается отпущенным, иначе меню осталось бы за экраном.
    fn stage_tick(&mut self) {
        let lost = match &self.press {
            Some(p) if p.mouse => !winutil::mouse_pressed(),
            Some(p) => {
                let mut info = POINTER_INFO::default();
                unsafe { GetPointerInfo(p.id, &mut info) }.is_err() || info.pointerFlags.0 & PF_INCONTACT == 0
            }
            None => true,
        };
        if !self.staged() || lost {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_STAGE);
            }
        }
        if self.staged() && lost {
            match self.press.as_ref().map(|p| p.id) {
                Some(id) => self.up(id, 0, 0.0, 0.0),
                None => {
                    self.render();
                }
            }
        }
    }

    /// Долгое касание: меню откроется, когда палец или перо поднимут (как в Windows).
    fn hold(&mut self) {
        if let Some(p) = &mut self.press {
            if !p.moved {
                p.right = true;
                p.item = None;
                p.list = None;
                p.drag = Drag::None;
                self.render();
            }
        }
    }

    fn wheel(&mut self, delta: i32, sx: i32, sy: i32) {
        let (x, y) = self.to_dip(sx, sy);
        if let Some((src, geo, _)) = self.list_at(x, y) {
            let step = geo.step() * (delta as f32 / 120.0);
            let v = (geo.scroll - step).clamp(0.0, geo.max_scroll());
            self.scroll.insert(src, v);
            self.render();
        } else if self.layout.pages.len() > 1 && !self.edit {
            let n = self.layout.pages.len();
            let next = if delta < 0 { (self.page + 1).min(n - 1) } else { self.page.saturating_sub(1) };
            self.go_page(next);
        }
    }

    fn go_page(&mut self, i: usize) {
        if i < self.layout.pages.len() && i != self.page {
            self.cancel_press();
            self.page = i;
            self.sel = None;
            self.hover = None;
            self.scroll.clear();
            self.render();
        }
    }

    // --- Запуск ---------------------------------------------------------------------------

    fn count(&mut self, target: &str) {
        *self.state.launches.entry(target.to_string()).or_insert(0) += 1;
        config::save_state(&self.dir, &self.state);
    }

    pub(crate) fn launched(&mut self, res: Result<(), String>) {
        match res {
            Ok(()) => {
                let close = self.close_hint.take().unwrap_or(self.layout.settings.close_after_launch);
                if close {
                    self.hide();
                } else {
                    // Меню остаётся открытым: программа открывается за ним, можно запустить ещё.
                    self.keep_until = Some(Instant::now() + Duration::from_secs(6));
                    // На время запуска меню — над обычными окнами, но под окнами «поверх всех» (Best keyboard):
                    // новая программа не перекрывает его даже на миг.
                    winutil::raise_keep(self.hwnd);
                    self.reclaimed.clear();
                    unsafe { SetTimer(Some(self.hwnd), TIMER_KEEP, 150, None) };
                }
            }
            Err(e) => {
                self.close_hint = None;
                self.toast(&crate::lang::trf("Не удалось открыть: {}", &[&e]))
            }
        }
    }

    /// Закрывать ли меню после запуска с ярлыка `i`: его правило, иначе правило самой маленькой группы
    /// вокруг него, иначе настройка.
    pub(crate) fn close_rule(&self, i: usize) -> bool {
        let items = self.items();
        let Some(it) = items.get(i) else { return self.layout.settings.close_after_launch };
        if let Some(c) = it.close {
            return c;
        }
        items
            .iter()
            .enumerate()
            .filter(|(k, g)| *k != i && g.is_group() && g.close.is_some() && it.inside(g))
            .min_by(|a, b| (a.1.w * a.1.h).total_cmp(&(b.1.w * b.1.h)))
            .and_then(|(_, g)| g.close)
            .unwrap_or(self.layout.settings.close_after_launch)
    }

    fn keeping(&self) -> bool {
        self.keep_until.is_some_and(|t| Instant::now() < t)
    }

    /// Уход фокуса сейчас не повод закрываться: после запуска с «не закрывать», пока идёт пипетка
    /// и чуть-чуть после неё (касание пальцем отдаёт фокус не сразу туда, куда надо).
    pub(crate) fn holding(&self) -> bool {
        self.keeping() || self.picker.as_ref().is_some_and(|p| p.eyedrop.is_some()) || winutil::now_ms() < self.focus_grace_until
    }

    /// Пока идёт запуск, новое окно программы забирает фокус — возвращаем его меню (один раз на окно).
    fn keep_tick(&mut self) {
        if !self.visible || !self.keeping() {
            self.keep_until = None;
            winutil::drop_topmost(self.hwnd);
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_KEEP);
            }
            return;
        }
        let fg = unsafe { GetForegroundWindow() };
        if fg != self.hwnd && !fg.is_invalid() && !self.reclaimed.contains(&(fg.0 as isize)) {
            self.reclaimed.push(fg.0 as isize);
            winutil::raise_keep(self.hwnd);
            winutil::force_foreground(self.hwnd);
            unsafe {
                let _ = SetFocus(Some(self.hwnd));
            }
        }
    }

    fn activate(&mut self, i: usize) {
        let Some(it) = self.items().get(i).cloned() else { return };
        self.close_hint = Some(self.close_rule(i));
        match it.kind {
            Kind::Shortcut { target, args, workdir, admin } => {
                self.count(&target);
                let r = shell::launch(self.hwnd, &target, &args, &workdir, admin);
                self.launched(r);
            }
            Kind::Folder { path, open } => match open {
                FolderOpen::Explorer => {
                    shell::open_in_explorer(&path);
                    self.launched(Ok(()));
                }
                FolderOpen::Menu => {
                    let pt = self.to_screen(it.x, it.y + it.h);
                    self.close_hint = None;
                    self.open_folder(pt, &path, Some(i));
                }
            },
            Kind::System { action } => self.system(action, Some(&it)),
            _ => {}
        }
    }

    fn system(&mut self, action: Sys, it: Option<&Item>) {
        match action {
            Sys::AllApps => {
                self.overlay_apps = true;
                self.scroll.remove(&ListSrc::Overlay);
                self.render();
            }
            Sys::Power => {
                let pt = it.map(|it| self.to_screen(it.x, it.y)).unwrap_or_else(winutil::cursor);
                let list = [Sys::Sleep, Sys::Hibernate, Sys::Shutdown, Sys::Restart, Sys::Lock, Sys::SignOut];
                let mut items: Vec<M> = list.iter().map(|s| M::cmd(C_PWR + *s as u32, s.name())).collect();
                items.insert(4, M::Sep);
                self.popup(Popup::Menu { pt, items, ctx: Ctx::Power });
            }
            Sys::WindowsStart => {
                self.hide();
                hooks::open_windows_start();
            }
            other => {
                let r = shell::system(self.hwnd, other);
                self.launched(r);
            }
        }
    }

    fn activate_entry(&mut self, src: ListSrc, e: usize) {
        let Some((_, entries)) = self.list_geo(src) else { return };
        self.close_hint = match src {
            ListSrc::Item(i) => Some(self.close_rule(i)),
            _ => None,
        };
        match entries.get(e) {
            Some(Entry::App(a)) => {
                let Some(app) = self.apps.get(*a) else { return };
                let target = app.target.clone();
                self.count(&target);
                let r = shell::launch(self.hwnd, &target, "", "", false);
                self.launched(r);
            }
            Some(Entry::Sys(s)) => self.system(*s, None),
            // Буква — сетка всех букв, чтобы сразу перейти к нужной.
            Some(Entry::Header(_)) => {
                self.alphabet = Some(src);
                self.render();
            }
            None => {}
        }
    }

    fn pin_at(&mut self, target: String, x: f32, y: f32) {
        self.snapshot();
        let s = &self.layout.settings;
        let x = self.snap(x.clamp(0.0, (s.width - 80.0).max(0.0)));
        let y = self.snap(y.clamp(0.0, (s.height - 80.0).max(0.0)));
        self.items_mut().push(Item::new(Kind::Shortcut { target, args: String::new(), workdir: String::new(), admin: false }, x, y, 80.0, 80.0));
        self.save();
        self.toast(crate::lang::tr("Закреплено на поле. Правый щелчок — изменить"));
    }

    /// Свободное место для нового ярлыка: сверху вниз, слева направо.
    fn free_spot(&self, w: f32, h: f32) -> (f32, f32) {
        let s = &self.layout.settings;
        let step = if s.grid > 0.0 { s.grid } else { 8.0 };
        let mut y = 16.0;
        while y + h <= s.height {
            let mut x = 16.0;
            while x + w <= s.width {
                let probe = Item::new(Kind::Text, x, y, w, h);
                let busy = self.items().iter().filter(|it| !it.is_group()).any(|it| it.x < probe.x + w && probe.x < it.x + it.w && it.y < probe.y + h && probe.y < it.y + it.h);
                if !busy {
                    return (x, y);
                }
                x += step;
            }
            y += step;
        }
        (16.0, 16.0)
    }

    // --- Клавиатура -----------------------------------------------------------------------

    /// Стрелки в правке: выбранный ярлык (группа — вместе с содержимым) на один шаг сетки,
    /// с Shift — на одну точку.
    fn nudge(&mut self, k: VIRTUAL_KEY, fine: bool) {
        let Some(i) = self.sel.filter(|&i| i < self.items().len()) else { return };
        let grid = self.layout.settings.grid;
        let step = if fine || grid <= 0.0 { 1.0 } else { grid };
        let (dx, dy) = match k {
            VK_LEFT => (-step, 0.0),
            VK_RIGHT => (step, 0.0),
            VK_UP => (0.0, -step),
            _ => (0.0, step),
        };
        let (s_w, s_h) = (self.layout.settings.width, self.layout.settings.height);
        let it = self.items()[i].clone();
        let nx = (it.x + dx).clamp(0.0, (s_w - it.w).max(0.0));
        let ny = (it.y + dy).clamp(0.0, (s_h - it.h).max(0.0));
        let (mx, my) = (nx - it.x, ny - it.y);
        if mx == 0.0 && my == 0.0 {
            return;
        }
        let mut moving = vec![i];
        if let Kind::Group { move_contents: true } = it.kind {
            moving.extend((0..self.items().len()).filter(|&j| j != i && !self.items()[j].is_group() && self.items()[j].inside(&it)));
        }
        self.snapshot();
        for j in moving {
            let o = &mut self.items_mut()[j];
            o.x += mx;
            o.y += my;
        }
        self.save();
        self.render();
    }

    /// Курсор в полях ввода мигает: перерисовываем окна, где сейчас набирают текст.
    fn caret_tick(&mut self) {
        if self.visible && (self.input.is_some() || !self.search.is_empty()) {
            self.render();
        }
        if self.panel.as_ref().is_some_and(|p| p.has_focus()) {
            self.render_panel();
        }
        if self.picker.as_ref().is_some_and(|p| p.hex_focus) {
            self.render_picker();
        }
    }

    fn key(&mut self, vk: u16) -> bool {
        crate::view::caret_reset();
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        if let Some(inp) = &mut self.input {
            match VIRTUAL_KEY(vk) {
                VK_ESCAPE => self.input = None,
                VK_RETURN => self.input_done(),
                k => {
                    if !edit_key(&mut inp.field, k, ctrl) {
                        return false;
                    }
                }
            }
            self.render();
            return true;
        }
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE if self.ignore_esc_until.is_some_and(|t| Instant::now() < t) => {}
            VK_ESCAPE => {
                if self.alphabet.is_some() {
                    self.alphabet = None;
                } else if !self.search.is_empty() {
                    self.search.clear();
                    self.kb = 0;
                } else if self.overlay_apps {
                    self.overlay_apps = false;
                } else if self.edit {
                    self.finish_edit();
                } else {
                    self.hide();
                    return true;
                }
            }
            VK_RETURN => {
                if self.edit {
                    return false;
                }
                self.enter(ctrl && unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0);
                return true;
            }
            k @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if self.edit && self.sel.is_some() => {
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                self.nudge(k, shift);
                return true;
            }
            VK_DOWN if !self.search.is_empty() => self.kb += 1,
            VK_UP if !self.search.is_empty() => self.kb = self.kb.saturating_sub(1),
            k if !self.search.is_empty() && !self.edit && edit_key(&mut self.search, k, ctrl) => {
                self.kb = 0;
                self.scroll.clear();
            }
            VK_PRIOR if ctrl || self.layout.pages.len() > 1 => {
                let p = self.page.saturating_sub(1);
                self.go_page(p);
            }
            VK_NEXT if ctrl || self.layout.pages.len() > 1 => {
                let p = (self.page + 1).min(self.layout.pages.len() - 1);
                self.go_page(p);
            }
            VIRTUAL_KEY(0x45) if ctrl => {
                let e = !self.edit;
                self.set_edit(e);
            }
            VIRTUAL_KEY(0x5A) if ctrl && self.edit => self.undo(),
            VIRTUAL_KEY(0x56) if ctrl && !self.edit => {
                if let Some(t) = clipboard_text() {
                    self.search.insert(t.lines().next().unwrap_or(""));
                    self.kb = 0;
                }
            }
            VK_DELETE if self.edit => {
                if let Some(i) = self.sel {
                    self.command(C_DELETE, Ctx::Item(i));
                }
            }
            VK_F2 if self.edit => {
                if let Some(i) = self.sel {
                    self.command(C_RENAME, Ctx::Item(i));
                }
            }
            VK_APPS => {
                let (x, y) = self.sel.and_then(|i| self.items().get(i)).map(|it| (it.x + it.w / 2.0, it.y + it.h / 2.0)).unwrap_or((40.0, 40.0));
                self.context_at(x, y);
                return true;
            }
            _ => return false,
        }
        let n = self.results().len();
        if self.kb >= n.max(1) {
            self.kb = n.saturating_sub(1);
        }
        self.render();
        true
    }

    fn char(&mut self, c: char) {
        crate::view::caret_reset();
        if c.is_control() {
            return;
        }
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        if let Some(inp) = &mut self.input {
            inp.field.insert(s);
            self.render();
            return;
        }
        if self.edit || !self.layout.settings.type_to_search {
            return;
        }
        if self.search.is_empty() && c == ' ' {
            return;
        }
        self.search.insert(s);
        self.alphabet = None;
        self.kb = 0;
        self.scroll.clear();
        self.render();
    }

    fn enter(&mut self, admin: bool) {
        if self.search.trim().is_empty() {
            return;
        }
        self.close_hint = None;
        let results = self.results();
        let pick = results.iter().filter(|e| !matches!(e, Entry::Header(_))).nth(self.kb).copied();
        match pick {
            Some(Entry::App(a)) => {
                let target = self.apps[a].target.clone();
                self.count(&target);
                let r = shell::launch(self.hwnd, &target, "", "", admin);
                self.launched(r);
            }
            Some(Entry::Sys(s)) => self.system(s, None),
            _ if self.layout.settings.run_from_search => {
                let text = self.search.text.clone();
                let r = shell::run_text(self.hwnd, &text);
                self.launched(r);
            }
            _ => {}
        }
    }

    fn ask(&mut self, what: InputFor, title: &str, text: String, hint: &str) {
        let mut field = Field::new(text);
        // Старый текст выделен: начните печатать — он заменится; щелчок ставит курсор куда нужно.
        field.select_all();
        self.input = Some(Input { title: title.into(), field, hint: hint.into(), what });
        self.render();
    }

    fn input_done(&mut self) {
        self.cancel_press();
        let Some(inp) = self.input.take() else { return };
        let text = inp.field.text.trim().to_string();
        self.snapshot();
        match inp.what {
            InputFor::Rename(i) => {
                if let Some(it) = self.items_mut().get_mut(i) {
                    it.label = text;
                }
            }
            InputFor::Args(i) => {
                if let Some(Item { kind: Kind::Shortcut { args, .. }, .. }) = self.items_mut().get_mut(i) {
                    *args = text;
                }
            }
            InputFor::Target(i) => {
                if text.is_empty() {
                    self.undo.pop();
                    return;
                }
                match self.items_mut().get_mut(i).map(|it| &mut it.kind) {
                    Some(Kind::Shortcut { target, .. }) => *target = text,
                    Some(Kind::Folder { path, .. }) => *path = text,
                    _ => {}
                }
                if let Some(t) = &self.target {
                    t.forget("sh:");
                }
                self.gfx.forget_pixels("sh:");
                self.names.borrow_mut().clear();
            }
            InputFor::MenuSize => {
                let nums: Vec<f32> = text.split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|s| s.parse().ok()).collect();
                if let [w, h] = nums[..] {
                    self.resize_menu(w, h);
                } else {
                    self.undo.pop();
                    return self.toast(crate::lang::tr("Размер пишется так: 720×640"));
                }
            }
            InputFor::Accent => {
                if config::parse_color(&text).is_some() {
                    self.layout.theme.accent = text;
                } else {
                    self.undo.pop();
                    return self.toast(crate::lang::tr("Цвет пишется так: #5aa9ff"));
                }
            }
            InputFor::Font => {
                if !text.is_empty() {
                    self.layout.settings.font = text;
                }
            }
            InputFor::PageName => {
                let p = self.page;
                self.layout.pages[p].name = text;
            }
            InputFor::LabelSize => match text.replace(',', ".").parse::<f32>() {
                Ok(v) if (6.0..=72.0).contains(&v) => self.layout.settings.label_size = v,
                _ => {
                    self.undo.pop();
                    return self.toast(crate::lang::tr("Размер — число от 6 до 72"));
                }
            },
        }
        self.after_layout_change();
    }

    // --- Меню и окна выбора --------------------------------------------------------------

    fn popup(&mut self, p: Popup) {
        if self.modal > 0 {
            return;
        }
        self.popup = Some(p);
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_APP_POPUP, WPARAM(0), LPARAM(0));
        }
    }

    fn context_at(&mut self, x: f32, y: f32) {
        let pt = self.to_screen(x, y);
        // Строка списка программ.
        if !self.edit {
            if let Some((src, geo, entries)) = self.list_at(x, y) {
                if let Some(Entry::App(a)) = geo.entry_at(x, y).and_then(|e| entries.get(e)) {
                    let has_loc = self.apps[*a].location.is_some();
                    let items = vec![
                        M::cmd(C_OPEN, crate::lang::tr("Открыть")),
                        M::cmd(C_ADMIN, crate::lang::tr("Запустить от имени администратора")),
                        M::off(C_LOCATION, crate::lang::tr("Открыть расположение файла"), has_loc),
                        M::Sep,
                        M::cmd(C_PIN, crate::lang::tr("Закрепить на поле")),
                    ];
                    let _ = src;
                    return self.popup(Popup::Menu { pt, items, ctx: Ctx::App(*a) });
                }
            }
        }
        let item = self.item_at(x, y).filter(|&i| self.edit || !matches!(self.items()[i].kind, Kind::Apps { .. }) || self.list_at(x, y).is_none());
        let items = match item {
            Some(i) => {
                if self.edit {
                    self.sel = Some(i);
                    self.render();
                }
                self.item_menu(i)
            }
            None => self.empty_menu(),
        };
        let ctx = match item {
            Some(i) => Ctx::Item(i),
            None => Ctx::Empty(x, y),
        };
        self.popup(Popup::Menu { pt, items, ctx });
    }

    fn item_menu(&self, i: usize) -> Vec<M> {
        let it = &self.items()[i];
        let mut v = Vec::new();
        match &it.kind {
            Kind::Shortcut { admin, .. } => {
                v.push(M::cmd(C_OPEN, crate::lang::tr("Открыть")));
                v.push(M::cmd(C_ADMIN, crate::lang::tr("Запустить от имени администратора")));
                v.push(M::cmd(C_LOCATION, crate::lang::tr("Открыть расположение файла")));
                if self.edit {
                    v.push(M::Sep);
                    v.push(M::cmd(C_TARGET, crate::lang::tr("Путь или объект…")));
                    v.push(M::cmd(C_ARGS, crate::lang::tr("Параметры запуска…")));
                    v.push(M::check(C_ADMIN_TOGGLE, crate::lang::tr("Всегда от имени администратора"), *admin));
                }
            }
            Kind::Folder { open, .. } => {
                v.push(M::cmd(C_OPEN, crate::lang::tr("Открыть как меню")));
                v.push(M::cmd(C_OPEN_EXPLORER, crate::lang::tr("Открыть в Проводнике")));
                if self.edit {
                    v.push(M::Sep);
                    v.push(M::cmd(C_TARGET, crate::lang::tr("Путь к папке…")));
                    v.push(M::check(C_FOLDER_MODE, crate::lang::tr("По щелчку открывать в Проводнике"), *open == FolderOpen::Explorer));
                }
            }
            Kind::System { .. } => v.push(M::cmd(C_OPEN, crate::lang::tr("Открыть"))),
            Kind::Apps { flow, letters, col_w, row_h } if self.edit => {
                v.push(M::sub(
                    crate::lang::tr("Список программ"),
                    vec![
                        M::check(C_FLOW_COLS, crate::lang::tr("По столбцам (как в газете)"), *flow == Flow::Columns),
                        M::check(C_FLOW_ROWS, crate::lang::tr("По строкам"), *flow == Flow::Rows),
                        M::Sep,
                        M::check(C_LETTERS, crate::lang::tr("Буквы-разделители"), *letters),
                        M::Sep,
                        M::sub(crate::lang::tr("Ширина столбца"), COL_W.iter().enumerate().map(|(k, w)| M::check(C_COLW + k as u32, format!("{w}"), (*col_w - w).abs() < 0.5)).collect()),
                        M::sub(crate::lang::tr("Высота строки"), ROW_H.iter().enumerate().map(|(k, h)| M::check(C_ROWH + k as u32, format!("{h}"), (*row_h - h).abs() < 0.5)).collect()),
                    ],
                ));
            }
            Kind::Group { move_contents } if self.edit => {
                v.push(M::check(C_GROUP_MOVE, crate::lang::tr("Двигать вместе с содержимым"), *move_contents));
                v.push(M::cmd(C_GROUP_ARRANGE, crate::lang::tr("Упорядочить содержимое")));
            }
            _ => {}
        }
        // Закрывать ли меню после запуска: у ярлыка, у списка программ и у группы (для всего внутри).
        if matches!(it.kind, Kind::Shortcut { .. } | Kind::Folder { .. } | Kind::System { .. } | Kind::Apps { .. } | Kind::Group { .. }) {
            let what = if it.is_group() { crate::lang::tr("Как в настройках (для всего в группе)") } else { crate::lang::tr("Как у группы или в настройках") };
            v.push(M::sub(
                crate::lang::tr("После запуска"),
                vec![
                    M::check(C_CLOSE_RULE, what, it.close.is_none()),
                    M::check(C_CLOSE_RULE + 1, crate::lang::tr("Закрывать меню"), it.close == Some(true)),
                    M::check(C_CLOSE_RULE + 2, crate::lang::tr("Не закрывать меню"), it.close == Some(false)),
                ],
            ));
        }
        if !self.edit {
            if !v.is_empty() {
                v.push(M::Sep);
            }
            v.push(M::cmd(C_EDIT_TOGGLE, crate::lang::tr("Изменить раскладку")));
            v.push(M::cmd(C_DELETE, crate::lang::tr("Убрать с поля")));
            return v;
        }
        if !v.is_empty() {
            v.push(M::Sep);
        }
        let labeled = !matches!(it.kind, Kind::Apps { .. } | Kind::Search);
        if labeled {
            v.push(M::cmd(C_RENAME, crate::lang::tr("Переименовать…\tF2")));
            let pos = [
                (crate::lang::tr("Снизу"), LabelPos::Below),
                (crate::lang::tr("Сверху"), LabelPos::Above),
                (crate::lang::tr("Справа"), LabelPos::Right),
                (crate::lang::tr("Слева"), LabelPos::Left),
                (crate::lang::tr("На картинке"), LabelPos::Inside),
                (crate::lang::tr("Скрыть"), LabelPos::Hidden),
            ];
            let mut label: Vec<M> = pos.iter().enumerate().map(|(k, (n, p))| M::check(C_LABEL_POS + k as u32, *n, it.label_pos == *p)).collect();
            label.push(M::Sep);
            let cur = if it.label_size > 0.0 { it.label_size } else { 0.0 };
            let mut sizes = vec![M::check(C_LABEL_SIZE, crate::lang::tr("Как в настройках"), cur == 0.0)];
            sizes.extend(LABEL_SIZES.iter().enumerate().map(|(k, s)| M::check(C_LABEL_SIZE + 1 + k as u32, format!("{s}"), (cur - s).abs() < 0.1)));
            label.push(M::sub(crate::lang::tr("Размер"), sizes));
            label.push(M::check(C_LABEL_BOLD, crate::lang::tr("Жирная"), it.label_bold));
            label.push(M::off(C_LABEL_RESET, crate::lang::tr("Вернуть на место"), it.label_dx != 0.0 || it.label_dy != 0.0));
            v.push(M::sub(crate::lang::tr("Подпись"), label));
        }
        if !matches!(it.kind, Kind::Apps { .. } | Kind::Search | Kind::Group { .. } | Kind::Text) {
            let fits = [(crate::lang::tr("Вписать"), Fit::Contain), (crate::lang::tr("Заполнить"), Fit::Cover), (crate::lang::tr("Растянуть"), Fit::Stretch)];
            let mut pic = vec![M::cmd(C_IMG_PICK, crate::lang::tr("Выбрать картинку…")), M::off(C_IMG_RESET, crate::lang::tr("Своя картинка: убрать"), !it.image.is_empty()), M::Sep];
            pic.extend(fits.iter().enumerate().map(|(k, (n, f))| M::check(C_FIT + k as u32, *n, it.fit == *f)));
            pic.push(M::Sep);
            pic.push(M::sub(
                crate::lang::tr("Размер значка"),
                ICON_SCALES.iter().enumerate().map(|(k, s)| M::check(C_ICON_SCALE + k as u32, format!("{}%", (s * 100.0).round()), (it.icon_scale - s).abs() < 0.01)).collect(),
            ));
            v.push(M::sub(crate::lang::tr("Картинка"), pic));
        }
        v.push(M::sub(crate::lang::tr("Фон"), vec![M::cmd(C_COLOR, crate::lang::tr("Цвет…")), M::off(C_COLOR_NONE, crate::lang::tr("Без фона"), !it.color.is_empty())]));
        v.push(M::Sep);
        v.push(M::cmd(C_FRONT, crate::lang::tr("Поверх остальных")));
        v.push(M::cmd(C_BACK, crate::lang::tr("Под остальными")));
        v.push(M::cmd(C_DUP, crate::lang::tr("Копия")));
        v.push(M::cmd(C_DELETE, crate::lang::tr("Удалить\tDel")));
        v
    }

    fn empty_menu(&self) -> Vec<M> {
        let special: Vec<M> = shell::SPECIAL.iter().enumerate().map(|(k, (n, _))| M::cmd(C_ADD_SPECIAL + k as u32, crate::lang::tr(n))).collect();
        let sys: Vec<M> = Sys::ALL.iter().enumerate().map(|(k, s)| M::cmd(C_ADD_SYS + k as u32, s.name())).collect();
        let add = vec![
            M::cmd(C_ADD_SHORTCUT, crate::lang::tr("Ярлык: программа или файл…")),
            M::cmd(C_ADD_FOLDER, crate::lang::tr("Папку как меню…")),
            M::sub(crate::lang::tr("Особую папку"), special),
            M::sub(crate::lang::tr("Кнопку"), sys),
            M::Sep,
            M::cmd(C_ADD_APPS, crate::lang::tr("Список программ")),
            M::cmd(C_ADD_SEARCH, crate::lang::tr("Поле поиска")),
            M::cmd(C_ADD_GROUP, crate::lang::tr("Группу (рамку)")),
            M::cmd(C_ADD_TEXT, crate::lang::tr("Надпись")),
        ];
        let mut pages: Vec<M> = self.layout.pages.iter().enumerate().take(20).map(|(k, p)| {
            let name = if p.name.is_empty() { crate::lang::trf("Страница {}", &[&(k + 1)]) } else { crate::lang::tr_dyn(&p.name) };
            M::check(C_PAGE_GO + k as u32, name, k == self.page)
        }).collect();
        pages.push(M::Sep);
        pages.push(M::cmd(C_PAGE_ADD, crate::lang::tr("Добавить страницу")));
        pages.push(M::cmd(C_PAGE_RENAME, crate::lang::tr("Переименовать эту…")));
        pages.push(M::off(C_PAGE_DEL, crate::lang::tr("Удалить эту"), self.layout.pages.len() > 1));
        let mut v = Vec::new();
        v.push(M::sub(crate::lang::tr("Добавить"), add));
        v.push(M::Sep);
        v.push(M::check(C_EDIT_TOGGLE, crate::lang::tr("Изменить раскладку\tCtrl+E"), self.edit));
        if self.edit {
            v.push(M::off(C_UNDO, crate::lang::tr("Отменить\tCtrl+Z"), !self.undo.is_empty()));
            v.push(M::cmd(C_MENU_SIZE, crate::lang::tr("Размер меню…")));
        }
        v.push(M::sub(crate::lang::tr("Страницы"), pages));
        v.push(M::cmd(C_SETTINGS, crate::lang::tr("Настройки…")));
        v.push(M::Sep);
        v.push(M::cmd(C_FOLDER_CFG, crate::lang::tr("Открыть папку настроек")));
        v.push(M::cmd(C_WINSTART, crate::lang::tr("Открыть «Пуск» Windows")));
        v.push(M::Sep);
        v.push(M::cmd(C_QUIT, crate::lang::tr("Выход из Best Start")));
        v
    }

    fn tray_menu(&mut self) {
        let items = vec![
            M::cmd(C_SHOW, crate::lang::tr("Открыть меню")),
            M::cmd(C_EDIT_TOGGLE, crate::lang::tr("Изменить раскладку")),
            M::cmd(C_SETTINGS, crate::lang::tr("Настройки…")),
            M::Sep,
            M::check(C_AUTOSTART, crate::lang::tr("Запускать вместе с Windows"), winutil::autostart_enabled()),
            M::cmd(C_FOLDER_CFG, crate::lang::tr("Открыть папку настроек")),
            M::cmd(C_WINSTART, crate::lang::tr("Открыть «Пуск» Windows")),
            M::Sep,
            M::cmd(C_QUIT, crate::lang::tr("Выход")),
        ];
        self.popup(Popup::Menu { pt: winutil::cursor(), items, ctx: Ctx::Tray });
    }

    fn command(&mut self, id: u32, ctx: Ctx) {
        self.cancel_press();
        if let Ctx::App(a) = ctx {
            if a >= self.apps.len() {
                return;
            }
        }
        let item = match ctx {
            Ctx::Item(i) if i < self.items().len() => Some(i),
            _ => None,
        };
        // Команды, которые не меняют раскладку.
        match id {
            C_OPEN => match ctx {
                Ctx::Item(i) => return self.activate(i),
                Ctx::App(a) => {
                    let t = self.apps[a].target.clone();
                    self.count(&t);
                    let r = shell::launch(self.hwnd, &t, "", "", false);
                    return self.launched(r);
                }
                _ => return,
            },
            C_ADMIN => {
                let t = match ctx {
                    Ctx::Item(i) => match &self.items()[i].kind {
                        Kind::Shortcut { target, .. } => target.clone(),
                        _ => return,
                    },
                    Ctx::App(a) => self.apps[a].target.clone(),
                    _ => return,
                };
                self.close_hint = item.map(|i| self.close_rule(i));
                let (args, wd) = match item.map(|i| &self.items()[i].kind) {
                    Some(Kind::Shortcut { args, workdir, .. }) => (args.clone(), workdir.clone()),
                    _ => (String::new(), String::new()),
                };
                let r = shell::launch(self.hwnd, &t, &args, &wd, true);
                return self.launched(r);
            }
            C_LOCATION => {
                let loc = match ctx {
                    Ctx::App(a) => self.apps[a].location.clone(),
                    Ctx::Item(i) => match &self.items()[i].kind {
                        Kind::Shortcut { target, .. } => {
                            let low = target.to_lowercase();
                            if low.starts_with("shell:appsfolder\\") {
                                self.apps.iter().find(|a| a.target.eq_ignore_ascii_case(target)).and_then(|a| a.location.clone())
                            } else {
                                Some(target.clone())
                            }
                        }
                        _ => None,
                    },
                    _ => None,
                };
                match loc {
                    Some(l) => {
                        shell::open_location(&l);
                        self.hide();
                    }
                    None => self.toast(crate::lang::tr("У этой программы нет файла ярлыка")),
                }
                return;
            }
            C_OPEN_EXPLORER => {
                if let Some(Kind::Folder { path, .. }) = item.map(|i| &self.items()[i].kind) {
                    shell::open_in_explorer(path);
                    self.hide();
                }
                return;
            }
            C_PIN => {
                if let Ctx::App(a) = ctx {
                    let t = self.apps[a].target.clone();
                    let (x, y) = self.free_spot(80.0, 80.0);
                    self.pin_at(t, x, y);
                }
                return;
            }
            C_SHOW => return self.show(),
            C_EDIT_TOGGLE => {
                if !self.visible {
                    self.show();
                }
                return if self.edit { self.finish_edit() } else { self.set_edit(true) };
            }
            C_UNDO => return self.undo(),
            C_SETTINGS => {
                if !self.visible {
                    self.show();
                }
                return self.open_panel();
            }
            C_FOLDER_CFG => {
                shell::open_in_explorer(&self.dir.display().to_string());
                return self.hide();
            }
            C_WINSTART => return self.system(Sys::WindowsStart, None),
            C_QUIT => {
                self.hide();
                unsafe { PostQuitMessage(0) };
                return;
            }
            C_AUTOSTART => {
                if let Err(e) = winutil::set_autostart(!winutil::autostart_enabled()) {
                    self.notify(&crate::lang::trf("Автозапуск: {}", &[&e]));
                }
                return;
            }
            C_MOD_INFO => {
                let msg = if hooks::mod_active() {
                    crate::lang::tr("Мод Windhawk перехватывает «Пуск» в Проводнике: клавиша Win, мышь, палец и перо открывают это меню без мелькания.")
                } else {
                    crate::lang::tr("Мод не найден. Установите Windhawk и мод из папки windhawk-mod (см. README): так перо и палец будут открывать это меню без мелькания обычного «Пуска».")
                };
                return self.toast(msg);
            }
            C_ADD_SHORTCUT => {
                if let Ctx::Empty(x, y) = ctx {
                    self.popup(Popup::Pick { what: PickFor::Shortcut(x, y) });
                }
                return;
            }
            C_ADD_FOLDER => {
                if let Ctx::Empty(x, y) = ctx {
                    self.popup(Popup::Pick { what: PickFor::Folder(x, y) });
                }
                return;
            }
            C_IMG_PICK => {
                if let Some(i) = item {
                    self.popup(Popup::Pick { what: PickFor::Image(i) });
                }
                return;
            }
            C_RENAME => {
                if let Some(i) = item {
                    let cur = self.items()[i].label.clone();
                    let cur = if cur.is_empty() { self.label_of(&self.items()[i]) } else { cur };
                    self.ask(InputFor::Rename(i), crate::lang::tr("Подпись"), cur, crate::lang::tr("Пусто — имя по умолчанию. Enter — готово, Esc — отмена"));
                }
                return;
            }
            C_COLOR => {
                if let Some(i) = item {
                    self.open_picker(crate::picker::ColorFor::Item(i));
                }
                return;
            }
            C_ARGS => {
                if let Some(Kind::Shortcut { args, .. }) = item.map(|i| &self.items()[i].kind) {
                    let a = args.clone();
                    self.ask(InputFor::Args(item.unwrap()), crate::lang::tr("Параметры запуска"), a, crate::lang::tr("Например: --profile work. Можно %ПЕРЕМЕННЫЕ%"));
                }
                return;
            }
            C_TARGET => {
                if let Some(i) = item {
                    let cur = match &self.items()[i].kind {
                        Kind::Shortcut { target, .. } => target.clone(),
                        Kind::Folder { path, .. } => path.clone(),
                        _ => return,
                    };
                    self.ask(InputFor::Target(i), crate::lang::tr("Путь или объект"), cur, crate::lang::tr("Путь, адрес, shell:Папка, shell:AppsFolder\\…, ::{CLSID}, %ПЕРЕМЕННАЯ%"));
                }
                return;
            }
            C_MENU_SIZE => {
                let s = &self.layout.settings;
                let cur = format!("{}×{}", s.width, s.height);
                return self.ask(InputFor::MenuSize, crate::lang::tr("Размер меню (ширина×высота)"), cur, crate::lang::tr("В точках при масштабе 100 %. Края меню можно и тащить"));
            }
            C_ACCENT => {
                let cur = self.layout.theme.accent.clone();
                return self.ask(InputFor::Accent, crate::lang::tr("Цвет акцента"), cur, crate::lang::tr("#rrggbb. Остальные цвета — в layout.toml, раздел [theme]"));
            }
            C_FONT => {
                let cur = self.layout.settings.font.clone();
                return self.ask(InputFor::Font, crate::lang::tr("Шрифт"), cur, crate::lang::tr("Имя установленного шрифта, например Segoe UI Variable Text"));
            }
            C_LABEL_DEFAULT => {
                let cur = format!("{}", self.layout.settings.label_size);
                return self.ask(InputFor::LabelSize, crate::lang::tr("Размер подписей по умолчанию"), cur, crate::lang::tr("У каждого ярлыка можно задать свой: Подпись → Размер"));
            }
            C_PAGE_RENAME => {
                let cur = self.layout.pages[self.page].name.clone();
                return self.ask(InputFor::PageName, crate::lang::tr("Имя страницы"), cur, "");
            }
            id if (C_PWR..C_PWR + 20).contains(&id) => {
                if let Some(s) = Sys::ALL.get((id - C_PWR) as usize) {
                    let r = shell::system(self.hwnd, *s);
                    self.launched(r);
                }
                return;
            }
            id if (C_PAGE_GO..C_PAGE_GO + 20).contains(&id) => return self.go_page((id - C_PAGE_GO) as usize),
            _ => {}
        }
        // Дальше — изменения раскладки.
        self.snapshot();
        let mut s = self.layout.settings.clone();
        match id {
            C_DELETE => {
                if let Some(i) = item {
                    self.items_mut().remove(i);
                    self.sel = None;
                    self.hover = None;
                    self.scroll.clear();
                }
            }
            C_DUP => {
                if let Some(i) = item {
                    let mut it = self.items()[i].clone();
                    it.x = (it.x + 16.0).min(s.width - it.w);
                    it.y = (it.y + 16.0).min(s.height - it.h);
                    self.items_mut().push(it);
                    self.sel = Some(self.items().len() - 1);
                }
            }
            C_FRONT => {
                if let Some(i) = item {
                    let it = self.items_mut().remove(i);
                    self.items_mut().push(it);
                    self.sel = Some(self.items().len() - 1);
                    self.scroll.clear();
                }
            }
            C_BACK => {
                if let Some(i) = item {
                    let it = self.items_mut().remove(i);
                    self.items_mut().insert(0, it);
                    self.sel = Some(0);
                    self.scroll.clear();
                }
            }
            id if (C_LABEL_POS..C_LABEL_POS + 6).contains(&id) => {
                let pos = [LabelPos::Below, LabelPos::Above, LabelPos::Right, LabelPos::Left, LabelPos::Inside, LabelPos::Hidden][(id - C_LABEL_POS) as usize];
                if let Some(i) = item {
                    let it = &mut self.items_mut()[i];
                    it.label_pos = pos;
                    it.label_dx = 0.0;
                    it.label_dy = 0.0;
                    // Подпись сбоку — плитка шире, как строка списка.
                    if matches!(pos, LabelPos::Right | LabelPos::Left) && it.w <= it.h * 1.2 {
                        it.w = (it.h * 4.0).max(160.0).min(s.width - it.x);
                        it.h = it.h.min(48.0);
                    }
                }
            }
            id if (C_LABEL_SIZE..C_LABEL_SIZE + 1 + LABEL_SIZES.len() as u32).contains(&id) => {
                if let Some(i) = item {
                    self.items_mut()[i].label_size = if id == C_LABEL_SIZE { 0.0 } else { LABEL_SIZES[(id - C_LABEL_SIZE - 1) as usize] };
                }
            }
            C_LABEL_BOLD => {
                if let Some(i) = item {
                    let it = &mut self.items_mut()[i];
                    it.label_bold = !it.label_bold;
                }
            }
            C_LABEL_RESET => {
                if let Some(i) = item {
                    let it = &mut self.items_mut()[i];
                    it.label_dx = 0.0;
                    it.label_dy = 0.0;
                }
            }
            C_IMG_RESET => {
                if let Some(i) = item {
                    self.items_mut()[i].image.clear();
                }
            }
            id if (C_FIT..C_FIT + 3).contains(&id) => {
                if let Some(i) = item {
                    self.items_mut()[i].fit = [Fit::Contain, Fit::Cover, Fit::Stretch][(id - C_FIT) as usize];
                }
            }
            id if (C_ICON_SCALE..C_ICON_SCALE + ICON_SCALES.len() as u32).contains(&id) => {
                if let Some(i) = item {
                    self.items_mut()[i].icon_scale = ICON_SCALES[(id - C_ICON_SCALE) as usize];
                }
            }
            C_COLOR_NONE => {
                if let Some(i) = item {
                    self.items_mut()[i].color.clear();
                }
            }
            id if (C_CLOSE_RULE..C_CLOSE_RULE + 3).contains(&id) => {
                if let Some(i) = item {
                    self.items_mut()[i].close = [None, Some(true), Some(false)][(id - C_CLOSE_RULE) as usize];
                }
            }
            C_ADMIN_TOGGLE => {
                if let Some(Kind::Shortcut { admin, .. }) = item.map(|i| &mut self.layout.pages[self.page].items[i].kind) {
                    *admin = !*admin;
                }
            }
            C_FOLDER_MODE => {
                if let Some(Kind::Folder { open, .. }) = item.map(|i| &mut self.layout.pages[self.page].items[i].kind) {
                    *open = if *open == FolderOpen::Menu { FolderOpen::Explorer } else { FolderOpen::Menu };
                }
            }
            C_FLOW_COLS | C_FLOW_ROWS | C_LETTERS => {
                if let Some(Kind::Apps { flow, letters, .. }) = item.map(|i| &mut self.layout.pages[self.page].items[i].kind) {
                    match id {
                        C_FLOW_COLS => *flow = Flow::Columns,
                        C_FLOW_ROWS => *flow = Flow::Rows,
                        _ => *letters = !*letters,
                    }
                }
                self.scroll.clear();
            }
            id if (C_COLW..C_COLW + COL_W.len() as u32).contains(&id) => {
                if let Some(Kind::Apps { col_w, .. }) = item.map(|i| &mut self.layout.pages[self.page].items[i].kind) {
                    *col_w = COL_W[(id - C_COLW) as usize];
                }
            }
            id if (C_ROWH..C_ROWH + ROW_H.len() as u32).contains(&id) => {
                if let Some(Kind::Apps { row_h, .. }) = item.map(|i| &mut self.layout.pages[self.page].items[i].kind) {
                    *row_h = ROW_H[(id - C_ROWH) as usize];
                }
            }
            C_GROUP_MOVE => {
                if let Some(Kind::Group { move_contents }) = item.map(|i| &mut self.layout.pages[self.page].items[i].kind) {
                    *move_contents = !*move_contents;
                }
            }
            C_GROUP_ARRANGE => {
                if let Some(g) = item {
                    self.arrange_group(g);
                }
            }
            id if (C_ADD_SPECIAL..C_ADD_SPECIAL + shell::SPECIAL.len() as u32).contains(&id) => {
                if let Ctx::Empty(x, y) = ctx {
                    let (_, path) = shell::SPECIAL[(id - C_ADD_SPECIAL) as usize];
                    self.add(Kind::Folder { path: path.into(), open: FolderOpen::Menu }, x, y, 80.0, 80.0);
                }
            }
            id if (C_ADD_SYS..C_ADD_SYS + Sys::ALL.len() as u32).contains(&id) => {
                if let Ctx::Empty(x, y) = ctx {
                    self.add(Kind::System { action: Sys::ALL[(id - C_ADD_SYS) as usize] }, x, y, 80.0, 80.0);
                }
            }
            C_ADD_APPS => {
                if let Ctx::Empty(x, y) = ctx {
                    self.add(Kind::Apps { col_w: 210.0, row_h: 34.0, flow: Flow::Columns, letters: true }, x, y, 440.0, 300.0);
                }
            }
            C_ADD_SEARCH => {
                if let Ctx::Empty(x, y) = ctx {
                    self.add(Kind::Search, x, y, 320.0, 36.0);
                }
            }
            C_ADD_GROUP => {
                if let Ctx::Empty(x, y) = ctx {
                    self.add(Kind::Group { move_contents: true }, x, y, 280.0, 200.0);
                }
            }
            C_ADD_TEXT => {
                if let Ctx::Empty(x, y) = ctx {
                    self.add(Kind::Text, x, y, 160.0, 32.0);
                    let i = self.items().len() - 1;
                    self.items_mut()[i].label = crate::lang::tr("Надпись").into();
                    self.items_mut()[i].label_pos = LabelPos::Right;
                }
            }
            id if (C_GRID..C_GRID + GRIDS.len() as u32).contains(&id) => s.grid = GRIDS[(id - C_GRID) as usize],
            id if (C_MARGIN..C_MARGIN + MARGINS.len() as u32).contains(&id) => s.margin = MARGINS[(id - C_MARGIN) as usize],
            id if (C_PLACE..C_PLACE + 3).contains(&id) => s.place = [Place::Start, Place::Center, Place::Cursor][(id - C_PLACE) as usize],
            id if (C_OPACITY..C_OPACITY + OPACITY.len() as u32).contains(&id) => s.opacity = OPACITY[(id - C_OPACITY) as usize],
            C_BACKDROP => s.backdrop = if s.backdrop == Backdrop::Solid { Backdrop::Acrylic } else { Backdrop::Solid },
            C_CLOSE_AFTER => s.close_after_launch = !s.close_after_launch,
            C_TYPE_SEARCH => s.type_to_search = !s.type_to_search,
            C_RUN_SEARCH => s.run_from_search = !s.run_from_search,
            C_RANK => s.rank_by_use = !s.rank_by_use,
            C_HIDDEN => s.show_hidden = !s.show_hidden,
            C_TRAY => s.tray_icon = !s.tray_icon,
            C_PAGE_ADD => {
                let n = self.layout.pages.len();
                self.layout.pages.push(config::Page { name: crate::lang::trf("Страница {}", &[&(n + 1)]), items: vec![] });
                self.page = n;
                self.sel = None;
            }
            C_PAGE_DEL => {
                if self.layout.pages.len() > 1 {
                    let p = self.page;
                    self.layout.pages.remove(p);
                    self.page = p.min(self.layout.pages.len() - 1);
                    self.sel = None;
                }
            }
            _ => {
                self.undo.pop();
                return;
            }
        }
        self.layout.settings = s;
        self.after_layout_change();
    }

    pub(crate) fn panel_command(&mut self, c: PanelCmd) {
        match c {
            PanelCmd::Export(all) => self.popup(Popup::Export(all)),
            PanelCmd::StartButton => self.popup(Popup::Pick { what: PickFor::StartButton }),
            PanelCmd::Background => self.popup(Popup::Pick { what: PickFor::Background }),
            PanelCmd::StartFolder => {
                let d = self.dir.join("StartButtons");
                let _ = std::fs::create_dir_all(&d);
                shell::open_in_explorer(&d.display().to_string());
            }
            PanelCmd::Import => self.popup(Popup::Pick { what: PickFor::Import }),
            PanelCmd::Folder => shell::open_in_explorer(&self.dir.display().to_string()),
        }
    }

    fn add(&mut self, kind: Kind, x: f32, y: f32, w: f32, h: f32) {
        let s = &self.layout.settings;
        let (w, h) = (w.min(s.width), h.min(s.height));
        let x = self.snap(x.clamp(0.0, (s.width - w).max(0.0)));
        let y = self.snap(y.clamp(0.0, (s.height - h).max(0.0)));
        self.items_mut().push(Item::new(kind, x, y, w, h));
        self.sel = Some(self.items().len() - 1);
        if !self.edit {
            self.edit = true;
        }
    }

    /// Ярлыки внутри группы — ровными рядами по порядку чтения.
    fn arrange_group(&mut self, g: usize) {
        let group = self.items()[g].clone();
        let grid = self.layout.settings.grid.max(4.0);
        let mut inside: Vec<usize> = (0..self.items().len()).filter(|&j| j != g && !self.items()[j].is_group() && self.items()[j].inside(&group)).collect();
        inside.sort_by(|&a, &b| {
            let (ia, ib) = (&self.items()[a], &self.items()[b]);
            ia.y.partial_cmp(&ib.y).unwrap_or(std::cmp::Ordering::Equal).then(ia.x.partial_cmp(&ib.x).unwrap_or(std::cmp::Ordering::Equal))
        });
        let top = group.y + self.label_size(&group) * 1.4 + 12.0;
        let (mut x, mut y, mut row_h) = (group.x + grid, top, 0.0f32);
        for j in inside {
            let (w, h) = (self.items()[j].w, self.items()[j].h);
            if x + w > group.x + group.w - grid / 2.0 && x > group.x + grid {
                x = group.x + grid;
                y += row_h + grid;
                row_h = 0.0;
            }
            let it = &mut self.items_mut()[j];
            it.x = x;
            it.y = y;
            x += w + grid;
            row_h = row_h.max(h);
        }
        let need = y + row_h + grid - group.y;
        if need > group.h {
            self.items_mut()[g].h = need.min(self.layout.settings.height - group.y);
        }
    }

    fn popup_choice(&mut self, ctx: Ctx, choice: Option<Choice>) {
        match choice {
            Some(Choice::Cmd(id)) => self.command(id, ctx),
            Some(Choice::Shell(item)) => self.open_shell(item),
            None => self.close_hint = None,
        }
    }

    fn open_shell(&mut self, item: windows::Win32::UI::Shell::IShellItem) {
        let r = shell::launch_item(self.hwnd, &item);
        self.launched(r);
    }

    fn picked(&mut self, what: PickFor, path: Option<String>) {
        let Some(path) = path else { return };
        match what {
            PickFor::Shortcut(x, y) => {
                self.snapshot();
                self.add(Kind::Shortcut { target: path, args: String::new(), workdir: String::new(), admin: false }, x - 40.0, y - 40.0, 80.0, 80.0);
            }
            PickFor::Folder(x, y) => {
                self.snapshot();
                self.add(Kind::Folder { path, open: FolderOpen::Menu }, x - 40.0, y - 40.0, 80.0, 80.0);
            }
            PickFor::Image(i) => {
                self.snapshot();
                // Картинку копируем к настройкам: раскладка не сломается, если оригинал переместят.
                let stored = self.store_image(&path);
                if let Some(it) = self.items_mut().get_mut(i) {
                    it.image = stored;
                }
            }
            PickFor::StartButton => {
                // Копия — в папку картинок кнопки, чтобы появилась в списке.
                let src = std::path::Path::new(&path);
                let dir = self.dir.join("StartButtons");
                let _ = std::fs::create_dir_all(&dir);
                let Some(name) = src.file_name() else { return };
                let dest = dir.join(name);
                if dest != src {
                    if let Err(e) = std::fs::copy(src, &dest) {
                        return self.toast(&crate::lang::trf("Не удалось скопировать картинку: {}", &[&e]));
                    }
                }
                self.snapshot();
                self.layout.settings.start_button = name.to_string_lossy().into_owned();
            }
            PickFor::Background => {
                self.snapshot();
                self.layout.settings.bg_image = self.store_image(&path);
            }
            PickFor::Import => match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| config::parse_backup(&t)) {
                Ok(b) => {
                    if b.pages.is_empty() {
                        return self.toast(crate::lang::tr("В файле нет страниц"));
                    }
                    self.snapshot();
                    let all = b.settings.is_some();
                    if let (Some(st), Some(th)) = (b.settings, b.theme) {
                        // Весь файл настроек: оформление, поведение, цвета.
                        self.layout.settings = st;
                        self.layout.theme = th;
                    }
                    self.layout.pages = b.pages;
                    if !b.recent_colors.is_empty() || !b.saved_colors.is_empty() {
                        self.state.recent_colors = b.recent_colors;
                        self.state.saved_colors = b.saved_colors;
                        config::save_state(&self.dir, &self.state);
                    }
                    self.page = 0;
                    self.apply_settings();
                    self.toast(crate::lang::tr(if all { crate::lang::tr("Загружены раскладка и все настройки") } else { crate::lang::tr("Загружена раскладка") }));
                }
                Err(e) => return self.toast(&crate::lang::trf("Не удалось прочитать файл: {}", &[&e])),
            },
        }
        self.after_layout_change();
    }

    fn store_image(&self, path: &str) -> String {
        let src = std::path::Path::new(path);
        // Значки из программ и ярлыки — по исходному пути.
        let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if matches!(ext.as_str(), "exe" | "dll" | "icl" | "cpl" | "lnk" | "url") || !src.is_file() {
            return path.to_string();
        }
        let dir = self.dir.join("images");
        let _ = std::fs::create_dir_all(&dir);
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
        let mut dest = dir.join(&name);
        let mut k = 1;
        while dest.exists() && std::fs::read(&dest).ok() != std::fs::read(src).ok() {
            dest = dir.join(format!("{k}-{name}"));
            k += 1;
        }
        if std::fs::copy(src, &dest).is_ok() { format!("images\\{}", dest.file_name().unwrap().to_string_lossy()) } else { path.to_string() }
    }

    fn dropped(&mut self, files: Vec<String>, x: f32, y: f32) {
        if files.is_empty() {
            return;
        }
        self.snapshot();
        for (k, f) in files.into_iter().enumerate() {
            let off = k as f32 * 88.0;
            let p = std::path::Path::new(&f);
            let kind = if p.is_dir() {
                Kind::Folder { path: f, open: FolderOpen::Menu }
            } else {
                Kind::Shortcut { target: f, args: String::new(), workdir: String::new(), admin: false }
            };
            self.add(kind, x - 40.0 + off, y - 40.0, 80.0, 80.0);
        }
        self.after_layout_change();
    }
}

fn view_accent(l: &Layout) -> [f32; 4] {
    config::parse_color(&l.theme.accent).unwrap_or([0.35, 0.66, 1.0, 1.0])
}

pub fn clipboard_text() -> Option<String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        OpenClipboard(None).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT).ok().and_then(|h| {
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            let _ = GlobalUnlock(mem);
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}

/// Меню и окна выбора — вне заимствования состояния: у них свой цикл сообщений.
fn run_popup(hwnd: HWND) {
    let Some(Some((popup, icon_px, hidden))) = with_app(|a| {
        let p = a.popup.take()?;
        a.modal += 1;
        Some((p, ((16.0 * a.scale) / 4.0).ceil() as u32 * 4, a.layout.settings.show_hidden))
    }) else {
        return;
    };
    match popup {
        Popup::Menu { pt, items, ctx } => {
            let choice = menus::track(hwnd, pt, items, icon_px, hidden);
            with_app(|a| {
                a.modal -= 1;
                a.popup_choice(ctx, choice);
            });
        }
        Popup::Pick { what } => {
            let kind = match what {
                PickFor::Shortcut(..) => Pick::File,
                PickFor::Folder(..) => Pick::Folder,
                PickFor::Image(_) | PickFor::StartButton | PickFor::Background => Pick::Image,
                PickFor::Import => Pick::Layout,
            };
            let path = shell::pick(hwnd, kind);
            with_app(|a| {
                a.modal -= 1;
                if a.visible {
                    winutil::force_foreground(a.hwnd);
                }
                a.picked(what, path);
            });
        }
        Popup::Export(all) => {
            let name = if all { crate::lang::tr("Best Start — все настройки.toml") } else { crate::lang::tr("Best Start — раскладка.toml") };
            let path = shell::save_as(hwnd, name);
            with_app(|a| {
                a.modal -= 1;
                if let Some(p) = path {
                    let text = config::backup_text(&a.layout, &a.state, all);
                    if let Err(e) = config::write_atomic(std::path::Path::new(&p), &text) {
                        a.toast(&crate::lang::trf("Не удалось сохранить: {}", &[&e]));
                    }
                }
                if a.visible {
                    winutil::force_foreground(a.hwnd);
                }
            });
        }
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let toggle = hooks::toggle_message();
    if msg == toggle && toggle != 0 {
        with_app(|a| a.toggle(wp.0));
        return LRESULT(0);
    }
    if msg == TASKBAR_CREATED.load(Ordering::Relaxed) && msg != 0 {
        with_app(|a| {
            if let Some(t) = &mut a.tray {
                t.add();
            }
        });
        return LRESULT(0);
    }
    match msg {
        WM_APP_POPUP => {
            run_popup(hwnd);
            return LRESULT(0);
        }
        WM_INITMENUPOPUP => {
            menus::on_init_popup(HMENU(wp.0 as *mut _));
            return LRESULT(0);
        }
        WM_APP_APPS => {
            with_app(|a| a.apps_loaded());
            return LRESULT(0);
        }
        WM_APP_CARET => {
            with_app(|a| a.caret_tick());
            return LRESULT(0);
        }
        crate::startbtn::WM_APP_BARS => {
            with_app(|a| a.start_buttons_sync());
            return LRESULT(0);
        }
        WM_APP_SHOW => {
            with_app(|a| if a.visible { a.hide() } else { a.show() });
            return LRESULT(0);
        }
        WM_APP_EDIT => {
            with_app(|a| {
                if !a.visible {
                    a.show();
                }
                a.set_edit(true);
            });
            return LRESULT(0);
        }
        WM_APP_TRAY => {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => {
                    with_app(|a| a.toggle(FROM_TRAY));
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    with_app(|a| a.tray_menu());
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                // Прятать меню прямо сейчас нельзя: фокус ещё переходит, и Windows отдала бы его следующему окну —
                // игре под меню, — а щелчок по панели задач пропал бы. Решаем, когда фокус уже перешёл.
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_APP_DEACTIVATE, WPARAM(0), LPARAM(0));
                }
            }
            // Дальше — обработка по умолчанию: при активации окно получает фокус клавиатуры.
        }
        WM_APP_DEACTIVATE => {
            let busy = with_app(|a| {
                let fg = unsafe { GetForegroundWindow() };
                // Фокус ушёл в окно настроек или другое своё окно — меню остаётся. В режиме правки тоже: можно
                // перетаскивать файлы из Проводника. И сразу после запуска с «не закрывать».
                if !a.visible || a.modal != 0 || a.edit || a.holding() || a.ours(fg) {
                    a.focus_wait = 0;
                    return false;
                }
                // Впереди пока никого: фокус ещё переходит.
                if fg.is_invalid() && a.focus_wait < 10 {
                    a.focus_wait += 1;
                    return true;
                }
                a.focus_wait = 0;
                a.hide_unfocused();
                false
            });
            if busy != Some(false) {
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_DEACT, 30, None);
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_ACTIVATE as isize),
        WM_TABLET_QUERYSYSTEMGESTURESTATUS => return LRESULT(TABLET_FLAGS),
        WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED => {
            if with_app(|a| a.pointer(msg, wp, lp)).is_some() {
                return LRESULT(0);
            }
        }
        WM_POINTERHWHEEL | WM_MOUSEHWHEEL => {
            // Наклон колеса или жест вбок: вправо — дальше по списку.
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
            with_app(|a| a.wheel(-delta, x, y));
            return LRESULT(0);
        }
        WM_POINTERWHEEL | WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
            with_app(|a| a.wheel(delta, x, y));
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(true) = with_app(|a| a.key(wp.0 as u16)) {
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32) {
                with_app(|a| a.char(c));
            }
            return LRESULT(0);
        }
        WM_CONTEXTMENU => {
            // Клавиша меню на клавиатуре (у мыши и пера меню показываем сами).
            if lp.0 == -1 {
                with_app(|a| a.key(VK_APPS.0));
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            match wp.0 {
                TIMER_HOLD => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_HOLD);
                    }
                    with_app(|a| a.hold());
                }
                TIMER_APPS => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_APPS);
                    }
                    with_app(|a| a.apps_loaded());
                }
                TIMER_KEEP => {
                    with_app(|a| a.keep_tick());
                }
                TIMER_FLING => {
                    with_app(|a| a.fling_tick());
                }
                TIMER_RAISE => {
                    if with_app(|a| a.raise_tick()) == Some(false) {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_RAISE);
                        }
                    }
                }
                TIMER_STAGE => {
                    with_app(|a| a.stage_tick());
                }
                TIMER_WARM => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_WARM);
                    }
                    with_app(|a| a.warm());
                }
                TIMER_DEACT => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_DEACT);
                        let _ = PostMessageW(Some(hwnd), WM_APP_DEACTIVATE, WPARAM(0), LPARAM(0));
                    }
                }
                TIMER_TOAST => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_TOAST);
                    }
                    with_app(|a| {
                        a.toast = None;
                        a.render();
                    });
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_DROPFILES => {
            let drop = HDROP(wp.0 as *mut _);
            let mut files = Vec::new();
            let mut pt = POINT::default();
            unsafe {
                let n = DragQueryFileW(drop, u32::MAX, None);
                for i in 0..n {
                    let len = DragQueryFileW(drop, i, None) as usize;
                    let mut buf = vec![0u16; len + 1];
                    DragQueryFileW(drop, i, Some(&mut buf));
                    files.push(String::from_utf16_lossy(&buf[..len]));
                }
                let _ = DragQueryPoint(drop, &mut pt);
                DragFinish(drop);
            }
            with_app(|a| {
                let (x, y) = (pt.x as f32 / a.scale, pt.y as f32 / a.scale);
                a.dropped(files, x, y)
            });
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                BeginPaint(hwnd, &mut ps);
            }
            with_app(|a| a.render());
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_DPICHANGED => return LRESULT(0),
        WM_CLOSE => {
            with_app(|a| a.hide());
            return LRESULT(0);
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

// Номера команд меню.
const C_OPEN: u32 = 1;
const C_ADMIN: u32 = 2;
const C_LOCATION: u32 = 3;
const C_OPEN_EXPLORER: u32 = 4;
const C_EDIT_TOGGLE: u32 = 10;
const C_RENAME: u32 = 20;
const C_LABEL_POS: u32 = 21;
const C_LABEL_SIZE: u32 = 30;
const C_LABEL_BOLD: u32 = 45;
const C_LABEL_RESET: u32 = 46;
const C_LABEL_DEFAULT: u32 = 47;
const C_IMG_PICK: u32 = 50;
const C_IMG_RESET: u32 = 51;
const C_FIT: u32 = 52;
const C_ICON_SCALE: u32 = 55;
const C_COLOR: u32 = 65;
const C_COLOR_NONE: u32 = 66;
const C_ARGS: u32 = 67;
const C_ADMIN_TOGGLE: u32 = 68;
const C_FOLDER_MODE: u32 = 69;
const C_TARGET: u32 = 70;
const C_FLOW_COLS: u32 = 71;
const C_FLOW_ROWS: u32 = 72;
const C_LETTERS: u32 = 73;
const C_COLW: u32 = 74;
const C_ROWH: u32 = 80;
const C_GROUP_MOVE: u32 = 86;
const C_GROUP_ARRANGE: u32 = 87;
const C_FRONT: u32 = 90;
const C_BACK: u32 = 91;
const C_DUP: u32 = 92;
const C_DELETE: u32 = 93;
const C_ADD_SHORTCUT: u32 = 100;
const C_ADD_FOLDER: u32 = 101;
const C_ADD_SPECIAL: u32 = 110;
const C_ADD_SYS: u32 = 140;
const C_ADD_APPS: u32 = 160;
const C_ADD_SEARCH: u32 = 161;
const C_ADD_GROUP: u32 = 162;
const C_ADD_TEXT: u32 = 163;
const C_GRID: u32 = 170;
const C_MENU_SIZE: u32 = 175;
const C_PLACE: u32 = 176;
const C_PAGE_ADD: u32 = 180;
const C_PAGE_DEL: u32 = 181;
const C_PAGE_RENAME: u32 = 182;
const C_PAGE_GO: u32 = 183;
const C_ACCENT: u32 = 205;
const C_BACKDROP: u32 = 206;
const C_OPACITY: u32 = 207;
const C_FONT: u32 = 213;
const C_UNDO: u32 = 215;
const C_FOLDER_CFG: u32 = 218;
const C_AUTOSTART: u32 = 219;
const C_QUIT: u32 = 221;
const C_WINSTART: u32 = 222;
const C_CLOSE_AFTER: u32 = 225;
const C_TRAY: u32 = 228;
const C_HIDDEN: u32 = 229;
const C_RANK: u32 = 230;
const C_TYPE_SEARCH: u32 = 231;
const C_RUN_SEARCH: u32 = 232;
const C_MOD_INFO: u32 = 233;
const C_PIN: u32 = 240;
const C_PWR: u32 = 250;
const C_SHOW: u32 = 280;
const C_MARGIN: u32 = 285;
const C_SETTINGS: u32 = 290;
const C_CLOSE_RULE: u32 = 295;

const LABEL_SIZES: [f32; 12] = [8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 16.0, 18.0, 20.0, 24.0, 32.0];
const ICON_SCALES: [f32; 8] = [0.4, 0.5, 0.65, 0.8, 1.0, 1.15, 1.3, 1.5];
const COL_W: [f32; 5] = [160.0, 210.0, 260.0, 320.0, 400.0];
const ROW_H: [f32; 4] = [28.0, 34.0, 40.0, 48.0];
const GRIDS: [f32; 4] = [0.0, 4.0, 8.0, 16.0];
const MARGINS: [f32; 5] = [0.0, 4.0, 8.0, 12.0, 24.0];
const OPACITY: [u8; 5] = [255, 235, 210, 185, 155];

/// Клавиши правки строки ввода. `true` — клавиша обработана.
pub(crate) fn edit_key(f: &mut Field, k: VIRTUAL_KEY, ctrl: bool) -> bool {
    match k {
        VK_BACK => f.backspace(ctrl),
        VK_DELETE => f.delete(),
        VK_LEFT => f.left(),
        VK_RIGHT => f.right(),
        VK_HOME => f.home(),
        VK_END => f.end(),
        VIRTUAL_KEY(0x41) if ctrl => f.select_all(),
        VIRTUAL_KEY(0x56) if ctrl => {
            if let Some(t) = clipboard_text() {
                f.insert(t.lines().next().unwrap_or(""));
            }
        }
        _ => return false,
    }
    true
}
