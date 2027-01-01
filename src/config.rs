//! Раскладка меню и настройки: файл `config\layout.toml` рядом с программой.
//!
//! Все размеры — в точках при 100 % масштаба (DIP), на экране они умножаются на масштаб монитора.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Layout {
    /// Версия файла: по ней старые раскладки обновляются при загрузке (нет в файле — 0).
    #[serde(default)]
    pub version: u32,
    pub settings: Settings,
    pub theme: Theme,
    pub pages: Vec<Page>,
}

pub const VERSION: u32 = 1;

impl Default for Layout {
    fn default() -> Self {
        Layout { version: VERSION, settings: Settings::default(), theme: Theme::default(), pages: vec![default_page()] }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// У кнопки «Пуск»: над панелью задач, слева или по центру — как кнопки на панели.
    #[default]
    Start,
    Center,
    Cursor,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Backdrop {
    #[default]
    Solid,
    /// Размытый полупрозрачный фон Windows 11.
    Acrylic,
}

/// Шаблон оформления плиток.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// Как в Windows 11: значок и подпись, без плиток.
    #[default]
    Windows11,
    /// Квадратные плитки.
    Tiles,
    /// Плитки со скруглёнными углами.
    Rounded,
    /// Material You (MD3): тональные поверхности из цвета акцента, крупные скругления.
    Material,
    /// Стекло: размытый фон и полупрозрачные плитки.
    Glass,
    /// Плитки цвета акцента, как живые плитки Windows 10.
    Metro,
}

impl Style {
    pub const ALL: [Style; 6] = [Style::Windows11, Style::Tiles, Style::Rounded, Style::Material, Style::Glass, Style::Metro];

    pub fn name(self) -> &'static str {
        match self {
            Style::Windows11 => "Windows 11",
            Style::Tiles => crate::lang::tr("Плитки"),
            Style::Rounded => crate::lang::tr("Скруглённые плитки"),
            Style::Material => "Material 3",
            Style::Glass => crate::lang::tr("Стекло"),
            Style::Metro => crate::lang::tr("Цветные плитки"),
        }
    }

    /// Скругление плиток.
    pub fn radius(self) -> f32 {
        match self {
            Style::Windows11 => 6.0,
            Style::Tiles | Style::Metro => 0.0,
            Style::Rounded => 10.0,
            Style::Material => 16.0,
            Style::Glass => 8.0,
        }
    }

    /// Воздух между плитками по умолчанию: фон плитки рисуется с этим отступом внутрь.
    pub fn gap(self) -> f32 {
        match self {
            Style::Windows11 => 0.0,
            Style::Tiles | Style::Metro => 4.0,
            Style::Rounded | Style::Glass => 6.0,
            Style::Material => 8.0,
        }
    }

    /// Скруглённые углы самого окна меню.
    pub fn round_window(self) -> bool {
        matches!(self, Style::Rounded | Style::Material | Style::Glass)
    }

    /// Цвета шаблона. `None` — оставить свои (тёмные, как в Best Inventory и HTML Note).
    pub fn theme(self, accent: &str) -> Theme {
        match self {
            // Тёмная схема Material 3 (базовая, от фиолетового) с вашим акцентом.
            Style::Material => Theme {
                bg: "#141218".into(),
                panel: "#211f26".into(),
                line: "#49454f".into(),
                text: "#e6e0e9".into(),
                muted: "#cac4d0".into(),
                accent: accent.into(),
                hover: "#36343b".into(),
                active: "#4a4458".into(),
                field: "#2b2930".into(),
            },
            _ => Theme { accent: accent.into(), ..Theme::default() },
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub style: Style,
    /// Касание поля ввода пальцем или пером показывает экранную клавиатуру Windows.
    pub touch_keyboard: bool,
    pub width: f32,
    pub height: f32,
    /// Шаг сетки при перетаскивании; 0 — без сетки, ставится точно куда отпустили.
    pub grid: f32,
    pub place: Place,
    /// Отступ от панели задач.
    pub margin: f32,
    pub font: String,
    pub label_size: f32,
    pub backdrop: Backdrop,
    /// Прозрачность всего окна, 30–255.
    pub opacity: u8,
    pub close_after_launch: bool,
    /// Набор текста сразу ищет программы.
    pub type_to_search: bool,
    /// Enter, когда ничего не нашлось, выполняет набранное как в окне «Выполнить».
    pub run_from_search: bool,
    /// Свой перехват клавиши Win (нужен, если не стоит мод Windhawk).
    pub catch_win_key: bool,
    /// Свой перехват кнопки «Пуск» и запасной: обычный Пуск, открытый пером или пальцем, заменяется этим.
    pub catch_start_button: bool,
    pub tray_icon: bool,
    /// В папках-меню показывать скрытые файлы.
    pub show_hidden: bool,
    /// Чаще запускаемые программы выше в результатах поиска.
    pub rank_by_use: bool,
    /// Размер шрифта в папках-меню; 0 — обычный (13).
    pub folder_font: f32,
    /// Воздух между плитками; меньше нуля — как в шаблоне оформления.
    pub tile_gap: f32,
    /// Язык: пусто — как в Windows, «ru», «en».
    pub lang: String,
    /// Своя картинка кнопки «Пуск» на панели задач (три состояния друг под другом); пусто — обычная кнопка Windows.
    pub start_button: String,
    /// Картинка на фоне поля; пусто — без картинки.
    pub bg_image: String,
    pub bg_fit: Fit,
    /// Непрозрачность картинки фона, 0.1–1.
    pub bg_image_opacity: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            style: Style::Windows11,
            touch_keyboard: true,
            width: 720.0,
            height: 640.0,
            grid: 8.0,
            place: Place::Start,
            margin: 0.0,
            font: "Segoe UI".into(),
            label_size: 12.0,
            backdrop: Backdrop::Solid,
            opacity: 255,
            close_after_launch: true,
            type_to_search: true,
            run_from_search: true,
            catch_win_key: true,
            catch_start_button: true,
            tray_icon: true,
            show_hidden: false,
            rank_by_use: true,
            folder_font: 0.0,
            tile_gap: -1.0,
            lang: String::new(),
            start_button: String::new(),
            bg_image: String::new(),
            bg_fit: Fit::Cover,
            bg_image_opacity: 1.0,
        }
    }
}

