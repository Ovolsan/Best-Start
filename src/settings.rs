//! Окно настроек рядом с меню. Не закрывается после каждого изменения: меню сразу показывает,
//! что поменялось. Мышь, палец, перо и клавиатура.

use crate::app::App;
use crate::config::{Backdrop, Place, Style};
use crate::field::Field;
use crate::gfx::{Rect, Target, Text};
use crate::view::{mix, on_accent, paint_field, place_caret};
use crate::{hooks, winutil};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT, ScreenToClient, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::GetPointerType;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const CLASS: PCWSTR = w!("BestStart.Settings");
/// Ширина окна, полоса разделов слева, где начинаются и кончаются настройки, высота верхней полосы.
const W: f32 = 600.0;
const NAV: f32 = 180.0;
const CL: f32 = NAV + 12.0;
const CR: f32 = W - 16.0;
const TOP: f32 = 56.0;

/// Разделы настроек.
const CATS: [&str; 7] = ["Оформление", "Цвета и фон", "Шрифт и подписи", "Меню", "Поведение", "Windows и права", "Раскладка"];

/// Слова для поиска у переключателей (в том же порядке, что TOGGLES).
const TOGGLE_WORDS: [&str; 10] = [
    "закрывать запуск программа после",
    "поиск набор текст печатать",
    "enter команда выполнить поиск",
    "частые программы поиск порядок",
    "скрытые файлы папки",
    "экранная клавиатура касание сенсор поле ввода",
    "клавиша win клавиатура перехват",
    "кнопка пуск мышь перехват мод",
    "трей значок",
    "автозапуск запускать windows вход",
];

struct Block {
    cat: usize,
    title: String,
    words: String,
    ctls: Vec<Ctl>,
    h: f32,
}
const PAD: f32 = 16.0;
const ROW: f32 = 34.0;

