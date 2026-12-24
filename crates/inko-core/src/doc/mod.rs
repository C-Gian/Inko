//! Documenti: apertura, impaginazione sul foglio e disegno a fasce.
//!
//! Anteprima e stampa passano dallo stesso codice: ciò che si vede è ciò che esce.

pub mod office;
mod pdfium;
mod text;

use image::{imageops::FilterType, metadata::Orientation, DynamicImage, ImageDecoder, ImageReader, RgbImage};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::caps::Media;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "code", content = "detail", rename_all = "kebab-case")]
pub enum DocError {
    Unreadable,
    Damaged,
    Password,
    Unsupported,
    Empty,
    TooBig,
    NeedsOffice,
    Conversion,
    Engine(String),
}

/// Fascia orizzontale di pixel RGB, larga quanto il foglio.
pub struct Band {
    pub y0: u32,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Band {
    pub fn white(y0: u32, width: u32, height: u32) -> Band {
        Band { y0, width, height, rgb: vec![255; width as usize * height as usize * 3] }
    }
    fn darken(&mut self, x: i64, y: i64, coverage: f32) {
        let y = y - self.y0 as i64;
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return;
        }
        let i = (y as usize * self.width as usize + x as usize) * 3;
        let v = (255.0 * (1.0 - coverage.clamp(0.0, 1.0))) as u8;
        for c in &mut self.rgb[i..i + 3] {
            *c = (*c).min(v);
        }
    }
}

