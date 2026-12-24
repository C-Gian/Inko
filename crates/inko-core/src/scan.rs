//! Raccolta di pagine scansionate: ritaglio, rotazione, ordine e salvataggio.
//! Gli originali restano intatti in una cartella temporanea; le modifiche si applicano solo al salvataggio.

use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use image::{DynamicImage, GenericImageView, ImageDecoder};
use serde::{Deserialize, Serialize};

use crate::escl::{self, ScanCaps, ScanError, Settings};
use crate::http::Endpoint;
use crate::pdfout::{JpegPage, PdfWriter};
use crate::temp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ScanQuality {
    Fast,
    #[default]
    Good,
    Best,
}

#[derive(Debug, Clone)]
pub enum Scanner {
    Network(Endpoint),
    Wia(String),
}

/// Sceglie la risoluzione dichiarata più vicina a quella utile.
pub fn pick_dpi(dpis: &[u32], q: ScanQuality) -> u32 {
    let t: u32 = match q {
        ScanQuality::Fast => 150,
        ScanQuality::Good => 300,
        ScanQuality::Best => 600,
    };
    dpis.iter().copied().min_by_key(|d| d.abs_diff(t)).unwrap_or(t)
}

pub fn caps(s: &Scanner) -> Result<ScanCaps, ScanError> {
    match s {
        Scanner::Network(ep) => escl::caps(ep),
        Scanner::Wia(_) => Ok(ScanCaps { dpis: vec![150, 300, 600], color: true, gray: true, width: 2550, height: 3508 }),
    }
}

/// Una scansione completa: JPEG e risoluzione.
pub fn acquire(s: &Scanner, q: ScanQuality, color: bool, cancelled: &dyn Fn() -> bool) -> Result<(Vec<u8>, u32), ScanError> {
    let c = caps(s)?;
    let dpi = pick_dpi(&c.dpis, q);
    match s {
        Scanner::Network(ep) => Ok((escl::scan(ep, &Settings { dpi, color, caps: c }, cancelled)?.jpeg, dpi)),
        Scanner::Wia(id) => {
            let raw = crate::wia::scan(id, dpi, color, cancelled)?;
            let img = image::load_from_memory(&raw).map_err(|_| ScanError::Failed)?;
            let img = if color { DynamicImage::from(img.into_rgb8()) } else { DynamicImage::from(img.into_luma8()) };
            // Il driver può aver scelto un'altra risoluzione: si ricava dalla larghezza del piano.
            Ok((jpeg(&img, 92), dpi))
        }
    }
}

fn jpeg(i: &DynamicImage, q: u8) -> Vec<u8> {
    match i {
        DynamicImage::ImageLuma8(g) => crate::pdfout::encode_jpeg(g.as_raw(), g.width(), g.height(), true, q),
        i => {
            let c = i.to_rgb8();
            crate::pdfout::encode_jpeg(c.as_raw(), c.width(), c.height(), false, q)
        }
    }
}

/// Ritaglio in frazioni della pagina già ruotata: sinistra, alto, destra, basso.
pub type Crop = [f64; 4];
const FULL: Crop = [0.0, 0.0, 1.0, 1.0];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageView {
    pub id: u32,
    pub crop: Crop,
    /// Quarti di giro in senso orario.
    pub turns: u8,
    /// Dimensioni dopo la rotazione.
    pub width: u32,
    pub height: u32,
}

struct Page {
    view: PageView,
    file: PathBuf,
    dpi: u32,
    gray: bool,
}

pub struct Session {
    dir: temp::Dir,
    pages: Vec<Page>,
    next: u32,
}

impl Session {
    pub fn new() -> std::io::Result<Session> {
        Ok(Session { dir: temp::Dir::new()?, pages: vec![], next: 1 })
    }

