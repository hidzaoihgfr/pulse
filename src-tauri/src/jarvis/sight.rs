//! Voir : l'écran, seulement quand on le demande, et les pages scannées.
//!
//! Une image prise ici ne quitte pas la mémoire : elle n'est jamais écrite sur le disque, et disparaît dès la réponse.
use crate::error::{AppError, AppResult};

/// Image en BGRA, ligne par ligne, du haut vers le bas.
#[derive(Clone, Default)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub px: Vec<u8>,
}

/// Rectangle de l'écran, en pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Au-delà, l'IA locale met trop longtemps à regarder ; le texte, lui, est lu à part sur l'image entière.
const LONGEST: u32 = 1288;

impl Image {
    /// Réduite pour l'IA, en faisant la moyenne des pixels, puis enregistrée en PNG.
    pub fn small_png(&self) -> AppResult<Vec<u8>> {
        let scale = (self.width.max(self.height) as f32 / LONGEST as f32).max(1.0);
        let (w, h) = (((self.width as f32 / scale) as u32).max(1), ((self.height as f32 / scale) as u32).max(1));
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            let (y0, y1) = span(y, h, self.height);
            for x in 0..w {
                let (x0, x1) = span(x, w, self.width);
                let mut sum = [0u32; 3];
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let i = ((sy * self.width + sx) * 4) as usize;
                        sum[0] += self.px[i + 2] as u32;
                        sum[1] += self.px[i + 1] as u32;
                        sum[2] += self.px[i] as u32;
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)).max(1);
                rgb.extend(sum.map(|s| (s / n) as u8));
            }
        }
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Fast);
        e.write_header().and_then(|mut w| w.write_image_data(&rgb)).map_err(|e| AppError::msg(e.to_string()))?;
        Ok(out)
    }

    /// Tout d'une seule couleur : une vidéo protégée, par exemple, ne se laisse pas regarder.
    pub fn is_blank(&self) -> bool {
        let first = self.px.get(..3);
        self.px.chunks_exact(4).step_by(97).all(|p| Some(&p[..3]) == first)
    }
}

fn span(i: u32, n: u32, full: u32) -> (u32, u32) {
    let a = (i as u64 * full as u64 / n as u64) as u32;
    let b = ((i as u64 + 1) * full as u64 / n as u64) as u32;
    (a, b.max(a + 1).min(full))
}

/// Largeur de la lueur autour de ce que Jarvis regarde.
const GLOW: f32 = 18.0;

