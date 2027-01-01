//! Рисование: Direct2D (видеокарта, если есть) и DirectWrite прямо в окно меню.

use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{BOOL, HSTRING, Result, w};

pub use crate::geom::Rect;

fn d2d(r: &Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.l, top: r.t, right: r.r, bottom: r.b }
}

pub type Color = [f32; 4];

fn col(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }
}

/// Картинка в памяти: BGRA с премультипликацией, строки сверху вниз.
pub struct Bgra {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug)]
pub struct Text {
    pub size: f32,
    pub bold: bool,
    pub color: Color,
    pub h: Align,
    pub v: Align,
    pub wrap: bool,
    /// Не влезло — многоточие и обрезка по рамке. Без этого текст показывается целиком, даже за рамкой.
    pub trim: bool,
}

impl Text {
    pub fn new(size: f32, color: Color) -> Text {
        Text { size, bold: false, color, h: Align::Start, v: Align::Center, wrap: false, trim: true }
    }
    /// Текст целиком: без многоточия, без уменьшения, слова не рвутся.
    pub fn full(mut self) -> Text {
        self.trim = false;
        self
    }
    pub fn center(mut self) -> Text {
        self.h = Align::Center;
        self
    }
    pub fn h(mut self, a: Align) -> Text {
        self.h = a;
        self
    }
    pub fn v(mut self, a: Align) -> Text {
        self.v = a;
        self
    }
    pub fn wrap(mut self, on: bool) -> Text {
        self.wrap = on;
        self
    }
    pub fn bold(mut self, on: bool) -> Text {
        self.bold = on;
        self
    }
}

type FormatKey = (u32, bool, Align, Align, bool, bool, bool);

/// Фабрики Direct2D и DirectWrite, кэш текстовых форматов.
pub struct Gfx {
    pub factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    font: RefCell<HSTRING>,
    icon_font: HSTRING,
    formats: RefCell<HashMap<FormatKey, IDWriteTextFormat>>,
    /// Форматы для образцов шрифтов в настройках: шрифт → формат.
    samples: RefCell<HashMap<String, Option<IDWriteTextFormat>>>,
    families: RefCell<Option<Vec<String>>>,
    /// Значки ярлыков в памяти: если Windows потеряет цель рисования (сон, смена видеокарты),
    /// меню перерисуется без повторного чтения значков с диска.
    pixels: RefCell<HashMap<String, Option<std::rc::Rc<Bgra>>>>,
}

impl Gfx {
    /// Забыть значки в памяти, чьи ключи начинаются с `prefix`.
    pub fn forget_pixels(&self, prefix: &str) {
        self.pixels.borrow_mut().retain(|k, _| !k.starts_with(prefix));
    }

