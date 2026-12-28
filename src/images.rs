//! Картинки на ярлыках: почти любой формат.
//!
//! Порядок: значок из exe/dll/ico (`файл,номер`) → SVG (resvg) → декодер Windows WIC
//! (PNG, JPEG, GIF, BMP, TIFF, ICO, JPEG XR, DDS, а с расширениями из Microsoft Store ещё WebP,
//! HEIC/HEIF, AVIF, JPEG XL и RAW камер) → встроенный запасной декодер (WebP, TGA, QOI, PNM,
//! HDR, DDS, Farbfeld) → значок файла от оболочки (ярлыки .lnk, .url и всё остальное).

use crate::config::Fit;
use crate::gfx::Bgra;
use crate::shell;
use std::path::Path;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};

/// Готовит картинку под коробку `bw`×`bh` пикселей.
pub fn load(spec: &str, base: &Path, bw: u32, bh: u32, fit: Fit) -> Option<Bgra> {
    let spec = crate::config::expand_env(spec.trim());
    let (file, index) = split_index(&spec);
    let path = {
        let p = Path::new(file);
        if p.is_absolute() { p.to_path_buf() } else { base.join(p) }
    };
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let side = bw.max(bh).max(1);
    if index.is_some() || matches!(ext.as_str(), "exe" | "dll" | "icl" | "cpl" | "mun" | "scr" | "ocx") {
        if let Some(img) = shell::extract_icon(&path, index.unwrap_or(0), side) {
            return Some(img);
        }
    }
    if matches!(ext.as_str(), "svg" | "svgz") {
        return svg(&path, bw, bh, fit);
    }
    if matches!(ext.as_str(), "lnk" | "url" | "appref-ms") || path.is_dir() {
        return shell::parse_item(&path.to_string_lossy()).and_then(|i| shell::item_icon(&i, side));
    }
    let bytes = std::fs::read(&path).ok();
    if let Some(bytes) = &bytes {
        if let Some(img) = wic(bytes, bw, bh, fit) {
            return Some(img);
        }
        if let Some(img) = fallback(bytes, bw, bh, fit) {
            return Some(img);
        }
    }
    // Формат не распознан — хотя бы значок файла.
    shell::parse_item(&path.to_string_lossy()).and_then(|i| shell::item_icon(&i, side))
}

/// `C:\x.dll,12` → (`C:\x.dll`, Some(12)); отрицательный номер — идентификатор ресурса.
fn split_index(s: &str) -> (&str, Option<i32>) {
    if let Some((file, num)) = s.rsplit_once(',') {
        if let Ok(n) = num.trim().parse::<i32>() {
            return (file.trim(), Some(n));
        }
    }
    (s, None)
}

/// Размер, под который готовить картинку `sw`×`sh` для коробки `bw`×`bh`.
fn target(sw: u32, sh: u32, bw: u32, bh: u32, fit: Fit) -> (u32, u32) {
    let (kx, ky) = (bw as f32 / sw as f32, bh as f32 / sh as f32);
    let (kx, ky) = match fit {
        Fit::Contain => (kx.min(ky), kx.min(ky)),
        Fit::Cover => (kx.max(ky), kx.max(ky)),
        Fit::Stretch => (kx, ky),
    };
    (((sw as f32 * kx).round() as u32).clamp(1, 4096), ((sh as f32 * ky).round() as u32).clamp(1, 4096))
}