/// Liseré de lumière autour de ce que Jarvis regarde : une ligne blanche, une lueur vers l'extérieur, et une ombre
/// fine vers l'intérieur, sans quoi il disparaîtrait sur une fenêtre blanche. `at` : la fenêtre, dans cette image.
/// BGRA prémultiplié.
fn rim(width: i32, height: i32, at: Area, unit: f32) -> Vec<u8> {
    let whole = at.x == 0 && at.y == 0 && at.width == width && at.height == height;
    let (radius, line, glow, shade) = (if whole { 0.0 } else { 9.0 * unit }, 2.2 * unit, GLOW * unit, 13.0 * unit);
    let (w, h) = (at.width as f32 / 2.0, at.height as f32 / 2.0);
    let (mx, my) = (at.x as f32 + w, at.y as f32 + h);
    let mut px = vec![0u8; (width * height * 4) as usize];
    // Le milieu n'est pas touché : inutile de le parcourir.
    let deep = (line + shade + radius).ceil() as i32;
    let free = (at.x + deep..at.x + at.width - deep, at.y + deep..at.y + at.height - deep);
    for y in 0..height {
        let mut x = 0;
        while x < width {
            if free.1.contains(&y) && free.0.contains(&x) {
                x = free.0.end;
                continue;
            }
            // Distance au bord d'un rectangle aux coins arrondis, positive à l'intérieur.
            let (qx, qy) = ((x as f32 + 0.5 - mx).abs() - w + radius, (y as f32 + 0.5 - my).abs() - h + radius);
            let d = radius - (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() - qx.max(qy).min(0.0);
            let fade = |k: f32| (1.0 - k.clamp(0.0, 1.0)).powi(2);
            // Part de blanc de la ligne, adoucie d'un pixel de chaque côté.
            let on = (d + 0.5).clamp(0.0, 1.0) * (line - d + 0.5).clamp(0.0, 1.0);
            let (white, black) = if d < 0.0 { (0.5 * fade(-d / glow), 0.0) } else { (0.0, 0.42 * fade((d - line) / shade)) };
            let white = on * 0.98 + (1.0 - on) * white;
            let alpha = white + (1.0 - on) * black;
            let i = ((y * width + x) * 4) as usize;
            let v = (white * 255.0).round() as u8;
            px[i..i + 4].copy_from_slice(&[v, v, v, (alpha * 255.0).round() as u8]);
            x += 1;
        }
    }
    px
}

#[cfg(windows)]
pub use imp::*;

#[cfg(windows)]
mod imp {
    use super::{rim, Area, Image, GLOW};
    use crate::error::{AppError, AppResult};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::core::{w, Interface, HSTRING};
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataReader, DataWriter, IRandomAccessStream, InMemoryRandomAccessStream};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    fn say(e: windows::core::Error) -> AppError {
        AppError::msg(e.message().trim().to_string())
    }

    fn clip(r: RECT, m: RECT) -> Area {
        let (x, y) = (r.left.max(m.left), r.top.max(m.top));
        Area { x, y, width: r.right.min(m.right) - x, height: r.bottom.min(m.bottom) - y }
    }

    /// Partie visible d'une fenêtre, et l'écran où elle se trouve.
    pub fn areas(hwnd: isize) -> Option<(Area, Area)> {
        let h = HWND(hwnd as *mut _);
        unsafe {
            let mut r = RECT::default();
            if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
                GetWindowRect(h, &mut r).ok()?;
            }
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).ok().ok()?;
            let m = info.rcMonitor;
            Some((clip(r, m), clip(m, m)))
        }
    }

    /// Écran où se trouve la souris.
    pub fn screen() -> Option<Area> {
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY), &mut info).ok().ok()?;
            Some(clip(info.rcMonitor, info.rcMonitor))
        }
    }

    /// Cache une fenêtre de Pulse aux captures, le temps d'un regard, sans la faire disparaître de l'écran.
    pub struct Unseen(Option<HWND>);

    impl Unseen {
        pub fn new(hwnd: isize) -> Self {
            let h = HWND(hwnd as *mut _);
            unsafe {
                let ok = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE).is_ok();
                if ok {
                    // Windows l'applique à l'image suivante.
                    let _ = DwmFlush();
                    let _ = DwmFlush();
                }
                Unseen(ok.then_some(h))
            }
        }
        pub fn worked(&self) -> bool {
            self.0.is_some()
        }
    }

    impl Drop for Unseen {
        fn drop(&mut self) {
            if let Some(h) = self.0 {
                unsafe {
                    let _ = SetWindowDisplayAffinity(h, WDA_NONE);
                }
            }
        }
    }

    /// Regarde une partie de l'écran. Rien n'est écrit sur le disque.
    pub fn grab(a: Area) -> AppResult<Image> {
        if a.width < 8 || a.height < 8 {
            return Err(AppError::msg("Il n'y a rien à regarder."));
        }
        let mut px = vec![0u8; (a.width * a.height * 4) as usize];
        let ok = unsafe {
            let dc = GetDC(None);
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, a.width, a.height);
            let old = SelectObject(mem, bmp);
            let copied = BitBlt(mem, 0, 0, a.width, a.height, dc, a.x, a.y, SRCCOPY | CAPTUREBLT).is_ok();
            SelectObject(mem, old);
            let mut info = header(a.width, a.height);
            let rows = GetDIBits(mem, bmp, 0, a.height as u32, Some(px.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem);
            ReleaseDC(None, dc);
            copied && rows == a.height
        };
        if !ok {
            return Err(AppError::msg("Windows ne me laisse pas regarder l'écran."));
        }
        Ok(Image { width: a.width as u32, height: a.height as u32, px })
    }

    fn header(width: i32, height: i32) -> BITMAPINFO {
        BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: width, biHeight: -height, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        }
    }

    // ---------------- Liseré ----------------

    /// Liseré autour de ce qui est regardé. Il reste tant qu'il n'est pas lâché, puis s'efface en douceur.
    pub struct Rim(Arc<AtomicBool>);

    impl Rim {
        /// `screen` : l'écran, que la lueur ne dépasse pas.
        pub fn show(a: Area, screen: Area) -> Rim {
            let done = Arc::new(AtomicBool::new(false));
            let over = done.clone();
            let _ = std::thread::Builder::new().name("pulse-lisere".into()).spawn(move || unsafe {
                if let Err(e) = glow(a, screen, &over) {
                    log::warn!("liseré : {e}");
                }
            });
            Rim(done)
        }
    }

    impl Drop for Rim {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        DefWindowProcW(h, m, w, l)
    }

    /// Une fenêtre transparente aux clics, posée par-dessus : elle n'est là que pour être vue.
    unsafe fn glow(seen: Area, screen: Area, over: &AtomicBool) -> windows::core::Result<()> {
        const LEAST: Duration = Duration::from_millis(1100);
        const MOST: Duration = Duration::from_secs(90);
        let unit = (GetDpiForSystemOr96() as f32 / 96.0).max(1.0);
        let around = (GLOW * unit).ceil() as i32;
        let a = clip(
            RECT { left: seen.x - around, top: seen.y - around, right: seen.x + seen.width + around, bottom: seen.y + seen.height + around },
            RECT { left: screen.x, top: screen.y, right: screen.x + screen.width, bottom: screen.y + screen.height },
        );
        let class = w!("PulseLisere");
        let module = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: class, ..Default::default() });
        let h = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, w!(""), WS_POPUP, a.x, a.y, a.width, a.height, None, None, module, None)?;
        let dc = GetDC(None);
        let mem = CreateCompatibleDC(dc);
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(mem, &header(a.width, a.height), DIB_RGB_COLORS, &mut bits, None, 0)?;
        let px = rim(a.width, a.height, Area { x: seen.x - a.x, y: seen.y - a.y, ..seen }, unit);
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
        drop(px);
        let old = SelectObject(mem, bmp);
        let (at, size, zero) = (POINT { x: a.x, y: a.y }, SIZE { cx: a.width, cy: a.height }, POINT::default());
        let paint = |alpha: f32| {
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let _ = UpdateLayeredWindow(h, dc, Some(&at), Some(&size), mem, Some(&zero), COLORREF(0), Some(&blend), ULW_ALPHA);
        };
        paint(0.0);
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let start = Instant::now();
        let mut leaving: Option<Instant> = None;
        loop {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            let t = start.elapsed();
            if leaving.is_none() && ((over.load(Ordering::Relaxed) && t > LEAST) || t > MOST) {
                leaving = Some(Instant::now());
            }
            match leaving {
                None if t.as_millis() < 260 => paint(ease(t.as_secs_f32() / 0.26)),
                None => {
                    paint(1.0);
                    // Plus rien ne bouge : inutile de redessiner soixante fois par seconde.
                    std::thread::sleep(Duration::from_millis(60));
                    continue;
                }
                Some(l) => {
                    let k = l.elapsed().as_secs_f32() / 0.42;
                    if k >= 1.0 {
                        break;
                    }
                    paint(1.0 - ease(k));
                }
            }
            let _ = DwmFlush();
        }
        let _ = DestroyWindow(h);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, dc);
        Ok(())
    }

    fn ease(k: f32) -> f32 {
        1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(3)
    }

    #[allow(non_snake_case)]
    unsafe fn GetDpiForSystemOr96() -> i32 {
        let dc = GetDC(None);
        let d = GetDeviceCaps(dc, LOGPIXELSX);
        ReleaseDC(None, dc);
        if d > 0 { d } else { 96 }
    }

    // ---------------- Lire du texte dans une image ----------------

    /// Reconnaissance de texte de Windows, en français si possible, sinon dans la langue du PC.
    fn engine() -> AppResult<OcrEngine> {
        let french = || {
            let l = Language::CreateLanguage(&HSTRING::from("fr-FR"))?;
            if OcrEngine::IsLanguageSupported(&l)? { OcrEngine::TryCreateFromLanguage(&l) } else { OcrEngine::TryCreateFromUserProfileLanguages() }
        };
        let first = || OcrEngine::TryCreateFromLanguage(&OcrEngine::AvailableRecognizerLanguages()?.GetAt(0)?);
        french().or_else(|_| first()).map_err(|_| AppError::msg("La lecture d'images n'est pas installée dans Windows."))
    }

    fn lines(bmp: &SoftwareBitmap) -> AppResult<Vec<String>> {
        let e = engine()?;
        (|| {
            let r = e.RecognizeAsync(bmp)?.get()?;
            let mut out = vec![];
            for l in r.Lines()? {
                out.push(l.Text()?.to_string_lossy());
            }
            Ok(out)
        })()
        .map_err(say)
    }

    pub fn read_image(i: &Image) -> AppResult<Vec<String>> {
        let bmp = (|| {
            let writer = DataWriter::new()?;
            writer.WriteBytes(&i.px)?;
            SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, i.width as i32, i.height as i32, BitmapAlphaMode::Ignore)
        })()
        .map_err(say)?;
        lines(&bmp)
    }

    fn stream(bytes: &[u8]) -> windows::core::Result<IRandomAccessStream> {
        let s = InMemoryRandomAccessStream::new()?;
        let w = DataWriter::CreateDataWriter(&s.GetOutputStreamAt(0)?)?;
        w.WriteBytes(bytes)?;
        w.StoreAsync()?.get()?;
        w.FlushAsync()?.get()?;
        s.cast()
    }

    fn decode(s: &IRandomAccessStream) -> windows::core::Result<SoftwareBitmap> {
        BitmapDecoder::CreateAsync(s)?.get()?.GetSoftwareBitmapConvertedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied)?.get()
    }

    /// Texte de certaines pages d'un PDF scanné (la première porte le numéro 0). `each` reçoit chaque page lue.
    pub fn read_pdf_pages(bytes: &[u8], wanted: Option<&[usize]>, most: usize, mut each: impl FnMut(usize, String)) -> AppResult<usize> {
        const WIDTH: u32 = 1900;
        let (doc, count) = (|| {
            let d = PdfDocument::LoadFromStreamAsync(&stream(bytes)?)?.get()?;
            let n = d.PageCount()? as usize;
            Ok((d, n))
        })()
        .map_err(say)?;
        let all: Vec<usize> = (0..count).collect();
        for &i in wanted.unwrap_or(&all).iter().filter(|i| **i < count).take(most) {
            let bmp = (|| {
                let out = InMemoryRandomAccessStream::new()?;
                let o = PdfPageRenderOptions::new()?;
                o.SetDestinationWidth(WIDTH)?;
                doc.GetPage(i as u32)?.RenderWithOptionsToStreamAsync(&out, &o)?.get()?;
                decode(&out.cast()?)
            })()
            .map_err(say)?;
            each(i, lines(&bmp)?.join("\n"));
        }
        Ok(count)
    }

    /// Photo ou capture enregistrée par l'utilisateur.
    pub fn open_image(bytes: &[u8]) -> AppResult<Image> {
        (|| {
            let bmp = decode(&stream(bytes)?)?;
            let (width, height) = (bmp.PixelWidth()? as u32, bmp.PixelHeight()? as u32);
            let buf = windows::Storage::Streams::Buffer::Create(width * height * 4)?;
            bmp.CopyToBuffer(&buf)?;
            let mut px = vec![0u8; buf.Length()? as usize];
            DataReader::FromBuffer(&buf)?.ReadBytes(&mut px)?;
            Ok(Image { width, height, px })
        })()
        .map_err(say)
    }
}