/// Dove finisce la pagina sul foglio, in pixel. `turned` = ruotata di 90° in senso orario.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub turned: bool,
    /// Area stampabile: x0, y0, x1, y1. Fuori resta bianco.
    pub clip: [u32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    #[default]
    Fit,
    Fill,
    Actual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Orient {
    #[default]
    Auto,
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub width: u32,
    pub height: u32,
    /// Margini in pixel: alto, destra, basso, sinistra.
    pub margins: [u32; 4],
    pub dpi: f64,
}

impl Sheet {
    pub fn new(m: &Media, borderless: bool, dpi: f64) -> Sheet {
        let px = |v: i32| (v as f64 / 2540.0 * dpi).round() as u32;
        // I margini si arrotondano per eccesso: meglio un pixel bianco in più che uno tagliato.
        let up = |v: i32| (v as f64 / 2540.0 * dpi).ceil() as u32;
        let margins = if borderless && m.borderless { [0; 4] } else { m.margins.map(up) };
        Sheet { width: px(m.width).max(1), height: px(m.height).max(1), margins, dpi }
    }

    pub fn place(&self, page: (f32, f32), fit: Fit, orient: Orient) -> Placement {
        let [t, r, b, l] = self.margins;
        let clip = [l.min(self.width - 1), t.min(self.height - 1), self.width.saturating_sub(r).max(l + 1), self.height.saturating_sub(b).max(t + 1)];
        let (aw, ah) = ((clip[2] - clip[0]) as f64, (clip[3] - clip[1]) as f64);
        let turned = match orient {
            Orient::Auto => (page.0 > page.1 * 1.02) != (self.width > self.height) && (page.0 - page.1).abs() > 0.02 * page.1,
            Orient::Portrait => self.width > self.height,
            Orient::Landscape => self.width <= self.height,
        };
        let k = self.dpi / 72.0;
        let (pw, ph) = (page.0.max(1.0) as f64 * k, page.1.max(1.0) as f64 * k);
        let (pw, ph) = if turned { (ph, pw) } else { (pw, ph) };
        let s = match fit {
            Fit::Fit => (aw / pw).min(ah / ph),
            Fit::Fill => (aw / pw).max(ah / ph),
            Fit::Actual => 1.0,
        };
        let (w, h) = (pw * s, ph * s);
        // La dimensione reale si centra sul foglio, il resto sull'area stampabile.
        let (cx, cy) = if fit == Fit::Actual {
            (self.width as f64 / 2.0, self.height as f64 / 2.0)
        } else {
            (clip[0] as f64 + aw / 2.0, clip[1] as f64 + ah / 2.0)
        };
        Placement { x: cx - w / 2.0, y: cy - h / 2.0, w, h, turned, clip }
    }
}

struct Picture {
    img: RgbImage,
    /// Copia ridotta alle dimensioni di stampa, riusata fascia dopo fascia.
    scaled: Mutex<Option<Arc<RgbImage>>>,
}

enum Source {
    Pdf(pdfium::PdfDoc),
    Picture(Picture),
    Text(text::TextDoc),
}

pub struct Document {
    sources: Vec<Source>,
    /// (sorgente, pagina nella sorgente, dimensioni in punti)
    pages: Vec<(usize, usize, (f32, f32))>,
}

/// Lato massimo utile di una foto: un A4 a 600 punti per pollice.
const MAX_SIDE: u32 = 5000;

pub fn supported(ext: &str) -> bool {
    let e = ext.to_lowercase();
    ["pdf", "jpg", "jpeg", "jfif", "png", "webp", "txt", "text", "log", "md", "csv"].contains(&e.as_str()) || office::EXTENSIONS.contains(&e.as_str())
}

impl Document {
    pub fn open(paths: &[impl AsRef<Path>], password: Option<&str>) -> Result<Document, DocError> {
        let mut d = Document { sources: vec![], pages: vec![] };
        for p in paths {
            d.add(p.as_ref(), password)?;
        }
        if d.pages.is_empty() { Err(DocError::Empty) } else { Ok(d) }
    }

    fn add(&mut self, path: &Path, password: Option<&str>) -> Result<(), DocError> {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let meta = std::fs::metadata(path).map_err(|_| DocError::Unreadable)?;
        if !meta.is_file() {
            return Err(DocError::Unsupported);
        }
        if meta.len() == 0 {
            return Err(DocError::Empty);
        }
        if meta.len() > 1 << 30 {
            return Err(DocError::TooBig);
        }
        if office::EXTENSIONS.contains(&ext.as_str()) {
            return self.push(Source::Pdf(pdfium::PdfDoc::open(office::to_pdf(path)?, None)?));
        }
        let data = std::fs::read(path).map_err(|_| DocError::Unreadable)?;
        // Conta il contenuto, non solo l'estensione: molti file hanno il nome sbagliato.
        let head = &data[..data.len().min(1024)];
        if head.windows(5).any(|w| w == b"%PDF-") {
            return self.push(Source::Pdf(pdfium::PdfDoc::open(data, password)?));
        }
        if image::guess_format(&data).is_ok_and(|f| matches!(f, image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP)) {
            return self.push(Source::Picture(Picture { img: load_image(data)?, scaled: Mutex::new(None) }));
        }
        if ["pdf", "jpg", "jpeg", "jfif", "png", "webp"].contains(&ext.as_str()) {
            return Err(DocError::Damaged);
        }
        if supported(&ext) {
            let t = text::decode(&data);
            if t.trim().is_empty() {
                return Err(DocError::Empty);
            }
            return self.push(Source::Text(text::TextDoc::new(&t)));
        }
        Err(DocError::Unsupported)
    }

    fn push(&mut self, s: Source) -> Result<(), DocError> {
        let n = self.sources.len();
        match &s {
            Source::Pdf(p) => self.pages.extend(p.sizes.iter().enumerate().map(|(i, &z)| (n, i, z))),
            // Una foto a grandezza naturale: 300 punti per pollice.
            Source::Picture(p) => self.pages.push((n, 0, (p.img.width() as f32 * 0.24, p.img.height() as f32 * 0.24))),
            Source::Text(t) => self.pages.extend((0..t.pages.len()).map(|i| (n, i, t.size()))),
        }
        self.sources.push(s);
        Ok(())
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn page_size(&self, i: usize) -> (f32, f32) {
        self.pages[i].2
    }

    /// Solo foto: utile per proporre le impostazioni giuste.
    pub fn is_photo(&self) -> bool {
        self.sources.iter().all(|s| matches!(s, Source::Picture(_)))
    }

    /// Disegna una fascia del foglio con la pagina indicata.
    pub fn render(&self, page: usize, at: &Placement, y0: u32, width: u32, height: u32) -> Result<Band, DocError> {
        let mut band = Band::white(y0, width, height);
        let (s, p, _) = self.pages[page];
        match &self.sources[s] {
            Source::Pdf(d) => d.draw(p, at, &mut band)?,
            Source::Picture(d) => d.draw(at, &mut band),
            Source::Text(d) => d.draw(p, at, &mut band),
        }
        let [x0, cy0, x1, cy1] = at.clip.map(|v| v as usize);
        let row = width as usize * 3;
        for y in 0..height as usize {
            let line = &mut band.rgb[y * row..(y + 1) * row];
            let ay = y + y0 as usize;
            if ay < cy0 || ay >= cy1 {
                line.fill(255);
            } else {
                line[..x0 * 3].fill(255);
                line[(x1 * 3).min(row)..].fill(255);
            }
        }
        Ok(band)
    }
}

fn load_image(data: Vec<u8>) -> Result<RgbImage, DocError> {
    let mut rd = ImageReader::new(std::io::Cursor::new(&data)).with_guessed_format().map_err(|_| DocError::Damaged)?;
    let mut lim = image::Limits::default();
    lim.max_alloc = Some(1 << 30);
    rd.limits(lim);
    let mut dec = rd.into_decoder().map_err(|_| DocError::Damaged)?;
    let orientation = dec.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec).map_err(|e| if matches!(e, image::ImageError::Limits(_)) { DocError::TooBig } else { DocError::Damaged })?;
    if img.width().max(img.height()) > MAX_SIDE {
        img = img.resize(MAX_SIDE, MAX_SIDE, FilterType::Triangle);
    }
    img.apply_orientation(orientation);
    if !img.color().has_alpha() {
        return Ok(img.into_rgb8());
    }
    // La trasparenza sulla carta è bianca.
    let rgba = img.into_rgba8();
    Ok(RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        image::Rgb([r, g, b].map(|c| ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8))
    }))
}

