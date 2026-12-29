//! Всплывающие меню Windows в тёмной теме: контекстные меню и папки, открытые как меню.
//!
//! Содержимое подпапок читается, только когда подменю раскрывают, поэтому даже огромные,
//! сетевые и облачные папки открываются быстро.

use crate::gfx::Bgra;
use crate::shell;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Shell::*;
use windows::Win32::System::SystemServices::{SFGAO_FLAGS, SFGAO_HIDDEN};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCSTR, PCWSTR, w};

pub enum Entry {
    Cmd { id: u32, text: String, checked: bool, enabled: bool },
    Sub { text: String, items: Vec<Entry> },
    Sep,
}

impl Entry {
    pub fn cmd(id: u32, text: impl Into<String>) -> Entry {
        Entry::Cmd { id, text: text.into(), checked: false, enabled: true }
    }
    pub fn check(id: u32, text: impl Into<String>, checked: bool) -> Entry {
        Entry::Cmd { id, text: text.into(), checked, enabled: true }
    }
    pub fn off(id: u32, text: impl Into<String>, enabled: bool) -> Entry {
        Entry::Cmd { id, text: text.into(), checked: false, enabled }
    }
    pub fn sub(text: impl Into<String>, items: Vec<Entry>) -> Entry {
        Entry::Sub { text: text.into(), items }
    }
}

/// Что выбрали в меню.
pub enum Choice {
    Cmd(u32),
    /// Объект из папки-меню: запустить или открыть.
    Shell(IShellItem),
}

/// Номера команд, начиная с которых идут объекты папок.
const SHELL_BASE: u32 = 0x4000;
const MAX_ITEMS: usize = 800;
const MAX_ICONS: usize = 300;

/// Вид меню папок: свой размер шрифта (0 — обычные меню Windows), шрифт и цвета (`0x00BBGGRR`).
#[derive(Clone, Default)]
pub struct Look {
    pub font_px: i32,
    pub family: String,
    pub bg: u32,
    pub text: u32,
    pub muted: u32,
    pub hover: u32,
}

/// Пункт меню папки, который рисуем сами (свой размер шрифта).
struct Drawn {
    text: Vec<u16>,
    icon: Option<(HBITMAP, i32, i32)>,
    enabled: bool,
}

#[derive(Default)]
struct Folders {
    /// Подменю, которые ещё не заполнены: какая папка в них.
    pending: HashMap<isize, IShellItem>,
    items: Vec<IShellItem>,
    bitmaps: Vec<HBITMAP>,
    icon_px: u32,
    show_hidden: bool,
    look: Look,
    font: Option<HFONT>,
    drawn: Vec<Drawn>,
}

thread_local! {
    static FOLDERS: RefCell<Folders> = RefCell::default();
}

/// Тёмные меню, как у Проводника в тёмной теме (недокументированные функции uxtheme).
pub fn enable_dark(dark: bool) {
    unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        // 135 — SetPreferredAppMode (2 — всегда тёмная, 3 — всегда светлая), 136 — FlushMenuThemes.
        if let Some(set) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            set(if dark { 2 } else { 3 });
        }
        if let Some(flush) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

/// Показывает меню в точке экрана и ждёт выбора.
pub fn track(owner: HWND, pt: POINT, items: Vec<Entry>, icon_px: u32, show_hidden: bool) -> Option<Choice> {
    FOLDERS.with(|f| {
        let mut f = f.borrow_mut();
        f.icon_px = icon_px;
        f.show_hidden = show_hidden;
    });
    let result = unsafe {
        let menu = build(&items)?;
        let _ = SetForegroundWindow(owner);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, owner, None);
        let _ = DestroyMenu(menu);
        let cmd = cmd.0 as u32;
        if cmd == 0 {
            None
        } else if cmd >= SHELL_BASE {
            FOLDERS.with(|f| f.borrow().items.get((cmd - SHELL_BASE) as usize).cloned()).map(Choice::Shell)
        } else {
            Some(Choice::Cmd(cmd))
        }
    };
    FOLDERS.with(|f| {
        let mut f = f.borrow_mut();
        f.pending.clear();
        f.items.clear();
        for b in f.bitmaps.drain(..) {
            unsafe {
                let _ = DeleteObject(b.into());
            }
        }
    });
    result
}