    pub fn new(font: &str) -> Result<Gfx> {
        unsafe {
            let dwrite = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED)?;
            let icon_font = HSTRING::from(if has_family(&dwrite, "Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" });
            Ok(Gfx {
                factory: D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                dwrite,
                font: RefCell::new(HSTRING::from(font)),
                icon_font,
                formats: RefCell::default(),
                samples: RefCell::default(),
                families: RefCell::default(),
                pixels: RefCell::default(),
            })
        }
    }

    pub fn set_font(&self, font: &str) {
        if *self.font.borrow() != HSTRING::from(font) {
            *self.font.borrow_mut() = HSTRING::from(font);
            self.formats.borrow_mut().clear();
        }
    }

    fn format(&self, t: &Text, icon: bool) -> Option<IDWriteTextFormat> {
        let key = ((t.size * 4.0).round() as u32, t.bold, t.h, t.v, t.wrap, icon, t.trim);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        let f = unsafe {
            let family = if icon { self.icon_font.clone() } else { self.font.borrow().clone() };
            let weight = if t.bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let f = self
                .dwrite
                .CreateTextFormat(&family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, t.size.max(1.0), w!("ru-ru"))
                .ok()?;
            let _ = f.SetTextAlignment(match t.h {
                Align::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = f.SetParagraphAlignment(match t.v {
                Align::Start => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                Align::Center => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                Align::End => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
            });
            let wrapping = match (t.wrap, t.trim) {
                (false, _) => DWRITE_WORD_WRAPPING_NO_WRAP,
                (true, true) => DWRITE_WORD_WRAPPING_WRAP,
                // Длинное слово не рвётся посередине, а выходит за рамку целиком.
                (true, false) => DWRITE_WORD_WRAPPING_WHOLE_WORD,
            };
            let _ = f.SetWordWrapping(wrapping);
            // Не влезло — многоточие в конце.
            if !t.trim {
            } else if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = f.SetTrimming(&trim, &sign);
            }
            f
        };
        self.formats.borrow_mut().insert(key, f.clone());
        Some(f)
    }

    /// Установленные шрифты (имена семейств, по-русски, если у шрифта есть русское имя).
    pub fn families(&self) -> Vec<String> {
        if let Some(f) = self.families.borrow().as_ref() {
            return f.clone();
        }
        let mut out = Vec::new();
        unsafe {
            let mut fonts = None;
            if self.dwrite.GetSystemFontCollection(&mut fonts, false).is_ok() {
                if let Some(fonts) = fonts {
                    for i in 0..fonts.GetFontFamilyCount() {
                        let Ok(fam) = fonts.GetFontFamily(i) else { continue };
                        let Ok(names) = fam.GetFamilyNames() else { continue };
                        let mut idx = 0u32;
                        let mut found = BOOL(0);
                        let mut pick = 0u32;
                        for loc in [w!("ru-ru"), w!("en-us")] {
                            if names.FindLocaleName(loc, &mut idx, &mut found).is_ok() && found.as_bool() {
                                pick = idx;
                                break;
                            }
                        }
                        let Ok(len) = names.GetStringLength(pick) else { continue };
                        let mut buf = vec![0u16; len as usize + 1];
                        if names.GetString(pick, &mut buf).is_ok() {
                            out.push(String::from_utf16_lossy(&buf[..len as usize]));
                        }
                    }
                }
            }
        }
        out.sort_by_key(|a| a.to_lowercase());
        out.dedup();
        *self.families.borrow_mut() = Some(out.clone());
        out
    }

    fn sample_format(&self, family: &str, size: f32) -> Option<IDWriteTextFormat> {
        let key = format!("{family}|{}", (size * 4.0) as u32);
        if let Some(f) = self.samples.borrow().get(&key) {
            return f.clone();
        }
        let f = unsafe {
            self.dwrite
                .CreateTextFormat(&HSTRING::from(family), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("ru-ru"))
                .ok()
        };
        if let Some(f) = &f {
            unsafe {
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
        }
        self.samples.borrow_mut().insert(key, f.clone());
        f
    }

    /// Высота текста, перенесённого по словам в ширину `w`.
    pub fn text_height(&self, s: &str, t: &Text, w: f32) -> f32 {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let t = Text { wrap: true, trim: false, ..*t };
        let Some(f) = self.format(&t, false) else { return t.size * 1.4 };
        unsafe {
            let Ok(layout) = self.dwrite.CreateTextLayout(&wide, &f, w.max(10.0), 10_000.0) else { return t.size * 1.4 };
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_err() {
                return t.size * 1.4;
            }
            m.height.ceil()
        }
    }

    /// Ширина надписи в одну строку.
    pub fn text_width(&self, s: &str, t: &Text) -> f32 {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let t = Text { wrap: false, ..*t };
        let Some(f) = self.format(&t, false) else { return 0.0 };
        unsafe {
            let Ok(layout) = self.dwrite.CreateTextLayout(&wide, &f, 10_000.0, 1_000.0) else { return 0.0 };
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_err() {
                return 0.0;
            }
            m.widthIncludingTrailingWhitespace
        }
    }
}

fn has_family(dwrite: &IDWriteFactory, name: &str) -> bool {
    unsafe {
        let mut fonts = None;
        if dwrite.GetSystemFontCollection(&mut fonts, false).is_err() {
            return false;
        }
        let Some(fonts) = fonts else { return false };
        let (mut index, mut exists) = (0u32, BOOL(0));
        fonts.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists).is_ok() && exists.as_bool()
    }
}

/// Цель рисования — окно меню. Картинки кэшируются на ней (у каждой цели свои).
pub struct Target {
    rt: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
    bitmaps: RefCell<HashMap<String, Option<ID2D1Bitmap>>>,
}