impl Picture {
    fn draw(&self, at: &Placement, band: &mut Band) {
        // Dimensioni finali nel verso dell'immagine.
        let (tw, th) = if at.turned { (at.h, at.w) } else { (at.w, at.h) };
        let (tw, th) = (tw.round().max(1.0) as u32, th.round().max(1.0) as u32);
        let shrink = tw < self.img.width() || th < self.img.height();
        let scaled = shrink.then(|| {
            let mut c = self.scaled.lock().unwrap_or_else(|e| e.into_inner());
            match &*c {
                Some(i) if i.dimensions() == (tw, th) => i.clone(),
                _ => {
                    let i = Arc::new(image::imageops::resize(&self.img, tw, th, FilterType::Triangle));
                    *c = Some(i.clone());
                    i
                }
            }
        });
        let img: &RgbImage = scaled.as_deref().unwrap_or(&self.img);
        let (iw, ih) = (img.width() as f64, img.height() as f64);
        let raw = img.as_raw();
        let (iwu, ihu) = (img.width() as usize, img.height() as usize);
        let x_from = at.x.round().max(0.0) as usize;
        let x_to = ((at.x + at.w).round().max(0.0) as usize).min(band.width as usize);
        for row in 0..band.height as usize {
            let v = ((row + band.y0 as usize) as f64 + 0.5 - at.y) / at.h;
            if !(0.0..1.0).contains(&v) {
                continue;
            }
            for x in x_from..x_to {
                let u = (x as f64 + 0.5 - at.x) / at.w;
                if !(0.0..1.0).contains(&u) {
                    continue;
                }
                let (su, sv) = if at.turned { (v, 1.0 - u) } else { (u, v) };
                let (fx, fy) = ((su * iw - 0.5).clamp(0.0, iw - 1.0), (sv * ih - 0.5).clamp(0.0, ih - 1.0));
                let (x0, y0) = (fx as usize, fy as usize);
                let (dx, dy) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32);
                let (x1, y1) = ((x0 + 1).min(iwu - 1), (y0 + 1).min(ihu - 1));
                let o = (row * band.width as usize + x) * 3;
                for c in 0..3 {
                    let g = |x: usize, y: usize| raw[(y * iwu + x) * 3 + c] as f32;
                    let top = g(x0, y0) * (1.0 - dx) + g(x1, y0) * dx;
                    let bot = g(x0, y1) * (1.0 - dx) + g(x1, y1) * dx;
                    band.rgb[o + c] = (top * (1.0 - dy) + bot * dy + 0.5) as u8;
                }
            }
        }
    }
}