    pub fn add(&mut self, data: &[u8], dpi: u32) -> Result<u32, ScanError> {
        let d = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(data)).map_err(|_| ScanError::Failed)?;
        let (width, height) = d.dimensions();
        let gray = d.color_type() == image::ColorType::L8;
        let id = self.next;
        self.next += 1;
        let file = self.dir.path().join(format!("{id}.jpg"));
        fs::write(&file, data).map_err(|_| ScanError::Failed)?;
        self.pages.push(Page { view: PageView { id, crop: FULL, turns: 0, width, height }, file, dpi, gray });
        Ok(id)
    }

    pub fn views(&self) -> Vec<PageView> {
        self.pages.iter().map(|p| p.view.clone()).collect()
    }

    fn page(&mut self, id: u32) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.view.id == id)
    }

    pub fn crop(&mut self, id: u32, c: Crop) {
        let Some(p) = self.page(id) else { return };
        let [l, t, r, b] = c.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
        if r - l > 0.02 && b - t > 0.02 {
            p.view.crop = [l, t, r, b];
        }
    }

    pub fn rotate(&mut self, id: u32) {
        let Some(p) = self.page(id) else { return };
        let v = &mut p.view;
        v.turns = (v.turns + 1) % 4;
        (v.width, v.height) = (v.height, v.width);
        let [l, t, r, b] = v.crop;
        v.crop = [1.0 - b, l, 1.0 - t, r];
    }

    pub fn remove(&mut self, id: u32) {
        self.pages.retain(|p| {
            if p.view.id == id {
                let _ = fs::remove_file(&p.file);
            }
            p.view.id != id
        });
    }

    pub fn shift(&mut self, id: u32, by: i32) {
        if let Some(i) = self.pages.iter().position(|p| p.view.id == id) {
            let j = (i as i32 + by).clamp(0, self.pages.len() as i32 - 1) as usize;
            let p = self.pages.remove(i);
            self.pages.insert(j, p);
        }
    }

    pub fn clear(&mut self) {
        while let Some(p) = self.pages.first().map(|p| p.view.id) {
            self.remove(p);
        }
    }

    /// Anteprima della pagina ruotata ma non ritagliata.
    pub fn preview(&self, id: u32, side: u32) -> Option<Vec<u8>> {
        let p = self.pages.iter().find(|p| p.view.id == id)?;
        let img = image::load_from_memory(&fs::read(&p.file).ok()?).ok()?;
        let img = if img.width().max(img.height()) > side { img.thumbnail(side, side) } else { img };
        Some(jpeg(&turn(img, p.view.turns), 85))
    }

    /// Pagina finale: JPEG, dimensioni, grigi.
    fn finished(&self, p: &Page) -> std::io::Result<(Vec<u8>, (u32, u32), bool)> {
        let raw = fs::read(&p.file)?;
        if p.view.turns == 0 && p.view.crop == FULL {
            // Nessuna modifica: si conserva il JPEG dello scanner, senza perdere qualità.
            return Ok((raw, (p.view.width, p.view.height), p.gray));
        }
        let img = turn(image::load_from_memory(&raw).map_err(std::io::Error::other)?, p.view.turns);
        let (w, h) = img.dimensions();
        let [l, t, r, b] = p.view.crop;
        let (x0, y0) = ((l * w as f64).round() as u32, (t * h as f64).round() as u32);
        let (x1, y1) = (((r * w as f64).round() as u32).min(w), ((b * h as f64).round() as u32).min(h));
        let img = img.crop_imm(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1));
        let gray = matches!(img, DynamicImage::ImageLuma8(_));
        Ok((jpeg(&img, 92), img.dimensions(), gray))
    }

    pub fn save_pdf(&self, path: &Path) -> std::io::Result<()> {
        // Prima un file accanto, poi la sostituzione: un errore a metà non rovina un PDF esistente.
        let tmp = path.with_extension("pdf.parziale");
        let r = (|| {
            let mut w = PdfWriter::new(BufWriter::new(fs::File::create(&tmp)?))?;
            for p in &self.pages {
                let (jpeg, px, gray) = self.finished(p)?;
                let k = 72.0 / p.dpi as f64;
                w.page(&JpegPage { jpeg, px, gray, pt: (px.0 as f64 * k, px.1 as f64 * k) })?;
            }
            w.finish()?;
            fs::rename(&tmp, path)
        })();
        if r.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        r
    }

    /// Una pagina = un file; con più pagine si aggiunge il numero. Restituisce i file creati.
    pub fn save_jpg(&self, path: &Path) -> std::io::Result<Vec<PathBuf>> {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Scansione").to_string();
        let mut out = vec![];
        for (i, p) in self.pages.iter().enumerate() {
            let mut f = if self.pages.len() == 1 { path.to_path_buf() } else { path.with_file_name(format!("{stem}-{}.jpg", i + 1)) };
            // Il dialogo ha chiesto conferma solo per il nome scelto: gli altri non si sovrascrivono.
            let mut n = 2;
            while self.pages.len() > 1 && f.exists() {
                f = path.with_file_name(format!("{stem}-{} ({n}).jpg", i + 1));
                n += 1;
            }
            fs::write(&f, self.finished(p)?.0)?;
            out.push(f);
        }
        Ok(out)
    }
}

fn turn(i: DynamicImage, turns: u8) -> DynamicImage {
    match turns {
        1 => i.rotate90(),
        2 => i.rotate180(),
        3 => i.rotate270(),
        _ => i,
    }
}