impl Target {
    pub fn new(gfx: &Gfx, hwnd: HWND, w: u32, h: u32, dpi: f32) -> Result<Target> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: dpi,
            dpiY: dpi,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width: w.max(1), height: h.max(1) },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        unsafe {
            let rt = gfx.factory.CreateHwndRenderTarget(&props, &hprops)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&col([1.0; 4]), None)?;
            Ok(Target { rt, brush, bitmaps: RefCell::default() })
        }
    }

    pub fn resize(&self, w: u32, h: u32, dpi: f32) {
        unsafe {
            let _ = self.rt.Resize(&D2D_SIZE_U { width: w.max(1), height: h.max(1) });
            self.rt.SetDpi(dpi, dpi);
        }
    }

    pub fn forget(&self, prefix: &str) {
        self.bitmaps.borrow_mut().retain(|k, _| !k.starts_with(prefix));
    }

    /// Рисует кадр. `false` — цель потеряна (сменилась видеокарта и т. п.), её надо создать заново.
    pub fn draw(&self, gfx: &Gfx, f: impl FnOnce(&Painter)) -> bool {
        self.draw_at(gfx, (0.0, 0.0), f)
    }

    /// То же, но начало координат — в точке `at`.
    pub fn draw_at(&self, gfx: &Gfx, at: (f32, f32), f: impl FnOnce(&Painter)) -> bool {
        unsafe {
            self.rt.BeginDraw();
            self.rt.SetTransform(&windows_numerics::Matrix3x2::translation(at.0, at.1));
            self.rt.Clear(Some(&col([0.0; 4])));
            f(&Painter { t: self, gfx });
            match self.rt.EndDraw(None, None) {
                Ok(()) => true,
                Err(e) => e.code() != D2DERR_RECREATE_TARGET,
            }
        }
    }
}

pub struct Painter<'a> {
    t: &'a Target,
    gfx: &'a Gfx,
}