/// Interpreta "1-3, 5, 8-" in numeri di pagina da zero. `None` se la scrittura non è valida.
pub fn parse_pages(s: &str, total: usize) -> Option<Vec<usize>> {
    if s.trim().is_empty() {
        return Some((0..total).collect());
    }
    let mut out = vec![];
    for part in s.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        let num = |t: &str, d: usize| if t.trim().is_empty() { Some(d) } else { t.trim().parse::<usize>().ok() };
        let (a, b) = match part.split_once(['-', '–']) {
            Some((a, b)) => (num(a, 1)?, num(b, total)?),
            None => (num(part, 0)?, num(part, 0)?),
        };
        if a == 0 || a > b || a > total {
            return None;
        }
        out.extend(a - 1..b.min(total));
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a4() -> Media {
        Media { key: "iso_a4_210x297mm".into(), label: "A4".into(), width: 21000, height: 29700, margins: [300, 340, 500, 340], borderless: false }
    }

    #[test]
    fn pagine_scelte() {
        assert_eq!(parse_pages("", 3), Some(vec![0, 1, 2]));
        assert_eq!(parse_pages("1-2, 5", 6), Some(vec![0, 1, 4]));
        assert_eq!(parse_pages("4-", 6), Some(vec![3, 4, 5]));
        assert_eq!(parse_pages("-2", 6), Some(vec![0, 1]));
        for bad in ["0", "7", "3-1", "a", ","] {
            assert_eq!(parse_pages(bad, 6), None, "{bad}");
        }
    }

    #[test]
    fn impaginazione_rispetta_margini_e_proporzioni() {
        let s = Sheet::new(&a4(), false, 300.0);
        assert_eq!((s.width, s.height), (2480, 3508));
        for (page, turned) in [((595.0, 842.0), false), ((842.0, 595.0), true), ((500.0, 500.0), false)] {
            let p = s.place(page, Fit::Fit, Orient::Auto);
            assert_eq!(p.turned, turned);
            let ratio = if turned { page.1 / page.0 } else { page.0 / page.1 } as f64;
            assert!((p.w / p.h - ratio).abs() < 1e-6);
            assert!(p.x >= p.clip[0] as f64 - 0.01 && p.x + p.w <= p.clip[2] as f64 + 0.01);
            assert!(p.y >= p.clip[1] as f64 - 0.01 && p.y + p.h <= p.clip[3] as f64 + 0.01);
        }
        let p = s.place((72.0, 72.0), Fit::Actual, Orient::Auto);
        assert!((p.w - 300.0).abs() < 1e-6);
        let p = s.place((595.0, 595.0), Fit::Fill, Orient::Auto);
        assert!(p.h >= (p.clip[3] - p.clip[1]) as f64 - 0.01);
    }

    #[test]
    fn foto_ruotata_nel_verso_giusto() {
        // Sinistra rossa, destra blu; ruotata di 90° in senso orario: rosso in alto.
        let img = RgbImage::from_fn(40, 20, |x, _| image::Rgb(if x < 20 { [255, 0, 0] } else { [0, 0, 255] }));
        let mut d = Document { sources: vec![], pages: vec![] };
        d.push(Source::Picture(Picture { img, scaled: Mutex::new(None) })).unwrap();
        let s = Sheet { width: 100, height: 200, margins: [0; 4], dpi: 72.0 };
        let p = s.place(d.page_size(0), Fit::Fit, Orient::Auto);
        assert!(p.turned);
        let b = d.render(0, &p, 0, 100, 200).unwrap();
        let px = |x: usize, y: usize| &b.rgb[(y * 100 + x) * 3..][..3];
        assert_eq!(px(50, 20), [255, 0, 0]);
        assert_eq!(px(50, 180), [0, 0, 255]);
    }
}