#[cfg(not(windows))]
pub use stub::*;

#[cfg(not(windows))]
mod stub {
    use super::{Area, Image};
    use crate::error::{AppError, AppResult};
    const ONLY: &str = "Disponible uniquement sous Windows.";

    pub struct Unseen;
    impl Unseen {
        pub fn new(_: isize) -> Self {
            Unseen
        }
        pub fn worked(&self) -> bool {
            true
        }
    }
    pub struct Rim;
    impl Rim {
        pub fn show(_: Area, _: Area) -> Rim {
            Rim
        }
    }
    pub fn areas(_: isize) -> Option<(Area, Area)> {
        None
    }
    pub fn screen() -> Option<Area> {
        None
    }
    pub fn grab(_: Area) -> AppResult<Image> {
        Err(AppError::msg(ONLY))
    }
    pub fn read_image(_: &Image) -> AppResult<Vec<String>> {
        Err(AppError::msg(ONLY))
    }
    pub fn read_pdf_pages(_: &[u8], _: Option<&[usize]>, _: usize, _: impl FnMut(usize, String)) -> AppResult<usize> {
        Err(AppError::msg(ONLY))
    }
    pub fn open_image(_: &[u8]) -> AppResult<Image> {
        Err(AppError::msg(ONLY))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_without_losing_the_picture() {
        // Moitié gauche rouge, moitié droite bleue.
        let (w, h) = (2576u32, 100u32);
        let px = (0..w * h).flat_map(|i| if i % w < w / 2 { [0, 0, 255, 255] } else { [255, 0, 0, 255] }).collect();
        let i = Image { width: w, height: h, px };
        assert!(!i.is_blank());
        let png = i.small_png().unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut out = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut out).unwrap();
        assert_eq!((info.width, info.height), (1288, 50));
        assert_eq!((&out[..3], &out[(1288 - 1) * 3..1288 * 3]), (&[255, 0, 0][..], &[0, 0, 255][..]));
        // Une petite image reste telle quelle.
        let s = Image { width: 20, height: 10, px: vec![9; 800] };
        assert!(s.is_blank() && s.small_png().is_ok());
    }