impl Painter<'_> {
    fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.t.brush.SetColor(&col(c)) };
        &self.t.brush
    }

    pub fn fill(&self, r: Rect, c: Color) {
        if c[3] <= 0.0 {
            return;
        }
        unsafe { self.t.rt.FillRectangle(&d2d(&r), self.brush(c)) };
    }

    /// Прямоугольник со скруглёнными углами (`radius` 0 — обычный).
    pub fn fill_round(&self, r: Rect, radius: f32, c: Color) {
        if radius <= 0.0 {
            return self.fill(r, c);
        }
        if c[3] <= 0.0 {
            return;
        }
        let rad = radius.min(r.w() / 2.0).min(r.h() / 2.0);
        let rr = D2D1_ROUNDED_RECT { rect: d2d(&r), radiusX: rad, radiusY: rad };
        unsafe { self.t.rt.FillRoundedRectangle(&rr, self.brush(c)) };
    }

    pub fn stroke_round(&self, r: Rect, radius: f32, c: Color, w: f32) {
        if radius <= 0.0 {
            return self.stroke(r, c, w);
        }
        let r = r.inset(w / 2.0);
        let rad = radius.min(r.w() / 2.0).min(r.h() / 2.0);
        let rr = D2D1_ROUNDED_RECT { rect: d2d(&r), radiusX: rad, radiusY: rad };
        unsafe { self.t.rt.DrawRoundedRectangle(&rr, self.brush(c), w, None) };
    }

    /// Рамка внутри прямоугольника, толщиной `w`.
    pub fn stroke(&self, r: Rect, c: Color, w: f32) {
        let r = r.inset(w / 2.0);
        unsafe { self.t.rt.DrawRectangle(&d2d(&r), self.brush(c), w, None) };
    }

    pub fn dashed(&self, r: Rect, c: Color, w: f32) {
        let r = r.inset(w / 2.0);
        unsafe {
            let props = D2D1_STROKE_STYLE_PROPERTIES { dashStyle: D2D1_DASH_STYLE_DASH, ..Default::default() };
            let Ok(style) = self.gfx.factory.CreateStrokeStyle(&props, None) else { return };
            self.t.rt.DrawRectangle(&d2d(&r), self.brush(c), w, &style);
        }
    }

    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, c: Color, w: f32) {
        use windows_numerics::Vector2;
        unsafe { self.t.rt.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, self.brush(c), w, None) };
    }

    pub fn ellipse(&self, r: Rect, c: Color) {
        use windows_numerics::Vector2;
        let e = D2D1_ELLIPSE { point: Vector2 { X: (r.l + r.r) / 2.0, Y: (r.t + r.b) / 2.0 }, radiusX: r.w() / 2.0, radiusY: r.h() / 2.0 };
        unsafe { self.t.rt.FillEllipse(&e, self.brush(c)) };
    }

    pub fn clip(&self, r: Rect, f: impl FnOnce(&Painter)) {
        unsafe {
            self.t.rt.PushAxisAlignedClip(&d2d(&r), D2D1_ANTIALIAS_MODE_ALIASED);
            f(self);
            self.t.rt.PopAxisAlignedClip();
        }
    }

    pub fn text(&self, s: &str, r: Rect, t: &Text) {
        self.draw_text(s, r, t, false);
    }

    /// Одна строка: влезает — по выравниванию `t`, не влезает — с начала строки,
    /// а всё, что не поместилось в `r`, обрезано (без многоточия).
    pub fn line_text(&self, s: &str, r: Rect, t: &Text) {
        if s.is_empty() || r.w() < 1.0 {
            return;
        }
        let mut t = *t;
        t.wrap = false;
        t.trim = false;
        let w = self.gfx.text_width(s, &t);
        let rr = if w > r.w() {
            t.h = Align::Start;
            Rect { r: r.l + w + 8.0, ..r }
        } else {
            r
        };
        self.clip(r, |p| p.text(s, rr, &t));
    }

    /// Значок из шрифта Segoe Fluent Icons.
    pub fn glyph(&self, g: char, r: Rect, size: f32, c: Color) {
        let mut buf = [0u8; 4];
        let t = Text::new(size, c).center();
        self.draw_text(g.encode_utf8(&mut buf), r, &t, true);
    }

    fn draw_text(&self, s: &str, r: Rect, t: &Text, icon: bool) {
        if s.is_empty() || t.size < 1.0 || r.w() < 1.0 || r.h() < 1.0 {
            return;
        }
        let Some(f) = self.gfx.format(t, icon) else { return };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let opts = if t.trim { D2D1_DRAW_TEXT_OPTIONS_CLIP } else { D2D1_DRAW_TEXT_OPTIONS_NONE };
            self.t.rt.DrawText(&wide, &f, &d2d(&r), self.brush(t.color), opts, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Надпись заданным шрифтом (образец в списке шрифтов).
    pub fn text_in(&self, s: &str, r: Rect, family: &str, size: f32, c: Color) {
        let Some(f) = self.gfx.sample_format(family, size) else { return };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.t.rt.DrawText(&wide, &f, &d2d(&r), self.brush(c), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Картинка из кэша по ключу; нет в кэше — `load` готовит пиксели (один раз, даже если не вышло).
    pub fn image(&self, key: &str, r: Rect, fit: crate::config::Fit, opacity: f32, load: impl FnOnce() -> Option<Bgra>) -> bool {
        let bmp = {
            let mut cache = self.t.bitmaps.borrow_mut();
            if !cache.contains_key(key) {
                let made = if key.starts_with("sh:") || key.starts_with("sys:") {
                    let px = self.gfx.pixels.borrow().get(key).cloned();
                    let px = match px {
                        Some(p) => p,
                        None => {
                            let p = load().map(std::rc::Rc::new);
                            self.gfx.pixels.borrow_mut().insert(key.to_string(), p.clone());
                            p
                        }
                    };
                    px.and_then(|img| self.make_bitmap(&img))
                } else {
                    load().and_then(|img| self.make_bitmap(&img))
                };
                cache.insert(key.to_string(), made);
            }
            cache.get(key).cloned().flatten()
        };
        let Some(bmp) = bmp else { return false };
        unsafe {
            let s = bmp.GetSize();
            if s.width <= 0.0 || s.height <= 0.0 {
                return false;
            }
            use crate::config::Fit;
            let (dest, src) = match fit {
                Fit::Stretch => (r, None),
                Fit::Contain => {
                    let k = (r.w() / s.width).min(r.h() / s.height);
                    let (w, h) = (s.width * k, s.height * k);
                    let (l, t) = ((r.l + (r.w() - w) / 2.0).round(), (r.t + (r.h() - h) / 2.0).round());
                    (Rect::xywh(l, t, w, h), None)
                }
                Fit::Cover => {
                    let k = (r.w() / s.width).max(r.h() / s.height);
                    let (sw, sh) = (r.w() / k, r.h() / k);
                    let (sl, st) = ((s.width - sw) / 2.0, (s.height - sh) / 2.0);
                    (r, Some(D2D_RECT_F { left: sl, top: st, right: sl + sw, bottom: st + sh }))
                }
            };
            self.t.rt.DrawBitmap(&bmp, Some(&d2d(&dest)), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, src.as_ref().map(|s| s as *const _));
        }
        true
    }

    fn make_bitmap(&self, img: &Bgra) -> Option<ID2D1Bitmap> {
        if img.w == 0 || img.h == 0 || img.px.len() < (img.w * img.h * 4) as usize {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe { self.t.rt.CreateBitmap(D2D_SIZE_U { width: img.w, height: img.h }, Some(img.px.as_ptr().cast()), img.w * 4, &props).ok() }
    }

    pub fn gfx(&self) -> &Gfx {
        self.gfx
    }
}