/// Цвета — в стиле Best Inventory и HTML Note: тёмные панели, один синий акцент, тонкие линии.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Theme {
    pub bg: String,
    pub panel: String,
    pub line: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub hover: String,
    pub active: String,
    pub field: String,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            bg: "#111214".into(),
            panel: "#18191c".into(),
            line: "#2c2e33".into(),
            text: "#e6e6e9".into(),
            muted: "#9a9ba3".into(),
            accent: "#5aa9ff".into(),
            hover: "#2a2c31".into(),
            active: "#2b3b52".into(),
            field: "#16171a".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Page {
    pub name: String,
    pub items: Vec<Item>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum LabelPos {
    #[default]
    Below,
    Above,
    Left,
    Right,
    /// Поверх картинки, внизу плитки.
    Inside,
    Hidden,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Вписать целиком.
    #[default]
    Contain,
    /// Заполнить плитку, лишнее обрезать.
    Cover,
    Stretch,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Flow {
    /// Как в газете: сверху вниз по столбцам, прокрутка общая.
    #[default]
    Columns,
    /// Слева направо по строкам.
    Rows,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum FolderOpen {
    #[default]
    Menu,
    Explorer,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Sys {
    AllApps,
    Settings,
    /// Меню: сон, гибернация, выключение, перезагрузка, выход, блокировка.
    Power,
    Shutdown,
    Restart,
    Sleep,
    Hibernate,
    Lock,
    SignOut,
    Explorer,
    TaskManager,
    Run,
    ControlPanel,
    /// Обычное меню «Пуск» Windows.
    WindowsStart,
}

impl Sys {
    pub const ALL: [Sys; 14] = [
        Sys::AllApps,
        Sys::Settings,
        Sys::Power,
        Sys::Shutdown,
        Sys::Restart,
        Sys::Sleep,
        Sys::Hibernate,
        Sys::Lock,
        Sys::SignOut,
        Sys::Explorer,
        Sys::TaskManager,
        Sys::Run,
        Sys::ControlPanel,
        Sys::WindowsStart,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Sys::AllApps => crate::lang::tr("Все приложения"),
            Sys::Settings => crate::lang::tr("Параметры"),
            Sys::Power => crate::lang::tr("Питание"),
            Sys::Shutdown => crate::lang::tr("Завершение работы"),
            Sys::Restart => crate::lang::tr("Перезагрузка"),
            Sys::Sleep => crate::lang::tr("Спящий режим"),
            Sys::Hibernate => crate::lang::tr("Гибернация"),
            Sys::Lock => crate::lang::tr("Заблокировать"),
            Sys::SignOut => crate::lang::tr("Выйти"),
            Sys::Explorer => crate::lang::tr("Проводник"),
            Sys::TaskManager => crate::lang::tr("Диспетчер задач"),
            Sys::Run => crate::lang::tr("Выполнить"),
            Sys::ControlPanel => crate::lang::tr("Панель управления"),
            Sys::WindowsStart => crate::lang::tr("Пуск Windows"),
        }
    }

    /// Значок из шрифта Segoe Fluent Icons / Segoe MDL2 Assets.
    pub fn glyph(self) -> char {
        match self {
            Sys::AllApps => '\u{E71D}',
            Sys::Settings => '\u{E713}',
            Sys::Power | Sys::Shutdown => '\u{E7E8}',
            Sys::Restart => '\u{E777}',
            Sys::Sleep => '\u{E708}',
            Sys::Hibernate => '\u{E823}',
            Sys::Lock => '\u{E72E}',
            Sys::SignOut => '\u{F3B1}',
            Sys::Explorer => '\u{EC50}',
            Sys::TaskManager => '\u{E9D9}',
            Sys::Run => '\u{E756}',
            Sys::ControlPanel => '\u{E8F1}',
            Sys::WindowsStart => '\u{E782}',
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    /// Программа, файл, ссылка или любой объект оболочки (`shell:AppsFolder\…`, `::{CLSID}`).
    Shortcut {
        target: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        args: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        workdir: String,
        #[serde(default, skip_serializing_if = "is_false")]
        admin: bool,
    },
    /// Любая папка — обычная, сетевая, облачная или виртуальная — открывается как меню.
    Folder {
        path: String,
        #[serde(default)]
        open: FolderOpen,
    },
    System { action: Sys },
    /// Список всех программ в несколько столбцов.
    Apps {
        #[serde(default = "col_w")]
        col_w: f32,
        #[serde(default = "row_h")]
        row_h: f32,
        #[serde(default)]
        flow: Flow,
        #[serde(default = "yes")]
        letters: bool,
    },
    Search,
    /// Необязательная рамка для порядка: ярлыки к ней не привязаны.
    Group {
        #[serde(default = "yes")]
        move_contents: bool,
    },
    /// Просто надпись.
    Text,
}

fn col_w() -> f32 {
    210.0
}
fn row_h() -> f32 {
    34.0
}
fn yes() -> bool {
    true
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}

impl Default for Kind {
    fn default() -> Self {
        Kind::Text
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Item {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: Kind,
    /// Своя подпись; пусто — имя объекта.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub label_pos: LabelPos,
    /// 0 — размер из настроек.
    #[serde(skip_serializing_if = "is_zero")]
    pub label_size: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub label_dx: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub label_dy: f32,
    #[serde(skip_serializing_if = "is_false")]
    pub label_bold: bool,
    /// Своя картинка: файл любого распространённого формата, SVG или значок `файл.dll,номер`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub image: String,
    pub fit: Fit,
    /// Множитель размера значка.
    #[serde(skip_serializing_if = "is_one")]
    pub icon_scale: f32,
    /// Фон плитки, `#rrggbb` или `#rrggbbaa`; пусто — без фона.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub color: String,
    /// Закрывать ли меню после запуска с этого ярлыка (для группы и списка — для всего внутри).
    /// Нет значения — как у группы вокруг или как в настройках.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close: Option<bool>,
}

impl Default for Item {
    fn default() -> Self {
        Item {
            x: 0.0,
            y: 0.0,
            w: 80.0,
            h: 80.0,
            kind: Kind::Text,
            label: String::new(),
            label_pos: LabelPos::Below,
            label_size: 0.0,
            label_dx: 0.0,
            label_dy: 0.0,
            label_bold: false,
            image: String::new(),
            fit: Fit::Contain,
            icon_scale: 1.0,
            color: String::new(),
            close: None,
        }
    }
}

impl Item {
    pub fn new(kind: Kind, x: f32, y: f32, w: f32, h: f32) -> Item {
        Item { x, y, w, h, kind, ..Default::default() }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    pub fn inside(&self, outer: &Item) -> bool {
        self.x >= outer.x - 0.5 && self.y >= outer.y - 0.5 && self.x + self.w <= outer.x + outer.w + 0.5 && self.y + self.h <= outer.y + outer.h + 0.5
    }

    pub fn is_group(&self) -> bool {
        matches!(self.kind, Kind::Group { .. })
    }
}

fn default_page() -> Page {
    use Kind::*;
    let tile = |kind: Kind, i: usize| Item::new(kind, 16.0 + i as f32 * 88.0, 16.0, 80.0, 80.0);
    let folder = |path: &str| Folder { path: path.into(), open: FolderOpen::Menu };
    let mut user = Item::new(folder("%USERPROFILE%"), 16.0, 584.0, 208.0, 40.0);
    user.label_pos = LabelPos::Right;
    let mut power = Item::new(System { action: Sys::Power }, 664.0, 584.0, 40.0, 40.0);
    power.label_pos = LabelPos::Hidden;
    let mut settings = Item::new(System { action: Sys::Settings }, 616.0, 584.0, 40.0, 40.0);
    settings.label_pos = LabelPos::Hidden;
    Page {
        name: "Главная".into(),
        items: vec![
            tile(System { action: Sys::Explorer }, 0),
            tile(folder("shell:Personal"), 1),
            tile(folder("shell:Downloads"), 2),
            tile(folder("shell:Desktop"), 3),
            tile(System { action: Sys::TaskManager }, 4),
            tile(System { action: Sys::ControlPanel }, 5),
            Item::new(Apps { col_w: col_w(), row_h: row_h(), flow: Flow::Columns, letters: true }, 16.0, 112.0, 688.0, 456.0),
            user,
            settings,
            power,
        ],
    }
}

/// Счётчики запусков и прочее, что меняется само (отдельно от раскладки).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct State {
    pub launches: std::collections::BTreeMap<String, u32>,
    pub page: usize,
    /// Последние выбранные цвета (новые первыми).
    pub recent_colors: Vec<String>,
    /// Сохранённые цвета.
    pub saved_colors: Vec<String>,
    /// Свои стили оформления, сохранённые из окна настроек.
    pub styles: Vec<SavedStyle>,
    /// Просьба поддержать автора: когда впервые запустили (мс с 1970), когда показать снова, «никогда».
    pub support_first: u64,
    pub support_next: u64,
    pub support_never: bool,
}

/// Свой стиль: шаблон, цвета, фон, шрифт и размеры — всё, что относится к виду, без ярлыков.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SavedStyle {
    pub name: String,
    pub style: Style,
    pub theme: Theme,
    pub backdrop: Backdrop,
    pub opacity: u8,
    pub font: String,
    pub label_size: f32,
    pub folder_font: f32,
    pub tile_gap: f32,
    pub bg_image: String,
    pub bg_fit: Fit,
    pub bg_image_opacity: f32,
}

impl SavedStyle {
    pub fn take(name: String, l: &Layout) -> SavedStyle {
        let s = &l.settings;
        SavedStyle {
            name,
            style: s.style,
            theme: l.theme.clone(),
            backdrop: s.backdrop,
            opacity: s.opacity,
            font: s.font.clone(),
            label_size: s.label_size,
            folder_font: s.folder_font,
            tile_gap: s.tile_gap,
            bg_image: s.bg_image.clone(),
            bg_fit: s.bg_fit,
            bg_image_opacity: s.bg_image_opacity,
        }
    }

    pub fn apply(&self, l: &mut Layout) {
        let s = &mut l.settings;
        s.style = self.style;
        l.theme = self.theme.clone();
        s.backdrop = self.backdrop;
        s.opacity = self.opacity.max(30);
        if !self.font.is_empty() {
            s.font = self.font.clone();
        }
        if self.label_size > 0.0 {
            s.label_size = self.label_size;
        }
        s.folder_font = self.folder_font;
        s.tile_gap = self.tile_gap;
        s.bg_image = self.bg_image.clone();
        s.bg_fit = self.bg_fit;
        s.bg_image_opacity = if self.bg_image_opacity > 0.0 { self.bg_image_opacity } else { 1.0 };
    }
}

pub fn layout_path(dir: &Path) -> PathBuf {
    dir.join("layout.toml")
}

pub fn state_path(dir: &Path) -> PathBuf {
    dir.join("state.toml")
}

/// Раскладка из файла. Нет файла — раскладка по умолчанию; файл испорчен — она же и текст ошибки.
pub fn load(dir: &Path) -> (Layout, Option<String>) {
    let path = layout_path(dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<Layout>(&text) {
            Ok(mut l) => {
                if l.pages.is_empty() {
                    l.pages.push(Page { name: "Главная".into(), items: vec![] });
                }
                // Первая сборка ставила отступ 12 от краёв экрана; теперь меню прилегает к панели задач.
                if l.version < 1 {
                    l.settings.margin = 0.0;
                }
                l.version = VERSION;
                sanitize(&mut l);
                (l, None)
            }
            Err(e) => {
                // Испорченный файл не затираем: сохраняем копию рядом.
                let _ = std::fs::copy(&path, dir.join("layout.broken.toml"));
                (Layout::default(), Some(format!("{}: {e}", path.display())))
            }
        },
        Err(_) => (Layout::default(), None),
    }
}

/// Числа из файла, исправленного руками, — в разумных пределах.
pub fn sanitize(l: &mut Layout) {
    let fix = |v: f32, lo: f32, hi: f32, def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
    let s = &mut l.settings;
    s.width = fix(s.width, 240.0, 4000.0, 720.0);
    s.height = fix(s.height, 200.0, 4000.0, 640.0);
    s.grid = fix(s.grid, 0.0, 128.0, 8.0);
    s.margin = fix(s.margin, 0.0, 400.0, 0.0);
    s.label_size = fix(s.label_size, 6.0, 72.0, 12.0);
    s.opacity = s.opacity.max(30);
    s.folder_font = fix(s.folder_font, 0.0, 40.0, 0.0);
    s.tile_gap = fix(s.tile_gap, -1.0, 40.0, -1.0);
    for p in &mut l.pages {
        for it in &mut p.items {
            it.w = fix(it.w, 8.0, 4000.0, 80.0);
            it.h = fix(it.h, 8.0, 4000.0, 80.0);
            // Прежние сборки могли увести ярлыки далеко за край: предел большой, чтобы ряды не слиплись.
            it.x = fix(it.x, -1e6, 1e6, 0.0);
            it.y = fix(it.y, -1e6, 1e6, 0.0);
            it.label_size = fix(it.label_size, 0.0, 200.0, 0.0);
            it.icon_scale = fix(it.icon_scale, 0.05, 5.0, 1.0);
            if let Kind::Apps { col_w, row_h, .. } = &mut it.kind {
                *col_w = fix(*col_w, 60.0, 2000.0, 210.0);
                *row_h = fix(*row_h, 16.0, 400.0, 34.0);
            }
        }
    }
    keep_inside(l);
}

/// Границы ярлыков страницы: слева, сверху, справа, снизу.
fn bounds(items: &[Item]) -> Option<(f32, f32, f32, f32)> {
    (!items.is_empty()).then(|| {
        items.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, it| (b.0.min(it.x), b.1.min(it.y), b.2.max(it.x + it.w), b.3.max(it.y + it.h)))
    })
}

/// Меньше этого меню не сделать: ярлыки самой большой страницы не поместятся.
pub fn content_size(l: &Layout) -> (f32, f32) {
    l.pages.iter().filter_map(|p| bounds(&p.items)).fold((0.0, 0.0), |(w, h), b| (w.max(b.2 - b.0), h.max(b.3 - b.1)))
}

/// Ни один ярлык не остаётся за краем меню: оттуда его не достать. Страница сдвигается целиком, ярлыки
/// друг относительно друга стоят как стояли. Не хватает места — меню становится больше.
pub fn keep_inside(l: &mut Layout) {
    let (w, h) = content_size(l);
    l.settings.width = l.settings.width.max((w - 0.01).ceil().min(4000.0));
    l.settings.height = l.settings.height.max((h - 0.01).ceil().min(4000.0));
    fit_pages(l);
}

/// Меню не больше `w`×`h` (экран): страницы сдвигаются внутрь, а которые не помещаются — уменьшаются целиком.
pub fn fit_screen(l: &mut Layout, w: f32, h: f32) {
    l.settings.width = l.settings.width.min(w);
    l.settings.height = l.settings.height.min(h);
    fit_pages(l);
}

fn fit_pages(l: &mut Layout) {
    let (w, h) = (l.settings.width, l.settings.height);
    // Сдвиг ровно на столько, на сколько страница вышла за край.
    let shift = |lo: f32, hi: f32, size: f32| if lo < -0.01 { -lo } else if hi > size + 0.01 { (size - hi).max(-lo) } else { 0.0 };
    for p in &mut l.pages {
        let Some(b) = bounds(&p.items) else { continue };
        let k = (w / (b.2 - b.0)).min(h / (b.3 - b.1)).min(1.0);
        if k < 0.9999 {
            for it in &mut p.items {
                (it.x, it.y, it.w, it.h) = (b.0 + (it.x - b.0) * k, b.1 + (it.y - b.1) * k, it.w * k, it.h * k);
            }
        }
        let (dx, dy) = (shift(b.0, b.0 + (b.2 - b.0) * k, w), shift(b.1, b.1 + (b.3 - b.1) * k, h));
        if dx != 0.0 || dy != 0.0 {
            for it in &mut p.items {
                it.x += dx;
                it.y += dy;
            }
        }
    }
}

/// Левый верхний угол меню размером `size`. `mon` и `work` — экран и он же без панели задач: левая, верхняя,
/// правая и нижняя стороны. `centered` — значки на панели задач по центру.
pub fn corner(place: Place, mon: [f32; 4], work: [f32; 4], margin: f32, centered: bool, cursor: (f32, f32), size: (f32, f32)) -> (f32, f32) {
    let ([left, top, right, bottom], (w, h)) = (work, size);
    let (x, y) = match place {
        Place::Center => ((left + right - w) / 2.0, (top + bottom - h) / 2.0),
        Place::Cursor => (cursor.0 - w / 2.0, cursor.1 - h / 2.0),
        // Панель слева, справа, снизу (или скрывается сама), сверху.
        Place::Start if left > mon[0] => (left + margin, top + margin),
        Place::Start if right < mon[2] => (right - w - margin, top + margin),
        Place::Start => {
            let x = if centered { (left + right - w) / 2.0 } else { left + margin };
            (x, if bottom < mon[3] || work == mon { bottom - h - margin } else { top + margin })
        }
    };
    (x.clamp(left, (right - w).max(left)), y.clamp(top, (bottom - h).max(top)))
}

/// Какую часть прироста размера забирает каждый край меню: левый, верхний, правый, нижний. 0 — край закреплён,
/// 1 — двигается только он, 0,5 — меню растёт в обе стороны. `at` — как в `resize`.
pub fn shares(size: (f32, f32), at: impl Fn(f32, f32) -> (f32, f32)) -> [f32; 4] {
    let (a, b) = (at(size.0, size.1), at(size.0 - 1.0, size.1 - 1.0));
    let half = |v: f32| ((v * 2.0).round() / 2.0).clamp(0.0, 1.0);
    let (x, y) = (half(b.0 - a.0), half(b.1 - a.1));
    [x, y, 1.0 - x, 1.0 - y]
}

/// Новый размер меню `want`, но не больше экрана `most` и не меньше ярлыков. Ярлыки остаются на тех же точках
/// экрана: `at` говорит, где на экране окажется левый верхний угол меню такого размера, и ярлыки
/// сдвигаются внутри меню ровно навстречу ему.
pub fn resize(l: &mut Layout, want: (f32, f32), most: (f32, f32), at: impl Fn(f32, f32) -> (f32, f32)) {
    let old = (l.settings.width, l.settings.height);
    let b = l.pages.iter().filter_map(|p| bounds(&p.items)).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    let b = b.unwrap_or((f32::MAX, f32::MAX, f32::MIN, f32::MIN));
    let (w, dx) = hold(want.0, 240.0, most.0, old.0, (b.0, b.2), |w| at(w, old.1).0);
    let (h, dy) = hold(want.1, 200.0, most.1, old.1, (b.1, b.3), |h| at(old.0, h).1);
    (l.settings.width, l.settings.height) = (w, h);
    for it in l.pages.iter_mut().flat_map(|p| p.items.iter_mut()) {
        it.x += dx;
        it.y += dy;
    }
    fit_pages(l);
}

/// То же по одной оси: размер и сдвиг ярлыков. `used` — место от первого ярлыка до последнего.
fn hold(want: f32, least: f32, most: f32, old: f32, used: (f32, f32), at: impl Fn(f32) -> f32) -> (f32, f32) {
    if want == old {
        return (old, 0.0);
    }
    let from = at(old);
    let mut size = want.max(least).round().min(most.min(3000.0));
    // Край дошёл до ярлыка — дальше не сжимается. Меню по центру растёт в обе стороны, поэтому не за один раз.
    for _ in 0..64 {
        let o = at(size);
        let hidden = (o - from - used.0).max(0.0) + (from + used.1 - o - size).max(0.0);
        if hidden < 0.01 || size >= most {
            break;
        }
        size = (size + hidden.ceil()).min(most);
    }
    (size, ((from - at(size)) * 2.0).round() / 2.0)
}

/// Размер меню и места ярлыков — без остального.
#[derive(Clone, PartialEq)]
pub struct Geometry(f32, f32, Vec<Vec<(f32, f32, f32, f32)>>);

impl Geometry {
    pub fn of(l: &Layout) -> Self {
        Geometry(l.settings.width, l.settings.height, l.pages.iter().map(|p| p.items.iter().map(|i| (i.x, i.y, i.w, i.h)).collect()).collect())
    }

    /// Вернуть размер и места. Страницы и ярлыки должны быть те же.
    pub fn apply(&self, l: &mut Layout) {
        (l.settings.width, l.settings.height) = (self.0, self.1);
        for (p, g) in l.pages.iter_mut().zip(&self.2) {
            for (it, g) in p.items.iter_mut().zip(g) {
                (it.x, it.y, it.w, it.h) = *g;
            }
        }
    }
}

pub fn save(dir: &Path, layout: &Layout) -> Result<(), String> {
    let text = toml::to_string_pretty(layout).map_err(|e| e.to_string())?;
    write_atomic(&layout_path(dir), &text)
}

pub fn load_state(dir: &Path) -> State {
    std::fs::read_to_string(state_path(dir)).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_state(dir: &Path, state: &State) {
    if let Ok(text) = toml::to_string(state) {
        let _ = write_atomic(&state_path(dir), &text);
    }
}

/// Запись через временный файл: при сбое старая раскладка остаётся целой.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Цвет `#rgb`, `#rrggbb` или `#rrggbbaa` → RGBA 0..1.
pub fn parse_color(s: &str) -> Option<[f32; 4]> {
    let h = s.trim().trim_start_matches('#');
    let v = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok().map(|b| b as f32 / 255.0);
    match h.len() {
        3 => {
            let d = |i: usize| u8::from_str_radix(h.get(i..i + 1)?, 16).ok().map(|b| (b * 17) as f32 / 255.0);
            Some([d(0)?, d(1)?, d(2)?, 1.0])
        }
        6 => Some([v(0)?, v(2)?, v(4)?, 1.0]),
        8 => Some([v(0)?, v(2)?, v(4)?, v(6)?]),
        _ => None,
    }
}

/// Цвет `#rrggbb` (или `#rrggbbaa`, если прозрачность не полная).
pub fn hex_color(c: [f32; 4]) -> String {
    let b = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    if b[3] == 255 { format!("#{:02x}{:02x}{:02x}", b[0], b[1], b[2]) } else { format!("#{:02x}{:02x}{:02x}{:02x}", b[0], b[1], b[2], b[3]) }
}

/// Яркость цвета (0 — чёрный, 1 — белый).
pub fn luminance(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Цвета под выбранный фон меню: панели, линии и текст подстраиваются к фону, акцент остаётся.
pub fn theme_for_bg(bg: &str, accent: &str) -> Theme {
    let b = parse_color(bg).unwrap_or([0.07, 0.07, 0.08, 1.0]);
    let light = luminance(b) > 0.55;
    let toward = if light { [0.0, 0.0, 0.0, 1.0] } else { [1.0, 1.0, 1.0, 1.0] };
    let mixed = |k: f32| hex_color([b[0] + (toward[0] - b[0]) * k, b[1] + (toward[1] - b[1]) * k, b[2] + (toward[2] - b[2]) * k, 1.0]);
    Theme {
        bg: hex_color([b[0], b[1], b[2], 1.0]),
        panel: mixed(0.05),
        line: mixed(0.14),
        text: if light { "#1b1b1f".into() } else { "#e6e6e9".into() },
        muted: if light { "#55565c".into() } else { "#9a9ba3".into() },
        accent: accent.into(),
        hover: mixed(0.09),
        active: mixed(0.16),
        field: mixed(0.03),
    }
}

/// Раскрывает `%ПЕРЕМЕННЫЕ%` окружения в пути.
pub fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(v) if !name.is_empty() => out.push_str(&v),
                    _ => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_follows_background() {
        let dark = theme_for_bg("#202830", "#5aa9ff");
        assert_eq!(dark.bg, "#202830");
        assert!(luminance(parse_color(&dark.text).unwrap()) > 0.8);
        assert!(luminance(parse_color(&dark.panel).unwrap()) > luminance(parse_color(&dark.bg).unwrap()));
        let light = theme_for_bg("#f2f2f2", "#5aa9ff");
        assert!(luminance(parse_color(&light.text).unwrap()) < 0.2);
        assert_eq!(hex_color([1.0, 0.0, 0.5, 1.0]), "#ff0080");
        assert_eq!(hex_color([1.0, 0.0, 0.5, 0.5]), "#ff008080");
    }

    #[test]
    fn backup_roundtrips() {
        let mut l = Layout::default();
        l.settings.width = 999.0;
        let st = State { recent_colors: vec!["#123456".into()], ..Default::default() };
        // Свой стиль возвращает вид как был.
        let saved = SavedStyle::take("x".into(), &l);
        let mut l2 = Layout::default();
        l2.settings.font = "Other".into();
        saved.apply(&mut l2);
        assert_eq!(l2.settings.font, l.settings.font);
        let all = parse_backup(&backup_text(&l, &st, true)).unwrap();
        assert_eq!(all.settings.unwrap().width, 999.0);
        assert_eq!(all.recent_colors, vec!["#123456".to_string()]);
        assert_eq!(all.pages.len(), l.pages.len());
        let pages = parse_backup(&backup_text(&l, &st, false)).unwrap();
        assert!(pages.settings.is_none() && pages.theme.is_none() && pages.recent_colors.is_empty());
        assert_eq!(pages.pages.len(), l.pages.len());
        // Старый файл раскладки целиком — это «всё».
        let old = parse_backup(&toml::to_string_pretty(&l).unwrap()).unwrap();
        assert!(old.settings.is_some());
    }

    fn two_icons(w: f32, h: f32, y: f32) -> Layout {
        let mut l = Layout::default();
        (l.settings.width, l.settings.height) = (w, h);
        l.pages.truncate(1);
        l.pages[0].items = vec![Item::new(Kind::Text, 0.0, y, 80.0, 80.0), Item::new(Kind::Text, 480.0, y + 292.0, 80.0, 80.0)];
        l
    }

    fn inside(l: &Layout) -> bool {
        l.pages.iter().flat_map(|p| &p.items).all(|i| i.x >= -0.01 && i.y >= -0.01 && i.x + i.w <= l.settings.width + 0.01 && i.y + i.h <= l.settings.height + 0.01)
    }

    #[test]
    fn icons_stay_on_screen_when_menu_is_resized() {
        const SCREEN: (f32, f32) = (1920.0, 1047.0);
        // Где стоит меню: прижато к началу, по центру, прижато к концу, вокруг указателя у края экрана.
        let places: [(&str, fn(f32, f32) -> f32); 4] = [
            ("начало", |_, _| 0.0),
            ("центр", |size, room| (room - size) / 2.0),
            ("конец", |size, room| room - size),
            ("указатель", |size, room| (300.0 - size / 2.0).clamp(0.0, room - size)),
        ];
        for (name, place) in places {
            let at = |w: f32, h: f32| (place(w, SCREEN.0), place(h, SCREEN.1));
            let mut l = two_icons(600.0, 500.0, 60.0);
            let spot = |l: &Layout| {
                let o = at(l.settings.width, l.settings.height);
                l.pages[0].items.iter().map(|i| (o.0 + i.x, o.1 + i.y)).collect::<Vec<_>>()
            };
            let was = spot(&l);
            // Больше экрана, меньше ярлыков, туда и обратно, по много раз подряд.
            for want in [(3000.0, 3000.0), (700.0, 600.0), (0.0, 0.0), (601.0, 433.0), (5000.0, 200.0), (240.0, 5000.0), (604.0, 504.0)] {
                for _ in 0..50 {
                    resize(&mut l, want, SCREEN, at);
                    assert!(inside(&l), "{name}, до {want:?}");
                    assert!(l.settings.width <= SCREEN.0 && l.settings.height <= SCREEN.1);
                    for (a, b) in spot(&l).iter().zip(&was) {
                        assert!((a.0 - b.0).abs() < 0.6 && (a.1 - b.1).abs() < 0.6, "{name}, до {want:?}: {a:?} вместо {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn edges_at_taskbar_are_fixed() {
        const MON: [f32; 4] = [0.0, 0.0, 1920.0, 1080.0];
        let bars = [
            ("снизу", [0.0, 0.0, 1920.0, 1047.0]),
            ("сверху", [0.0, 33.0, 1920.0, 1080.0]),
            ("слева", [60.0, 0.0, 1920.0, 1080.0]),
            ("справа", [0.0, 0.0, 1860.0, 1080.0]),
        ];
        let free = |place, mon: [f32; 4], work, margin, centered, cursor, size| shares(size, |w, h| corner(place, mon, work, margin, centered, cursor, (w, h)));
        for margin in [0.0, 12.0] {
            for (name, work) in bars {
                for centered in [false, true] {
                    // Левый, верхний, правый, нижний.
                    let want = match (name, centered) {
                        ("снизу", false) => [0.0, 1.0, 1.0, 0.0],
                        ("снизу", true) => [0.5, 1.0, 0.5, 0.0],
                        ("сверху", false) => [0.0, 0.0, 1.0, 1.0],
                        ("сверху", true) => [0.5, 0.0, 0.5, 1.0],
                        ("слева", _) => [0.0, 0.0, 1.0, 1.0],
                        _ => [1.0, 0.0, 0.0, 1.0],
                    };
                    // Обычное меню и меню во весь экран.
                    let most = (work[2] - work[0] - 2.0 * margin, work[3] - work[1] - 2.0 * margin);
                    for size in [(720.0, 624.0), most] {
                        assert_eq!(free(Place::Start, MON, work, margin, centered, (0.0, 0.0), size), want, "{name}, по центру: {centered}, {size:?}");
                        assert_eq!(free(Place::Center, MON, work, margin, centered, (0.0, 0.0), size), [0.5; 4], "{name}, {size:?}");
                    }
                }
            }
        }
        // У указателя: посреди экрана тянутся все края, у границы экрана прижатый закреплён.
        assert_eq!(free(Place::Cursor, MON, MON, 0.0, true, (960.0, 540.0), (720.0, 624.0)), [0.5; 4]);
        assert_eq!(free(Place::Cursor, MON, MON, 0.0, true, (5.0, 1075.0), (720.0, 624.0)), [0.0, 1.0, 1.0, 0.0]);
    }

    #[test]
    fn menu_shrinks_down_to_icons() {
        let mut l = two_icons(560.0, 378.0, 6.0);
        let at = |_: f32, h: f32| (0.0, 1047.0 - h);
        resize(&mut l, (560.0, 9000.0), (1920.0, 1047.0), at);
        assert_eq!((l.settings.height, l.pages[0].items[1].y + 80.0), (1047.0, 1047.0));
        resize(&mut l, (560.0, 0.0), (1920.0, 1047.0), at);
        assert_eq!((l.settings.height, l.pages[0].items[0].y), (372.0, 0.0));
    }

    #[test]
    fn lost_icons_come_back() {
        // Раскладка, испорченная прежней сборкой: меню 1047, нижний ряд на 1203–1283.
        for y in [911.0, 9000.0, -700.0] {
            let mut l = two_icons(563.0, 1047.0, y);
            sanitize(&mut l);
            assert!(inside(&l));
            let i = &l.pages[0].items;
            assert_eq!((i[1].y - i[0].y, i[1].x - i[0].x, i[0].w), (292.0, 480.0, 80.0));
        }
        let mut l = two_icons(563.0, 1047.0, 911.0);
        sanitize(&mut l);
        assert_eq!(l.pages[0].items[0].y, 675.0);
        // Меню меньше ярлыков — становится больше, ярлыки те же.
        let mut l = two_icons(300.0, 250.0, 0.0);
        sanitize(&mut l);
        assert_eq!((l.settings.width, l.settings.height, l.pages[0].items[1].w), (560.0, 372.0, 80.0));
    }

    #[test]
    fn small_screen_is_temporary() {
        let mut l = two_icons(560.0, 1000.0, 600.0);
        let full = Geometry::of(&l);
        fit_screen(&mut l, 1280.0, 687.0);
        assert!(inside(&l));
        assert_eq!(l.pages[0].items[0].w, 80.0);
        fit_screen(&mut l, 400.0, 300.0);
        assert!(inside(&l));
        assert!(Geometry::of(&l) != full);
        full.apply(&mut l);
        assert!(Geometry::of(&l) == full);
    }

    #[test]
    fn close_rule_roundtrips() {
        let mut it = Item::new(Kind::Text, 0.0, 0.0, 10.0, 10.0);
        it.close = Some(false);
        let s = toml::to_string(&it).unwrap();
        let back: Item = toml::from_str(&s).unwrap();
        assert_eq!(back.close, Some(false));
        let plain: Item = toml::from_str(&toml::to_string(&Item::default()).unwrap()).unwrap();
        assert_eq!(plain.close, None);
    }

    #[test]
    fn default_layout_roundtrips() {
        let l = Layout::default();
        let text = toml::to_string_pretty(&l).unwrap();
        let back: Layout = toml::from_str(&text).unwrap();
        assert_eq!(back.pages[0].items.len(), l.pages[0].items.len());
        assert!(back.pages[0].items.iter().all(|i| !matches!(i.kind, Kind::Search)), "поиска по умолчанию нет");
    }

    #[test]
    fn old_layout_loses_margin() {
        let dir = std::env::temp_dir().join(format!("bs-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(layout_path(&dir), "[settings]\nmargin = 12.0\n").unwrap();
        let (l, err) = load(&dir);
        assert!(err.is_none());
        assert_eq!((l.settings.margin, l.version), (0.0, VERSION));
        // Новый файл с версией свой отступ сохраняет.
        std::fs::write(layout_path(&dir), "version = 1\n[settings]\nmargin = 8.0\n").unwrap();
        assert_eq!(load(&dir).0.settings.margin, 8.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#fff"), Some([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(parse_color("#00000080").map(|c| (c[3] * 255.0).round()), Some(128.0));
        assert_eq!(parse_color("nope"), None);
    }

    #[test]
    fn env() {
        unsafe { std::env::set_var("BS_TEST", "X") };
        assert_eq!(expand_env("a%BS_TEST%b%NOPE_ZZ%"), "aXb%NOPE_ZZ%");
    }
}

/// Файл, сохранённый из настроек: только страницы (раскладка) или всё вместе с настройками и цветами.
#[derive(Serialize, Deserialize, Default)]
pub struct Backup {
    #[serde(default)]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_colors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_colors: Vec<String>,
    #[serde(default)]
    pub pages: Vec<Page>,
}

pub fn backup_text(l: &Layout, st: &State, all: bool) -> String {
    let b = Backup {
        version: l.version,
        settings: all.then(|| l.settings.clone()),
        theme: all.then(|| l.theme.clone()),
        recent_colors: if all { st.recent_colors.clone() } else { Vec::new() },
        saved_colors: if all { st.saved_colors.clone() } else { Vec::new() },
        pages: l.pages.clone(),
    };
    toml::to_string_pretty(&b).unwrap_or_default()
}

/// Файл раскладки или всех настроек (и старый layout.toml целиком — это тоже «всё»).
pub fn parse_backup(text: &str) -> Result<Backup, String> {
    let mut b: Backup = toml::from_str(text).map_err(|e| e.to_string())?;
    if b.settings.is_some() && b.theme.is_none() {
        b.theme = Some(Theme::default());
    }
    if b.settings.is_none() {
        b.theme = None;
    }
    Ok(b)
}