    #[test]
    fn draws_a_rim_of_light() {
        let (w, h) = (440, 340);
        let px = rim(w, h, Area { x: 20, y: 20, width: 400, height: 300 }, 1.0);
        let at = |x: i32, y: i32| (px[((y * w + x) * 4) as usize], px[((y * w + x) * 4 + 3) as usize]);
        if let Ok(f) = std::env::var("PULSE_TEST_RIM") {
            std::fs::write(f, &px).unwrap();
        }
        assert!(at(200, 20).0 > 230 && at(20, 150).0 > 230 && at(419, 150).0 > 230, "ligne nette");
        assert!(at(200, 15).0 > at(200, 6).0 && at(200, 6).0 > 5, "lueur vers l'extérieur");
        assert!(at(200, 25).1 > 40 && at(200, 25).0 < at(200, 25).1 / 2, "ombre vers l'intérieur, pour une fenêtre blanche");
        assert_eq!(at(200, 170), (0, 0), "le milieu reste libre");
        // Tout l'écran : pas de coin arrondi, ni de lueur au-delà.
        let px = rim(300, 200, Area { x: 0, y: 0, width: 300, height: 200 }, 1.0);
        assert!(px[0] > 230 && px[(100 * 300 + 299) * 4] > 230);
    }

    /// Sur un vrai bureau : le liseré se voit, puis disparaît sans laisser de trace.
    #[cfg(windows)]
    #[test]
    fn looks_at_the_screen() {
        use std::time::{Duration, Instant};
        let Some(all) = screen() else { return };
        let area = Area { x: all.x + 40, y: all.y + 40, width: 700, height: 420 };
        let t = Instant::now();
        let before = grab(area).unwrap();
        println!("regard : {:?} pour {}x{}, écran {all:?}", t.elapsed(), before.width, before.height);
        let light = |i: &Image| (60..640).map(|x| i.px[x * 4] as u32).sum::<u32>() / 580;
        let rim = Rim::show(area, all);
        std::thread::sleep(Duration::from_millis(700));
        let during = grab(area).unwrap();
        drop(rim);
        std::thread::sleep(Duration::from_millis(1800));
        let after = grab(area).unwrap();
        println!("bord : {} puis {} puis {}", light(&before), light(&during), light(&after));
        assert!(light(&during) > 220, "le liseré se voit");
        assert!(light(&after).abs_diff(light(&before)) < 12, "et disparaît");
    }
}