/// Меню содержимого папки (для плитки-папки): сразу её пункты, без лишнего уровня.
pub fn track_folder(owner: HWND, pt: POINT, target: &str, icon_px: u32, show_hidden: bool, look: Look) -> Option<Choice> {
    let item = shell::parse_item(target)?;
    FOLDERS.with(|f| {
        let mut f = f.borrow_mut();
        // Свой шрифт: значки — под его размер.
        f.icon_px = if look.font_px > 0 { icon_px.max((look.font_px as f32 * 1.5) as u32) } else { icon_px };
        f.show_hidden = show_hidden;
        if look.font_px > 0 {
            let name = HSTRING::from(look.family.as_str());
            let font = unsafe {
                CreateFontW(-look.font_px, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32, &name)
            };
            f.font = (!font.is_invalid()).then_some(font);
        }
        f.look = look;
    });
    let result = unsafe {
        let menu = CreatePopupMenu().ok()?;
        fill(menu, &item);
        let _ = SetForegroundWindow(owner);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, owner, None);
        let _ = DestroyMenu(menu);
        let cmd = cmd.0 as u32;
        if cmd >= SHELL_BASE { FOLDERS.with(|f| f.borrow().items.get((cmd - SHELL_BASE) as usize).cloned()).map(Choice::Shell) } else { None }
    };
    FOLDERS.with(|f| {
        let mut f = f.borrow_mut();
        f.pending.clear();
        f.items.clear();
        f.drawn.clear();
        f.look = Look::default();
        for b in f.bitmaps.drain(..) {
            unsafe {
                let _ = DeleteObject(b.into());
            }
        }
        if let Some(font) = f.font.take() {
            unsafe {
                let _ = DeleteObject(font.into());
            }
        }
    });
    result
}

/// Свои пункты: добавить пункт, который нарисуем сами. `sub` — подменю.
fn append_drawn(menu: HMENU, id: usize, popup: bool, text: &str, icon: Option<&Bgra>, enabled: bool) -> bool {
    FOLDERS.with(|f| {
        let mut f = f.borrow_mut();
        if f.font.is_none() {
            return false;
        }
        let icon = icon.and_then(|i| to_hbitmap(i).map(|b| (b, i.w as i32, i.h as i32)));
        if let Some((b, _, _)) = icon {
            f.bitmaps.push(b);
        }
        f.drawn.push(Drawn { text: text.encode_utf16().collect(), icon, enabled });
        let data = f.drawn.len();
        let mut flags = MF_OWNERDRAW;
        if popup {
            flags |= MF_POPUP;
        }
        if !enabled {
            flags |= MF_GRAYED;
        }
        unsafe { AppendMenuW(menu, flags, id, PCWSTR(data as *const u16)).is_ok() }
    })
}

/// WM_MEASUREITEM для своих пунктов. `true` — наш пункт.
pub fn on_measure(m: &mut windows::Win32::UI::Controls::MEASUREITEMSTRUCT) -> bool {
    use windows::Win32::UI::Controls::ODT_MENU;
    if m.CtlType != ODT_MENU {
        return false;
    }
    FOLDERS.with(|f| {
        let f = f.borrow();
        let (Some(d), Some(font)) = (m.itemData.checked_sub(1).and_then(|k| f.drawn.get(k)), f.font) else { return false };
        let px = f.look.font_px;
        let icon = f.icon_px as i32;
        unsafe {
            let dc = GetDC(None);
            let old = SelectObject(dc, font.into());
            let mut size = windows::Win32::Foundation::SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &d.text, &mut size);
            SelectObject(dc, old);
            ReleaseDC(None, dc);
            m.itemWidth = (size.cx + icon + px * 3) as u32;
            m.itemHeight = ((px as f32 * 1.9) as i32).max(icon + px / 2) as u32;
        }
        true
    })
}

/// WM_DRAWITEM для своих пунктов. `true` — наш пункт.
pub fn on_draw(di: &windows::Win32::UI::Controls::DRAWITEMSTRUCT) -> bool {
    use windows::Win32::UI::Controls::{ODS_GRAYED, ODS_SELECTED, ODT_MENU};
    if di.CtlType != ODT_MENU {
        return false;
    }
    FOLDERS.with(|f| {
        let f = f.borrow();
        let (Some(d), Some(font)) = (di.itemData.checked_sub(1).and_then(|k| f.drawn.get(k)), f.font) else { return false };
        let look = &f.look;
        let dc = di.hDC;
        let r = di.rcItem;
        let px = look.font_px;
        let selected = di.itemState.0 & ODS_SELECTED.0 != 0 && d.enabled;
        unsafe {
            let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(if selected { look.hover } else { look.bg }));
            FillRect(dc, &r, brush);
            let _ = DeleteObject(brush.into());
            let icon = f.icon_px as i32;
            let x0 = r.left + px / 2;
            if let Some((bmp, w, h)) = d.icon {
                let mem = CreateCompatibleDC(Some(dc));
                let old = SelectObject(mem, bmp.into());
                let (dw, dh) = (icon, icon * h / w.max(1));
                let y = r.top + (r.bottom - r.top - dh) / 2;
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                let _ = AlphaBlend(dc, x0, y, dw, dh, mem, 0, 0, w, h, blend);
                SelectObject(mem, old);
                let _ = DeleteDC(mem);
            }
            let old = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            let grayed = di.itemState.0 & ODS_GRAYED.0 != 0 || !d.enabled;
            SetTextColor(dc, windows::Win32::Foundation::COLORREF(if grayed { look.muted } else { look.text }));
            let mut tr = windows::Win32::Foundation::RECT { left: x0 + icon + px / 2, right: r.right - px, ..r };
            let mut text = d.text.clone();
            DrawTextW(dc, &mut text, &mut tr, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
            SelectObject(dc, old);
        }
        true
    })
}