/// Готовые цвета акцента.
const SWATCHES: [&str; 8] = ["#5aa9ff", "#4cc2ff", "#3ddc97", "#ffb347", "#ff6b6b", "#d0bcff", "#f78fb3", "#c8c8d0"];
const GRIDS: [f32; 4] = [0.0, 4.0, 8.0, 16.0];
/// Готовые цвета фона меню.
const BG_SWATCHES: [&str; 8] = ["#111214", "#1c1c1c", "#000000", "#1d2633", "#1c2a22", "#2a1f2c", "#2d2d30", "#f3f3f3"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Id {
    Close,
    Style(usize),
    Swatch(usize),
    BgSwatch(usize),
    /// Окно выбора цвета: 0 — акцент, 1 — фон меню.
    Palette(usize),
    FolderFont(i32),
    TileGap(i32),
    AccentField,
    Backdrop(bool),
    Opacity(i32),
    FontField,
    Font(usize),
    LabelSize(i32),
    Width(i32),
    Height(i32),
    Grid(usize),
    Place(usize),
    Margin(i32),
    Toggle(usize),
    Elevate,
    Cat(usize),
    SearchField,
    Export,
    Import,
    Folder,
}

enum Kind {
    Header(String),
    Label(String),
    /// Кнопка: текст, выбрана ли.
    Button(String, bool),
    Toggle(String, bool),
    /// Раздел слева: название, открыт ли.
    Nav(String, bool),
    Swatch(String, bool),
    Field,
    Font(String, bool),
    Value(String),
}

struct Ctl {
    r: Rect,
    kind: Kind,
    id: Option<Id>,
    /// Не прокручивается: верхняя полоса и разделы.
    fixed: bool,
}

pub struct Panel {
    pub hwnd: HWND,
    target: Option<Target>,
    pub scale: f32,
    size: (i32, i32),
    scroll: f32,
    hover: Option<Id>,
    /// Нажатие: указатель, где, прокрутка в начале, двигали ли (тогда это прокрутка, а не нажатие).
    press: Option<(u32, f32, f32, bool, Option<Id>)>,
    font: Field,
    accent: Field,
    search: Field,
    /// Открытый раздел.
    cat: usize,
    focus: Option<Id>,
}

impl Panel {
    fn field_mut(&mut self, id: Id) -> &mut Field {
        match id {
            Id::FontField => &mut self.font,
            Id::SearchField => &mut self.search,
            _ => &mut self.accent,
        }
    }
}

/// Переключатели «Поведение»: подпись и поле настроек.
const TOGGLES: [&str; 10] = [
    "Закрывать меню после запуска программы",
    "Набор текста — сразу поиск",
    "Enter без результатов — выполнить как команду",
    "Частые программы выше в поиске",
    "Скрытые файлы в папках-меню",
    "Экранная клавиатура при касании поля ввода",
    "Клавиша Win открывает Best Start",
    "Перехват кнопки «Пуск» без мода и подмена обычного «Пуска»",
    "Значок в трее",
    "Запускать вместе с Windows",
];

impl App {
    fn toggle_value(&self, k: usize) -> bool {
        let s = &self.layout.settings;
        match k {
            0 => s.close_after_launch,
            1 => s.type_to_search,
            2 => s.run_from_search,
            3 => s.rank_by_use,
            4 => s.show_hidden,
            5 => s.touch_keyboard,
            6 => s.catch_win_key,
            7 => s.catch_start_button,
            8 => s.tray_icon,
            _ => winutil::autostart_enabled(),
        }
    }

    pub(crate) fn open_panel(&mut self) {
        if self.panel.is_some() {
            self.place_panel();
            return;
        }
        let hinst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        let hwnd = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("Best Start — настройки"), WS_POPUP, 0, 0, 600, 600, Some(self.hwnd), None, hinst, None) };
        let Ok(hwnd) = hwnd else { return };
        let th = self.th();
        winutil::style_window(hwnd, th.line, winutil::Backdrop::None, self.layout.settings.style.round_window());
        let font = Field::new(String::new());
        let accent = Field::new(self.layout.theme.accent.clone());
        self.panel = Some(Panel { hwnd, target: None, scale: self.scale, size: (0, 0), scroll: 0.0, hover: None, press: None, font, accent, search: Field::new(String::new()), cat: 0, focus: None });
        self.place_panel();
        // Как и меню: окно открывается уже нарисованным.
        winutil::cloak(hwnd, true);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.render_panel();
        winutil::dwm_flush();
        winutil::cloak(hwnd, false);
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }

    pub(crate) fn close_panel(&mut self) {
        if let Some(p) = self.panel.take() {
            unsafe {
                let _ = DestroyWindow(p.hwnd);
            }
        }
    }

    /// Рядом с меню: справа, если влезает, иначе слева, иначе поверх правой части меню.
    pub(crate) fn place_panel(&mut self) {
        let Some(p) = &mut self.panel else { return };
        let mut mr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut mr);
        }
        let (_, work) = winutil::monitor_at(POINT { x: (mr.left + mr.right) / 2, y: (mr.top + mr.bottom) / 2 });
        let k = self.scale;
        p.scale = k;
        let w = (W * k).round() as i32;
        let h = ((mr.bottom - mr.top).max((480.0 * k) as i32)).min(work.bottom - work.top);
        let x = if mr.right + w <= work.right {
            mr.right
        } else if mr.left - w >= work.left {
            mr.left - w
        } else {
            work.right - w
        };
        let y = (mr.bottom - h).clamp(work.top, (work.bottom - h).max(work.top));
        p.size = (w, h);
        unsafe {
            let _ = SetWindowPos(p.hwnd, Some(HWND_TOP), x, y, w, h, SWP_NOACTIVATE);
        }
        if let Some(t) = &p.target {
            t.resize(w as u32, h as u32, 96.0 * k);
        }
    }

    /// Раскладка окна: сверху поиск, слева разделы, справа настройки раздела (или найденное).
    /// Возвращает элементы и высоту прокручиваемой части.
    fn panel_layout(&self, p: &Panel) -> (Vec<Ctl>, f32) {
        let s = &self.layout.settings;
        let inner = CR - CL;
        let blocks = self.panel_blocks(p);
        let mut v: Vec<Ctl> = Vec::new();
        // Неподвижная часть: заголовок, поиск, закрыть, разделы.
        let fixed = |v: &mut Vec<Ctl>, r: Rect, kind: Kind, id: Option<Id>| v.push(Ctl { r, kind, id, fixed: true });
        fixed(&mut v, Rect::xywh(PAD, PAD, NAV - PAD, 28.0), Kind::Header("Настройки".into()), None);
        fixed(&mut v, Rect::xywh(CL, PAD - 2.0, inner - 44.0, ROW), Kind::Field, Some(Id::SearchField));
        fixed(&mut v, Rect::xywh(CR - 34.0, PAD - 2.0, 34.0, ROW), Kind::Button("\u{E711}".into(), false), Some(Id::Close));
        let searching = !p.search.text.trim().is_empty();
        for (k, name) in CATS.iter().enumerate() {
            fixed(&mut v, Rect::xywh(8.0, TOP + 4.0 + k as f32 * 40.0, NAV - 16.0, 36.0), Kind::Nav((*name).into(), !searching && p.cat == k), Some(Id::Cat(k)));
        }
        // Прокручиваемая часть.
        let q = p.search.text.trim().to_lowercase();
        let mut y = TOP + 8.0;
        let mut last_cat = usize::MAX;
        let mut found = 0;
        for b in blocks {
            let show = if searching { b.cat != usize::MAX && (b.title.to_lowercase().contains(&q) || b.words.to_lowercase().contains(&q)) } else { b.cat == p.cat };
            if !show {
                continue;
            }
            found += 1;
            if searching && b.cat != last_cat {
                v.push(Ctl { r: Rect::xywh(CL, y, inner, 22.0), kind: Kind::Label(format!("Раздел «{}»", CATS[b.cat])), id: None, fixed: false });
                y += 24.0;
            }
            last_cat = b.cat;
            for mut c in b.ctls {
                c.r = c.r.offset(0.0, y);
                v.push(c);
            }
            y += b.h;
        }
        if searching && found == 0 {
            v.push(Ctl { r: Rect::xywh(CL, y, inner, 40.0), kind: Kind::Label("Ничего не нашлось. Попробуйте другое слово: «шрифт», «фон», «клавиша», «размер»…".into()), id: None, fixed: false });
            y += 44.0;
        }
        let _ = s;
        (v, y + PAD)
    }

    /// Все настройки — блоками: раздел, заголовок, слова для поиска и элементы (от y = 0).
    fn panel_blocks(&self, p: &Panel) -> Vec<Block> {
        let s = &self.layout.settings;
        let inner = CR - CL;
        let mut out: Vec<Block> = Vec::new();
        let gfx = &self.gfx;
        // Кнопки, переносящиеся на новую строку, когда не влезают.
        let buttons = |v: &mut Vec<Ctl>, y: &mut f32, items: Vec<(String, bool, Id)>| {
            let t = Text::new(12.0, [0.0; 4]);
            let mut x = CL;
            for (text, on, id) in items {
                let w = gfx.text_width(&text, &t) + 24.0;
                if x + w > CR && x > CL {
                    x = CL;
                    *y += ROW + 6.0;
                }
                v.push(Ctl { r: Rect::xywh(x, *y, w, ROW - 4.0), kind: Kind::Button(text, on), id: Some(id), fixed: false });
                x += w + 6.0;
            }
            *y += ROW + 4.0;
        };
        let stepper = |v: &mut Vec<Ctl>, y: &mut f32, label: &str, value: String, minus: Id, plus: Id| {
            v.push(Ctl { r: Rect::xywh(CL, *y, inner - 130.0, ROW), kind: Kind::Label(label.into()), id: None, fixed: false });
            let x = CR - 126.0;
            v.push(Ctl { r: Rect::xywh(x, *y + 2.0, 34.0, ROW - 4.0), kind: Kind::Button("−".into(), false), id: Some(minus), fixed: false });
            v.push(Ctl { r: Rect::xywh(x + 38.0, *y, 50.0, ROW), kind: Kind::Value(value), id: None, fixed: false });
            v.push(Ctl { r: Rect::xywh(x + 92.0, *y + 2.0, 34.0, ROW - 4.0), kind: Kind::Button("+".into(), false), id: Some(plus), fixed: false });
            *y += ROW + 4.0;
        };
        let header = |v: &mut Vec<Ctl>, y: &mut f32, t: &str| {
            v.push(Ctl { r: Rect::xywh(CL, *y, inner, 24.0), kind: Kind::Header(t.into()), id: None, fixed: false });
            *y += 28.0;
        };
        let label = |v: &mut Vec<Ctl>, y: &mut f32, t: String, h: f32| {
            v.push(Ctl { r: Rect::xywh(CL, *y, inner, h), kind: Kind::Label(t), id: None, fixed: false });
            *y += h + 4.0;
        };
        let mut block = |cat: usize, title: &str, words: &str, f: &mut dyn FnMut(&mut Vec<Ctl>, &mut f32)| {
            let mut v = Vec::new();
            let mut y = 0.0;
            f(&mut v, &mut y);
            out.push(Block { cat, title: title.into(), words: words.into(), ctls: v, h: y + 8.0 });
        };
        let sw = 30.0;

        // 0 — Оформление.
        block(0, "Шаблон оформления", "стиль windows 11 плитки скруглённые material md3 стекло metro цветные дизайн тема", &mut |v, y| {
            header(v, y, "Шаблон оформления");
            buttons(v, y, Style::ALL.iter().enumerate().map(|(k, st)| (st.name().to_string(), s.style == *st, Id::Style(k))).collect());
        });
        block(0, "Отступ между плитками", "воздух промежуток расстояние плитки зазор", &mut |v, y| {
            stepper(v, y, "Отступ между плитками", format!("{}", self.tile_gap()), Id::TileGap(-1), Id::TileGap(1));
        });
        // 1 — Цвета и фон.
        block(1, "Цвет акцента", "акцент цвет палитра пипетка код", &mut |v, y| {
            header(v, y, "Цвет акцента");
            for (k, c) in SWATCHES.iter().enumerate() {
                let on = self.layout.theme.accent.eq_ignore_ascii_case(c);
                v.push(Ctl { r: Rect::xywh(CL + k as f32 * (sw + 8.0), *y, sw, sw), kind: Kind::Swatch((*c).into(), on), id: Some(Id::Swatch(k)), fixed: false });
            }
            *y += sw + 8.0;
            v.push(Ctl { r: Rect::xywh(CL, *y, inner - 110.0, ROW), kind: Kind::Field, id: Some(Id::AccentField), fixed: false });
            v.push(Ctl { r: Rect::xywh(CR - 102.0, *y, 102.0, ROW), kind: Kind::Button("Палитра…".into(), false), id: Some(Id::Palette(0)), fixed: false });
            *y += ROW + 6.0;
        });
        block(1, "Фон меню", "фон цвет размытие акрил прозрачность непрозрачность палитра пипетка стекло", &mut |v, y| {
            header(v, y, "Фон меню");
            for (k, c) in BG_SWATCHES.iter().enumerate() {
                let on = self.layout.theme.bg.eq_ignore_ascii_case(c);
                v.push(Ctl { r: Rect::xywh(CL + k as f32 * (sw + 8.0), *y, sw, sw), kind: Kind::Swatch((*c).into(), on), id: Some(Id::BgSwatch(k)), fixed: false });
            }
            *y += sw + 8.0;
            buttons(v, y, vec![("Свой цвет…".into(), false, Id::Palette(1))]);
            buttons(v, y, vec![("Сплошной".into(), s.backdrop == Backdrop::Solid, Id::Backdrop(false)), ("Размытый".into(), s.backdrop == Backdrop::Acrylic, Id::Backdrop(true))]);
            stepper(v, y, "Непрозрачность фона", format!("{}%", (s.opacity as f32 / 2.55).round()), Id::Opacity(-1), Id::Opacity(1));
            label(v, y, "Прозрачен только фон, значки и подписи остаются чёткими. Размытие видно, когда непрозрачность ниже 100%.".into(), 34.0);
        });
        // 2 — Шрифт и подписи.
        block(2, "Шрифт", "шрифт начертание font", &mut |v, y| {
            header(v, y, "Шрифт");
            label(v, y, format!("Сейчас: {}. Чтобы сменить, введите название в поле ниже — появятся подходящие шрифты.", s.font), 36.0);
            v.push(Ctl { r: Rect::xywh(CL, *y, inner, ROW), kind: Kind::Field, id: Some(Id::FontField), fixed: false });
            *y += ROW + 4.0;
            // Подсказки — только шрифты, подходящие к набранному, каждый своим начертанием.
            for (k, f) in self.font_matches(&p.font.text).into_iter().take(8) {
                let on = f == s.font;
                v.push(Ctl { r: Rect::xywh(CL, *y, inner, 30.0), kind: Kind::Font(f, on), id: Some(Id::Font(k)), fixed: false });
                *y += 30.0;
            }
        });
        block(2, "Размер подписей", "подпись текст размер шрифта ярлык", &mut |v, y| {
            stepper(v, y, "Размер подписей", format!("{}", s.label_size), Id::LabelSize(-1), Id::LabelSize(1));
        });
        block(2, "Шрифт в папках-меню", "папка меню шрифт размер строки", &mut |v, y| {
            let ff = if s.folder_font > 0.0 { format!("{}", s.folder_font) } else { "13".into() };
            stepper(v, y, "Шрифт в папках-меню", ff, Id::FolderFont(-1), Id::FolderFont(1));
        });
        // 3 — Меню.
        block(3, "Размер меню", "ширина высота размер поле", &mut |v, y| {
            header(v, y, "Размер и место");
            stepper(v, y, "Ширина", format!("{}", s.width), Id::Width(-1), Id::Width(1));
            stepper(v, y, "Высота", format!("{}", s.height), Id::Height(-1), Id::Height(1));
        });
        block(3, "Сетка при перетаскивании", "сетка шаг привязка перетаскивание", &mut |v, y| {
            label(v, y, "Сетка при перетаскивании".into(), 20.0);
            buttons(v, y, GRIDS.iter().enumerate().map(|(k, g)| (if *g == 0.0 { "Без сетки".to_string() } else { format!("{g}") }, (s.grid - g).abs() < 0.1, Id::Grid(k))).collect());
        });
        block(3, "Где открывать", "положение место центр указатель кнопка пуск", &mut |v, y| {
            label(v, y, "Где открывать".into(), 20.0);
            let places = [("У кнопки «Пуск»", Place::Start), ("По центру", Place::Center), ("У указателя", Place::Cursor)];
            buttons(v, y, places.iter().enumerate().map(|(k, (n, pl))| (n.to_string(), s.place == *pl, Id::Place(k))).collect());
        });
        block(3, "Отступ от краёв экрана", "отступ край экран панель задач", &mut |v, y| {
            stepper(v, y, "Отступ от краёв экрана", format!("{}", s.margin), Id::Margin(-1), Id::Margin(1));
        });
        // 4 — Поведение: каждый переключатель — свой блок, чтобы находился поиском.
        for (k, t) in TOGGLES.iter().enumerate() {
            let cat = if k >= 6 { 5 } else { 4 };
            block(cat, t, TOGGLE_WORDS[k], &mut |v, y| {
                v.push(Ctl { r: Rect::xywh(CL, *y, inner, ROW), kind: Kind::Toggle((*t).into(), self.toggle_value(k)), id: Some(Id::Toggle(k)), fixed: false });
                *y += ROW;
            });
        }
        // 5 — Windows: права, перехват «Пуска».
        block(5, "Права администратора", "администратор права игры uac запуск", &mut |v, y| {
            if winutil::elevated() {
                label(v, y, "Best Start работает с правами администратора, как Start11: меню открывается везде, и над играми. Программы из меню запускаются без этих прав, как из обычного «Пуска».".into(), 52.0);
            } else {
                label(v, y, "Best Start работает без прав администратора: над играми и окнами администратора меню может не открыться.".into(), 36.0);
                buttons(v, y, vec![("Перезапустить с правами администратора".into(), false, Id::Elevate)]);
            }
        });
        block(5, "Мод Windhawk", "windhawk мод перо стилус перехват пуск", &mut |v, y| {
            let mod_line = if hooks::mod_active() { "Мод Windhawk работает: «Пуск» перехватывается без мелькания" } else { "Мод Windhawk не найден: работает свой перехват (README)" };
            label(v, y, mod_line.into(), 36.0);
        });
        // 6 — Раскладка.
        block(6, "Раскладка", "раскладка сохранить загрузить файл экспорт импорт папка настроек", &mut |v, y| {
            header(v, y, "Раскладка");
            buttons(v, y, vec![("Сохранить в файл…".into(), false, Id::Export), ("Загрузить…".into(), false, Id::Import), ("Папка настроек".into(), false, Id::Folder)]);
        });
        out
    }

    pub(crate) fn render_panel(&mut self) {
        let Some(p) = &mut self.panel else { return };
        if p.target.is_none() {
            p.target = Target::new(&self.gfx, p.hwnd, p.size.0.max(1) as u32, p.size.1.max(1) as u32, 96.0 * p.scale).ok();
        }
        let p = self.panel.as_ref().unwrap();
        let Some(t) = &p.target else { return };
        let th = self.th();
        let (ctls, content_h) = self.panel_layout(p);
        let view_h = p.size.1 as f32 / p.scale;
        let scroll = p.scroll.clamp(0.0, (content_h - view_h).max(0.0));
        let rad = self.layout.settings.style.radius().min(10.0);
        let ok = t.draw(&self.gfx, |g| {
            g.fill(Rect::xywh(0.0, 0.0, W, view_h), th.bg);
            // Полоса разделов слева и верхняя полоса — под неподвижными элементами.
            g.fill(Rect::xywh(0.0, 0.0, NAV, view_h), th.panel);
            g.line(NAV, 0.0, NAV, view_h, th.line, 1.0);
            let draw = |g: &crate::gfx::Painter, c: &Ctl, r: Rect| {
                let hover = c.id.is_some() && c.id == p.hover;
                self.paint_ctl(g, p, c, r, hover, rad);
            };
            g.clip(Rect::xywh(NAV + 1.0, TOP, W - NAV - 1.0, view_h - TOP), |g| {
                for c in ctls.iter().filter(|c| !c.fixed) {
                    let r = c.r.offset(0.0, -scroll);
                    if r.b < TOP || r.t > view_h {
                        continue;
                    }
                    draw(g, c, r);
                }
            });
            g.fill(Rect::xywh(NAV + 1.0, 0.0, W - NAV - 1.0, TOP), th.bg);
            g.line(NAV, TOP - 0.5, W, TOP - 0.5, th.line, 1.0);
            for c in ctls.iter().filter(|c| c.fixed) {
                draw(g, c, c.r);
            }
            // Полоса прокрутки.
            if content_h > view_h {
                let list_h = view_h - TOP;
                let len = (list_h * list_h / (content_h - TOP)).max(24.0);
                let at = TOP + (list_h - len) * scroll / (content_h - view_h);
                g.fill(Rect::xywh(W - 4.0, at, 3.0, len), mix(th.line, th.text, 0.2));
            }
        });
        if !ok {
            self.panel.as_mut().unwrap().target = None;
        }
        unsafe {
            let _ = ValidateRect(Some(self.panel.as_ref().unwrap().hwnd), None);
        }
    }

    /// Один элемент окна настроек.
    fn paint_ctl(&self, g: &crate::gfx::Painter, p: &Panel, c: &Ctl, r: Rect, hover: bool, rad: f32) {
        let th = self.th();
        match &c.kind {
            Kind::Header(s) => {
                let top = c.fixed;
                g.text(s, r, &Text::new(if top { 16.0 } else { 13.0 }, if top { th.text } else { crate::view::accent_text(&th) }).bold(true))
            }
            Kind::Label(s) => g.text(s, r, &Text::new(12.0, th.muted).wrap(true)),
            Kind::Value(s) => g.text(s, r, &Text::new(13.0, th.text).center()),
            Kind::Nav(s, on) => {
                if *on || hover {
                    g.fill_round(r, rad, if *on { th.active } else { th.hover });
                }
                if *on {
                    g.fill_round(Rect { r: r.l + 3.0, t: r.t + 8.0, b: r.b - 8.0, ..r }, 1.5, th.accent);
                }
                g.text(s, Rect { l: r.l + 12.0, ..r }, &Text::new(13.0, th.text).bold(*on));
            }
            Kind::Button(s, on) => {
                let bg = if *on { th.accent } else if hover { th.hover } else { th.panel };
                g.fill_round(r, rad, bg);
                let col = if *on { on_accent(&th) } else { th.text };
                if c.id == Some(Id::Close) {
                    g.glyph('\u{E711}', r, 12.0, col);
                } else {
                    g.text(s, r, &Text::new(12.0, col).center());
                }
            }
            Kind::Toggle(s, on) => {
                if hover {
                    g.fill_round(r, rad, th.hover);
                }
                let sw = Rect::xywh(r.r - 44.0, r.t + (r.h() - 20.0) / 2.0, 40.0, 20.0);
                g.fill_round(sw, 10.0, if *on { th.accent } else { th.line });
                let knob = if *on { Rect::xywh(sw.r - 18.0, sw.t + 2.0, 16.0, 16.0) } else { Rect::xywh(sw.l + 2.0, sw.t + 2.0, 16.0, 16.0) };
                g.ellipse(knob, if *on { on_accent(&th) } else { th.text });
                g.text(s, Rect { l: r.l + 6.0, r: sw.l - 8.0, ..r }, &Text::new(12.0, th.text));
            }
            Kind::Swatch(col, on) => {
                let cc = crate::config::parse_color(col).unwrap_or(th.accent);
                g.fill_round(r, r.h() / 2.0, cc);
                if *on {
                    g.stroke_round(r.inset(-3.0), r.h() / 2.0 + 3.0, th.text, 2.0);
                }
            }
            Kind::Field => {
                let (f, hint) = match c.id {
                    Some(Id::FontField) => (&p.font, "Введите название шрифта…"),
                    Some(Id::SearchField) => (&p.search, "Поиск по настройкам: шрифт, фон, клавиша Win…"),
                    _ => (&p.accent, "#rrggbb"),
                };
                paint_field(g, &th, r, f, hint, rad.min(8.0), p.focus == c.id);
                if c.id == Some(Id::SearchField) && p.search.is_empty() {
                    g.glyph('\u{E721}', Rect { l: r.r - 30.0, ..r }, 12.0, th.muted);
                }
            }
            Kind::Font(name, on) => {
                if *on || hover {
                    g.fill_round(r, rad, if *on { th.active } else { th.hover });
                }
                g.text_in(name, Rect { l: r.l + 10.0, r: r.r - 70.0, ..r }, name, 14.0, th.text);
                g.text_in("Абв Abc", Rect { l: r.r - 70.0, r: r.r - 6.0, ..r }, name, 12.0, th.muted);
            }
        }
    }

    fn panel_hit(&self, x: f32, y: f32) -> Option<(Id, Rect)> {
        let p = self.panel.as_ref()?;
        let (ctls, content_h) = self.panel_layout(p);
        let view_h = p.size.1 as f32 / p.scale;
        let scroll = p.scroll.clamp(0.0, (content_h - view_h).max(0.0));
        // Сначала неподвижные (они поверх), потом прокручиваемые — только в своей области.
        let fixed = ctls.iter().filter(|c| c.fixed && c.id.is_some()).map(|c| (c.id.unwrap(), c.r)).find(|(_, r)| r.contains(x, y));
        fixed.or_else(|| {
            if x < NAV || y < TOP {
                return None;
            }
            ctls.into_iter().filter(|c| !c.fixed && c.id.is_some()).map(|c| (c.id.unwrap(), c.r.offset(0.0, -scroll))).find(|(_, r)| r.contains(x, y))
        })
    }

    fn panel_point(&self, lp: LPARAM) -> (f32, f32) {
        let Some(p) = &self.panel else { return (0.0, 0.0) };
        let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
        unsafe {
            let _ = ScreenToClient(p.hwnd, &mut pt);
        }
        (pt.x as f32 / p.scale, pt.y as f32 / p.scale)
    }

    pub(crate) fn panel_event(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        self.panel.as_ref()?;
        match msg {
            WM_POINTERDOWN => {
                let id = (wp.0 & 0xFFFF) as u32;
                let (x, y) = self.panel_point(lp);
                let hit = self.panel_hit(x, y);
                let scroll = self.panel.as_ref().unwrap().scroll;
                let mut kind = windows::Win32::UI::WindowsAndMessaging::POINTER_INPUT_TYPE::default();
                let mouse = unsafe { GetPointerType(id, &mut kind) }.is_ok() && kind.0 == 4;
                if mouse {
                    unsafe { SetCapture(self.panel.as_ref().unwrap().hwnd) };
                }
                // Поле ввода: курсор туда, где коснулись.
                if let Some((fid @ (Id::FontField | Id::AccentField | Id::SearchField), r)) = hit {
                    let gfx = &self.gfx;
                    let p = self.panel.as_mut().unwrap();
                    p.focus = Some(fid);
                    let f = p.field_mut(fid);
                    place_caret(gfx, r, f, x);
                    if !mouse && self.layout.settings.touch_keyboard {
                        winutil::toggle_touch_keyboard();
                    }
                }
                self.panel.as_mut().unwrap().press = Some((id, y, scroll, false, hit.map(|h| h.0)));
                self.render_panel();
            }
            WM_POINTERUPDATE => {
                let (x, y) = self.panel_point(lp);
                let id = (wp.0 & 0xFFFF) as u32;
                let hit = self.panel_hit(x, y).map(|h| h.0);
                let p = self.panel.as_mut().unwrap();
                match &mut p.press {
                    Some((pid, y0, s0, moved, _)) if *pid == id => {
                        // Пальцем или пером по окну — прокрутка.
                        if *moved || (y - *y0).abs() > 8.0 {
                            *moved = true;
                            p.scroll = (*s0 - (y - *y0)).max(0.0);
                            self.render_panel();
                        }
                    }
                    _ => {
                        if hit != p.hover {
                            p.hover = hit;
                            self.render_panel();
                        }
                    }
                }
            }
            WM_POINTERUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (x, y) = self.panel_point(lp);
                let press = self.panel.as_mut().unwrap().press.take();
                if let Some((_, _, _, false, Some(id))) = press {
                    if self.panel_hit(x, y).map(|h| h.0) == Some(id) {
                        self.panel_action(id);
                    }
                }
                if self.panel.is_some() {
                    self.render_panel();
                }
            }
            WM_POINTERWHEEL | WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
                let p = self.panel.as_mut().unwrap();
                p.scroll = (p.scroll - delta / 120.0 * 60.0).max(0.0);
                self.render_panel();
            }
            WM_KEYDOWN => {
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let vk = VIRTUAL_KEY(wp.0 as u16);
                let p = self.panel.as_mut().unwrap();
                let Some(focus) = p.focus else {
                    if vk == VK_ESCAPE {
                        self.close_panel();
                    }
                    return Some(LRESULT(0));
                };
                let f = p.field_mut(focus);
                let handled = match vk {
                    VK_ESCAPE => {
                        p.focus = None;
                        true
                    }
                    VK_RETURN => {
                        self.apply_field(focus);
                        true
                    }
                    VK_BACK => {
                        f.backspace(ctrl);
                        true
                    }
                    VK_DELETE => {
                        f.delete();
                        true
                    }
                    VK_LEFT => {
                        f.left();
                        true
                    }
                    VK_RIGHT => {
                        f.right();
                        true
                    }
                    VK_HOME => {
                        f.home();
                        true
                    }
                    VK_END => {
                        f.end();
                        true
                    }
                    VIRTUAL_KEY(0x41) if ctrl => {
                        f.select_all();
                        true
                    }
                    VIRTUAL_KEY(0x56) if ctrl => {
                        if let Some(t) = crate::app::clipboard_text() {
                            f.insert(t.lines().next().unwrap_or(""));
                        }
                        true
                    }
                    _ => false,
                };
                if handled {
                    if focus == Id::SearchField {
                        self.panel.as_mut().unwrap().scroll = 0.0;
                    }
                    // Цвет акцента применяется сразу, как только набран целиком.
                    if focus == Id::AccentField && crate::config::parse_color(&self.panel.as_ref().unwrap().accent.text).is_some() {
                        self.apply_field(Id::AccentField);
                    }
                    self.render_panel();
                }
            }
            WM_CHAR => {
                if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                    let p = self.panel.as_mut().unwrap();
                    if let Some(focus) = p.focus {
                        let mut b = [0u8; 4];
                        let f = p.field_mut(focus);
                        f.insert(c.encode_utf8(&mut b));
                        p.scroll = if focus == Id::SearchField { 0.0 } else { p.scroll.min(400.0) };
                        if focus == Id::AccentField && crate::config::parse_color(&self.panel.as_ref().unwrap().accent.text).is_some() {
                            self.apply_field(Id::AccentField);
                        }
                        self.render_panel();
                    }
                }
            }
            WM_PAINT => {
                let hwnd = self.panel.as_ref().unwrap().hwnd;
                let mut ps = PAINTSTRUCT::default();
                unsafe {
                    BeginPaint(hwnd, &mut ps);
                }
                self.render_panel();
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            WM_ACTIVATE => {
                // Фокус ушёл не в меню и не в настройки — закрываем и то и другое, как обычный «Пуск».
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    let to = HWND(lp.0 as *mut _);
                    if !self.ours(to) && self.modal == 0 && !self.edit {
                        self.hide();
                        return Some(LRESULT(0));
                    }
                }
                // Остальное — как обычно: Windows отдаёт окну фокус клавиатуры.
                return None;
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// Шрифты, подходящие к набранному: сначала те, что начинаются с него, потом те, где оно внутри.
    /// Пусто — ничего (список «первых по алфавиту» не нужен).
    fn font_matches(&self, typed: &str) -> Vec<(usize, String)> {
        let q = typed.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let fams = self.gfx.families();
        let mut out: Vec<(u8, usize, String)> = fams
            .iter()
            .enumerate()
            .filter_map(|(k, f)| {
                let l = f.to_lowercase();
                let rank = if l == q { 0 } else if l.starts_with(&q) { 1 } else if l.split([' ', '-']).any(|w| w.starts_with(&q)) { 2 } else if l.contains(&q) { 3 } else { return None };
                Some((rank, k, f.clone()))
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        out.into_iter().map(|(_, k, f)| (k, f)).collect()
    }

    fn apply_field(&mut self, id: Id) {
        let Some(p) = &self.panel else { return };
        match id {
            Id::FontField => {
                // Enter — лучший подходящий шрифт.
                let Some((_, name)) = self.font_matches(&p.font.text).into_iter().next() else {
                    return self.toast("Такого шрифта нет");
                };
                if let Some(p) = &mut self.panel {
                    p.font = Field::new(String::new());
                    p.focus = None;
                }
                if name != self.layout.settings.font {
                    self.change(|a| a.layout.settings.font = name);
                }
            }
            Id::AccentField => {
                let c = p.accent.text.trim().to_string();
                if crate::config::parse_color(&c).is_some() && c != self.layout.theme.accent {
                    self.change(|a| a.layout.theme.accent = c);
                }
            }
            _ => {}
        }
    }

    /// Изменение настроек: можно отменить (Ctrl+Z в правке), меню сразу перерисовывается.
    fn change(&mut self, f: impl FnOnce(&mut App)) {
        self.snapshot();
        f(self);
        self.after_layout_change();
        self.place_panel();
    }

    fn panel_action(&mut self, id: Id) {
        let step = |v: f32, d: i32, by: f32, lo: f32, hi: f32| (v + d as f32 * by).clamp(lo, hi);
        match id {
            Id::Close => return self.close_panel(),
            Id::Style(k) => {
                let st = Style::ALL[k];
                self.change(|a| {
                    let accent = a.layout.theme.accent.clone();
                    a.layout.settings.style = st;
                    // Material 3 — свои тональные цвета; остальные шаблоны — обычная тёмная схема с вашим акцентом.
                    a.layout.theme = st.theme(&accent);
                    if st == Style::Glass {
                        a.layout.settings.backdrop = Backdrop::Acrylic;
                        if a.layout.settings.opacity >= 255 {
                            a.layout.settings.opacity = 153;
                        }
                    }
                });
                if let Some(p) = &self.panel {
                    winutil::style_window(p.hwnd, self.th().line, winutil::Backdrop::None, st.round_window());
                }
            }
            Id::Swatch(k) => {
                let c = SWATCHES[k].to_string();
                if let Some(p) = &mut self.panel {
                    p.accent = Field::new(c.clone());
                }
                self.change(|a| a.layout.theme.accent = c);
            }
            Id::BgSwatch(k) => {
                let c = BG_SWATCHES[k];
                self.change(|a| {
                    let accent = a.layout.theme.accent.clone();
                    a.layout.theme = crate::config::theme_for_bg(c, &accent);
                });
            }
            Id::Palette(k) => self.open_picker(if k == 0 { crate::picker::ColorFor::Accent } else { crate::picker::ColorFor::MenuBg }),
            Id::FolderFont(d) => self.change(|a| {
                let v = if a.layout.settings.folder_font > 0.0 { a.layout.settings.folder_font } else { 13.0 };
                a.layout.settings.folder_font = (v + d as f32).clamp(9.0, 32.0);
            }),
            Id::TileGap(d) => self.change(|a| {
                let v = a.tile_gap();
                a.layout.settings.tile_gap = (v + d as f32 * 2.0).clamp(0.0, 32.0);
            }),
            Id::Backdrop(on) => self.change(|a| {
                a.layout.settings.backdrop = if on { Backdrop::Acrylic } else { Backdrop::Solid };
                // Размытие видно только сквозь полупрозрачный фон.
                if on && a.layout.settings.opacity >= 255 {
                    a.layout.settings.opacity = 166;
                }
            }),
            Id::Opacity(d) => self.change(|a| {
                let v = a.layout.settings.opacity as i32 + d * 13;
                a.layout.settings.opacity = v.clamp(77, 255) as u8;
            }),
            Id::Font(k) => {
                let Some(name) = self.gfx.families().get(k).cloned() else { return };
                if let Some(p) = &mut self.panel {
                    p.font = Field::new(name.clone());
                    p.focus = None;
                }
                self.change(|a| a.layout.settings.font = name);
            }
            Id::LabelSize(d) => self.change(|a| a.layout.settings.label_size = step(a.layout.settings.label_size, d, 1.0, 6.0, 72.0)),
            Id::Width(d) => self.change(|a| a.layout.settings.width = step(a.layout.settings.width, d, 20.0, 240.0, 4000.0)),
            Id::Height(d) => self.change(|a| a.layout.settings.height = step(a.layout.settings.height, d, 20.0, 200.0, 4000.0)),
            Id::Grid(k) => self.change(|a| a.layout.settings.grid = GRIDS[k]),
            Id::Place(k) => self.change(|a| a.layout.settings.place = [Place::Start, Place::Center, Place::Cursor][k]),
            Id::Margin(d) => self.change(|a| a.layout.settings.margin = step(a.layout.settings.margin, d, 4.0, 0.0, 200.0)),
            Id::Toggle(9) => {
                if let Err(e) = winutil::set_autostart(!winutil::autostart_enabled()) {
                    self.toast(&format!("Автозапуск: {e}"));
                }
            }
            Id::Elevate => {
                let _ = std::fs::remove_file(self.dir.join("no-admin"));
                // Копия с правами стартует, когда эта закроется: «уже запущено» держит эта.
                match winutil::restart_elevated() {
                    Ok(()) => {
                        self.hide();
                        unsafe { PostQuitMessage(0) };
                    }
                    Err(e) => self.toast(&e),
                }
            }
            Id::Toggle(k) => self.change(|a| {
                let s = &mut a.layout.settings;
                let v = match k {
                    0 => &mut s.close_after_launch,
                    1 => &mut s.type_to_search,
                    2 => &mut s.run_from_search,
                    3 => &mut s.rank_by_use,
                    4 => &mut s.show_hidden,
                    5 => &mut s.touch_keyboard,
                    6 => &mut s.catch_win_key,
                    7 => &mut s.catch_start_button,
                    _ => &mut s.tray_icon,
                };
                *v = !*v;
            }),
            Id::Export => self.panel_command(crate::app::PanelCmd::Export),
            Id::Import => self.panel_command(crate::app::PanelCmd::Import),
            Id::Folder => self.panel_command(crate::app::PanelCmd::Folder),
            Id::AccentField | Id::FontField | Id::SearchField => {}
            Id::Cat(k) => {
                if let Some(p) = &mut self.panel {
                    p.cat = k;
                    p.scroll = 0.0;
                    p.search = Field::new(String::new());
                    if p.focus == Some(Id::SearchField) {
                        p.focus = None;
                    }
                }
            }
        }
    }
}

pub extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_ACTIVATE as isize),
        0x02CC => return LRESULT(0x0000_0001 | 0x0000_0008 | 0x0000_0010 | 0x0001_0000 | 0x0008_0000 | 0x0010_0000),
        WM_ERASEBKGND => return LRESULT(1),
        _ => {}
    }
    if let Some(Some(r)) = crate::app::with_app(|a| a.panel_event(msg, wp, lp)) {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