fn wic(bytes: &[u8], bw: u32, bh: u32, fit: Fit) -> Option<Bgra> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        // В ICO несколько размеров: берём ближайший не меньше нужного, иначе самый большой.
        let want = bw.max(bh);
        let count = decoder.GetFrameCount().unwrap_or(1).clamp(1, 64);
        let mut best: Option<(IWICBitmapFrameDecode, u32)> = None;
        for i in 0..count {
            let Ok(frame) = decoder.GetFrame(i) else { continue };
            let (mut w, mut h) = (0u32, 0u32);
            if frame.GetSize(&mut w, &mut h).is_err() {
                continue;
            }
            let side = w.max(h);
            let better = match &best {
                None => true,
                Some((_, b)) if *b >= want => side >= want && side < *b,
                Some((_, b)) => side > *b,
            };
            if better {
                best = Some((frame, side));
            }
            if decoder.GetContainerFormat().ok() != Some(GUID_ContainerFormatIco) {
                break;
            }
        }
        let (frame, _) = best?;
        let (mut sw, mut sh) = (0u32, 0u32);
        frame.GetSize(&mut sw, &mut sh).ok()?;
        if sw == 0 || sh == 0 {
            return None;
        }
        let pre = wic.CreateFormatConverter().ok()?;
        pre.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        let (tw, th) = target(sw, sh, bw, bh, fit);
        let source: IWICBitmapSource = if (tw, th) == (sw, sh) {
            pre.into()
        } else {
            let scaler = wic.CreateBitmapScaler().ok()?;
            let mode = if tw < sw { WICBitmapInterpolationModeFant } else { WICBitmapInterpolationModeHighQualityCubic };
            scaler.Initialize(&pre, tw, th, mode).ok()?;
            scaler.into()
        };
        let mut px = vec![0u8; (tw * th * 4) as usize];
        source.CopyPixels(std::ptr::null(), tw * 4, &mut px).ok()?;
        Some(Bgra { w: tw, h: th, px })
    }
}

fn fallback(bytes: &[u8], bw: u32, bh: u32, fit: Fit) -> Option<Bgra> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (sw, sh) = img.dimensions();
    if sw == 0 || sh == 0 {
        return None;
    }
    let (tw, th) = target(sw, sh, bw, bh, fit);
    let img = if (tw, th) == (sw, sh) { img } else { image::imageops::resize(&img, tw, th, image::imageops::FilterType::Lanczos3) };
    Some(Bgra { w: tw, h: th, px: rgba_to_pbgra(img.into_raw()) })
}

fn svg(path: &Path, bw: u32, bh: u32, fit: Fit) -> Option<Bgra> {
    use resvg::{tiny_skia, usvg};
    let data = std::fs::read(path).ok()?;
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let (sw, sh) = (size.width().max(1.0), size.height().max(1.0));
    let (tw, th) = target(sw.round() as u32, sh.round() as u32, bw, bh, fit);
    let mut pixmap = tiny_skia::Pixmap::new(tw, th)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(tw as f32 / sw, th as f32 / sh), &mut pixmap.as_mut());
    // tiny-skia хранит RGBA уже с премультипликацией — меняем только порядок каналов.
    let mut px = pixmap.take();
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    Some(Bgra { w: tw, h: th, px })
}

/// RGBA без премультипликации → BGRA с премультипликацией.
pub fn rgba_to_pbgra(mut px: Vec<u8>) -> Vec<u8> {
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        let (r, g, b) = (p[0] as u32 * a / 255, p[1] as u32 * a / 255, p[2] as u32 * a / 255);
        p[0] = b as u8;
        p[1] = g as u8;
        p[2] = r as u8;
    }
    px
}

/// Расширения для окна выбора картинки.
pub const FILTER: &str = "*.png;*.jpg;*.jpeg;*.jpe;*.jfif;*.gif;*.bmp;*.dib;*.tif;*.tiff;*.ico;*.cur;*.svg;*.svgz;*.webp;*.heic;*.heif;*.avif;*.jxl;*.jxr;*.wdp;*.hdp;*.dds;*.tga;*.qoi;*.pnm;*.pbm;*.pgm;*.ppm;*.hdr;*.ff;*.exe;*.dll;*.icl;*.cpl;*.lnk;*.url;*.dng;*.cr2;*.nef;*.arw";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_split() {
        assert_eq!(split_index(r"C:\a.dll,12"), (r"C:\a.dll", Some(12)));
        assert_eq!(split_index(r"C:\a,b.png"), (r"C:\a,b.png", None));
        assert_eq!(split_index("x.dll, -3"), ("x.dll", Some(-3)));
    }

    #[test]
    fn fit_sizes() {
        assert_eq!(target(200, 100, 50, 50, Fit::Contain), (50, 25));
        assert_eq!(target(200, 100, 50, 50, Fit::Cover), (100, 50));
        assert_eq!(target(200, 100, 50, 40, Fit::Stretch), (50, 40));
    }

    #[test]
    fn premultiply() {
        assert_eq!(rgba_to_pbgra(vec![255, 0, 0, 128]), vec![0, 0, 128, 128]);
    }
}