unsafe fn build(items: &[Entry]) -> Option<HMENU> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for e in items {
            match e {
                Entry::Cmd { id, text, checked, enabled } => {
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED;
                    }
                    let _ = AppendMenuW(menu, flags, *id as usize, &HSTRING::from(text.as_str()));
                }
                Entry::Sub { text, items } => {
                    if let Some(sub) = build(items) {
                        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &HSTRING::from(text.as_str()));
                    }
                }
                Entry::Sep => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
            }
        }
        Some(menu)
    }
}

/// WM_INITMENUPOPUP: подменю-папку заполняем при первом раскрытии.
pub fn on_init_popup(menu: HMENU) {
    let item = FOLDERS.with(|f| f.borrow_mut().pending.remove(&(menu.0 as isize)));
    if let Some(item) = item {
        fill(menu, &item);
    }
}

fn fill(menu: HMENU, folder: &IShellItem) {
    let (px, show_hidden) = FOLDERS.with(|f| {
        let f = f.borrow();
        (f.icon_px, f.show_hidden)
    });
    // Первый пункт — сама папка в Проводнике.
    let own = add_shell(folder.clone());
    unsafe {
        if !append_drawn(menu, own as usize, false, "Открыть папку", None, true) {
            let _ = AppendMenuW(menu, MF_STRING, own as usize, w!("Открыть папку"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    let mut children: Vec<(String, IShellItem, bool)> = Vec::new();
    let mut more = 0usize;
    unsafe {
        if let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) {
            loop {
                let mut arr = [None];
                let mut got = 0u32;
                if en.Next(&mut arr, Some(&mut got)).is_err() || got == 0 {
                    break;
                }
                let Some(child) = arr[0].take() else { break };
                if !show_hidden {
                    let a = child.GetAttributes(SFGAO_HIDDEN).unwrap_or(SFGAO_FLAGS(0));
                    if a.0 & SFGAO_HIDDEN.0 != 0 {
                        continue;
                    }
                }
                if children.len() >= MAX_ITEMS {
                    more += 1;
                    continue;
                }
                let name = shell::display_name(&child, SIGDN_NORMALDISPLAY);
                let is_dir = shell::is_folder(&child);
                children.push((name, child, is_dir));
            }
        }
    }
    children.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| shell::natural_cmp(&a.0, &b.0)));
    if children.is_empty() {
        if !append_drawn(menu, 0, false, "(пусто)", None, false) {
            unsafe {
                let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w!("(пусто)"));
            }
        }
        return;
    }
    for (i, (name, child, is_dir)) in children.into_iter().enumerate() {
        // «&» в имени меню считается подчёркиванием клавиши — удваиваем.
        let text = HSTRING::from(name.replace('&', "&&"));
        let icon = if i < MAX_ICONS { shell::item_icon(&child, px) } else { None };
        if FOLDERS.with(|f| f.borrow().font.is_some()) {
            if is_dir {
                let Ok(sub) = (unsafe { CreatePopupMenu() }) else { continue };
                FOLDERS.with(|f| f.borrow_mut().pending.insert(sub.0 as isize, child));
                append_drawn(menu, sub.0 as usize, true, &name, icon.as_ref(), true);
            } else {
                let id = add_shell(child);
                append_drawn(menu, id as usize, false, &name, icon.as_ref(), true);
            }
            continue;
        }
        unsafe {
            if is_dir {
                let Ok(sub) = CreatePopupMenu() else { continue };
                FOLDERS.with(|f| f.borrow_mut().pending.insert(sub.0 as isize, child));
                let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &text);
            } else {
                let id = add_shell(child);
                let _ = AppendMenuW(menu, MF_STRING, id as usize, &text);
            }
            if let Some(icon) = icon {
                set_icon(menu, GetMenuItemCount(Some(menu)) as u32 - 1, &icon);
            }
        }
    }
    if more > 0 {
        let text = format!("Ещё {more} — открыть папку");
        if !append_drawn(menu, own as usize, false, &text, None, true) {
            unsafe {
                let _ = AppendMenuW(menu, MF_STRING, own as usize, &HSTRING::from(text));
            }
        }
    }
}

fn add_shell(item: IShellItem) -> u32 {
    FOLDERS.with(|f| {
        let mut f = f.borrow_mut();
        f.items.push(item);
        SHELL_BASE + f.items.len() as u32 - 1
    })
}

unsafe fn set_icon(menu: HMENU, pos: u32, img: &Bgra) {
    unsafe {
        let Some(bmp) = to_hbitmap(img) else { return };
        FOLDERS.with(|f| f.borrow_mut().bitmaps.push(bmp));
        let info = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_BITMAP, hbmpItem: bmp, ..Default::default() };
        let _ = SetMenuItemInfoW(menu, pos, true, &info);
    }
}

/// Картинка → 32-битный растр с прозрачностью (меню Windows рисуют его с альфа-каналом).
pub fn to_hbitmap(img: &Bgra) -> Option<HBITMAP> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: img.w as i32,
            biHeight: -(img.h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(bmp.into());
            return None;
        }
        std::ptr::copy_nonoverlapping(img.px.as_ptr(), bits.cast::<u8>(), img.px.len().min((img.w * img.h * 4) as usize));
        Some(bmp)
    }
}
