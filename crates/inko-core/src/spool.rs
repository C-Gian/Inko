//! Dal documento al file pronto per la stampante.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::caps::{Caps, Media, RasterCaps, SheetBack};
use crate::doc::{DocError, Document, Fit, Orient, Placement, Sheet};
use crate::ipp::{Attrs, Value};
use crate::pdfout::{encode_jpeg, JpegPage, PdfWriter};
use crate::raster::{self, back_mirror, Duplex, Format, Lines, PageInfo};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Quality {
    Draft,
    #[default]
    Normal,
    High,
}

impl Quality {
    pub fn ipp(self) -> i32 {
        match self {
            Quality::Draft => 3,
            Quality::Normal => 4,
            Quality::High => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Sides {
    #[default]
    One,
    /// Due passate, con i fogli girati a mano.
    Manual,
    Auto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub copies: u32,
    pub pages: String,
    pub color: bool,
    pub quality: Quality,
    pub media: String,
    pub media_type: String,
    pub fit: Fit,
    pub orient: Orient,
    pub borderless: bool,
    pub sides: Sides,
    /// Correzioni per il fronte/retro manuale, da usare se i retri escono sbagliati.
    pub back_reverse: bool,
    pub back_rotate: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            copies: 1, pages: String::new(), color: true, quality: Quality::Normal, media: String::new(), media_type: String::new(),
            fit: Fit::Fit, orient: Orient::Auto, borderless: false, sides: Sides::One, back_reverse: false, back_rotate: false,
        }
    }
}

/// Una facciata da stampare: pagina del documento (o bianca) e rotazione di 180°.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Side {
    pub page: Option<usize>,
    pub upside_down: bool,
}

impl Side {
    pub fn page(p: usize) -> Side {
        Side { page: Some(p), upside_down: false }
    }
}

/// Facciate da stampare, divise in passate (due solo per il fronte/retro manuale).
/// Le copie di documenti con più pagine sono ripetute qui, così escono già fascicolate.
pub fn plan(pages: &[usize], o: &Options, face_down: bool) -> Vec<Vec<Side>> {
    let copies = o.copies.max(1) as usize;
    match o.sides {
        Sides::One => vec![repeat(pages.iter().map(|&p| Side::page(p)).collect(), copies)],
        Sides::Auto => {
            let mut v: Vec<_> = pages.iter().map(|&p| Side::page(p)).collect();
            if v.len() > 1 && v.len() % 2 == 1 {
                v.push(Side { page: None, upside_down: false });
            }
            vec![repeat(v, copies)]
        }
        Sides::Manual if pages.len() < 2 => vec![repeat(pages.iter().map(|&p| Side::page(p)).collect(), copies)],
        Sides::Manual => {
            let front = repeat(pages.iter().step_by(2).map(|&p| Side::page(p)).collect(), copies);
            let back = |i: usize| Side { page: pages.get(i).copied(), upside_down: o.back_rotate };
            // L'ultimo foglio di un documento dispari riceve un retro bianco: così nessun foglio
            // resta nel vassoio e l'ordine non cambia.
            let mut backs = repeat((0..pages.len()).step_by(2).map(|i| back(i + 1)).collect(), copies);
            // Uscita a faccia in su: rimettendo il mucchio com'è, il primo foglio torna per primo.
            // Uscita a faccia in giù: il primo foglio finisce in fondo, quindi si parte dall'ultimo.
            if face_down != o.back_reverse {
                backs.reverse();
            }
            vec![front, backs]
        }
    }
}

fn repeat(v: Vec<Side>, n: usize) -> Vec<Side> {
    let len = v.len();
    v.into_iter().cycle().take(len * n).collect()
}

pub fn pick_dpi(dpis: &[u32], q: Quality) -> u32 {
    let near = |t: u32| dpis.iter().copied().min_by_key(|&d| (d.abs_diff(t), std::cmp::Reverse(d))).unwrap_or(300);
    match q {
        Quality::Draft => dpis.iter().copied().filter(|&d| d >= 150).min().unwrap_or_else(|| near(150)).min(near(300)),
        Quality::Normal => near(300),
        Quality::High => near(600),
    }
}

/// Formati utilizzabili, dal preferito al ripiego.
pub fn formats(c: &Caps) -> Vec<Format> {
    let mut v = vec![];
    if c.pwg.is_some() {
        v.push(Format::Pwg);
    }
    if c.urf.is_some() {
        v.push(Format::Urf);
    }
    if c.pdf {
        v.push(Format::Pdf);
    }
    if c.jpeg {
        v.push(Format::Jpeg);
    }
    v
}

pub struct Part {
    pub path: PathBuf,
    pub bytes: u64,
    pub sides: u32,
}

pub struct Spool {
    pub format: Format,
    pub dpi: u32,
    pub parts: Vec<Part>,
}

#[derive(Debug)]
pub enum SpoolError {
    Doc(DocError),
    Io(io::Error),
    Cancelled,
}
impl From<DocError> for SpoolError {
    fn from(e: DocError) -> Self {
        SpoolError::Doc(e)
    }
}
impl From<io::Error> for SpoolError {
    fn from(e: io::Error) -> Self {
        SpoolError::Io(e)
    }
}

/// Altezza delle fasce: circa 20 MB per volta, qualunque sia la risoluzione.
pub fn band_height(width: u32) -> u32 {
    (20_000_000 / (width * 3)).clamp(64, 4096)
}

/// Facciata intera, fascia per fascia, con eventuali specchiature.
pub fn render_side(
    doc: &Document, side: Side, sheet: &Sheet, o: &Options, mirror: (bool, bool), f: &mut dyn FnMut(&[u8], u32) -> Result<(), SpoolError>,
) -> Result<(), SpoolError> {
    let mirror = (mirror.0 != side.upside_down, mirror.1 != side.upside_down);
    let (w, h) = (sheet.width, sheet.height);
    let step = band_height(w);
    let row = w as usize * 3;
    let at: Option<(usize, Placement)> = side.page.map(|p| (p, sheet.place(doc.page_size(p), o.fit, o.orient)));
    let mut y = 0;
    while y < h {
        let n = step.min(h - y);
        let from = if mirror.1 { h - y - n } else { y };
        let mut rgb = match &at {
            Some((p, at)) => doc.render(*p, at, from, w, n)?.rgb,
            None => vec![255; row * n as usize],
        };
        if mirror.1 {
            let mut v = Vec::with_capacity(rgb.len());
            rgb.chunks_exact(row).rev().for_each(|r| v.extend_from_slice(r));
            rgb = v;
        }
        if mirror.0 {
            for r in rgb.chunks_exact_mut(row) {
                let (mut a, mut b) = (0, w as usize - 1);
                while a < b {
                    for c in 0..3 {
                        r.swap(a * 3 + c, b * 3 + c);
                    }
                    a += 1;
                    b -= 1;
                }
            }
        }
        f(&rgb, n)?;
        y += n;
    }
    Ok(())
}

pub struct Job<'a> {
    pub doc: &'a Document,
    pub caps: &'a Caps,
    pub media: &'a Media,
    pub options: &'a Options,
    pub sides: &'a [Side],
}

impl Job<'_> {
    fn raster_caps(&self, f: Format) -> RasterCaps {
        let c = match f {
            Format::Pwg => self.caps.pwg.clone(),
            Format::Urf => self.caps.urf.clone(),
            _ => None,
        };
        c.unwrap_or(RasterCaps { dpis: vec![300, 600], color: true, gray: true, back: SheetBack::Normal })
    }

    pub fn duplex(&self) -> Duplex {
        if self.options.sides != Sides::Auto || self.sides.len() < 2 {
            return Duplex::Off;
        }
        // Contenuto orizzontale su foglio verticale: si sfoglia dal lato corto.
        let s = Sheet::new(self.media, false, 72.0);
        let turned = self.sides[0].page.is_some_and(|p| s.place(self.doc.page_size(p), self.options.fit, self.options.orient).turned);
        if turned { Duplex::ShortEdge } else { Duplex::LongEdge }
    }

    /// Scrive i dati di stampa in `dir`. `progress` riceve le facciate preparate.
    pub fn build(&self, format: Format, dir: &std::path::Path, cancelled: &dyn Fn() -> bool, progress: &mut dyn FnMut(usize)) -> Result<Spool, SpoolError> {
        let rc = self.raster_caps(format);
        let dpi = pick_dpi(&rc.dpis, self.options.quality);
        let color = if self.options.color { rc.color } else { !rc.gray };
        let sheet = Sheet::new(self.media, self.options.borderless, dpi as f64);
        let duplex = self.duplex();
        let mut parts = vec![];

        if matches!(format, Format::Pwg | Format::Urf) {
            let path = dir.join(format!("{:?}.dat", format));
            let mut out = BufWriter::with_capacity(1 << 18, File::options().read(true).write(true).create(true).truncate(true).open(&path)?);
            out.write_all(&raster::file_header(format, self.sides.len() as u32))?;
            // Le copie riusano i byte già compressi invece di ridisegnare la pagina.
            let mut done: HashMap<(Side, (bool, bool)), (u64, u64)> = HashMap::new();
            for (i, &side) in self.sides.iter().enumerate() {
                if cancelled() {
                    return Err(SpoolError::Cancelled);
                }
                let mirror = if i % 2 == 1 { back_mirror(rc.back, duplex) } else { (false, false) };
                let start = out.stream_position()?;
                if let Some(&(at, len)) = done.get(&(side, mirror)) {
                    copy_range(&mut out, at, len)?;
                } else {
                    let m = sheet.margins;
                    out.write_all(&raster::page_header(format, &PageInfo {
                        width: sheet.width, height: sheet.height, dpi, color,
                        media: (self.media.width, self.media.height), media_name: &self.media.key, media_type: &self.options.media_type,
                        bbox: [m[3], m[0], sheet.width - m[1], sheet.height - m[2]],
                        quality: self.options.quality.ipp(), total: self.sides.len() as u32, duplex, mirror,
                    }))?;
                    let bpp = if color { 3 } else { 1 };
                    let mut lines = Lines::new(out, color);
                    render_side(self.doc, side, &sheet, self.options, mirror, &mut |rgb, _| {
                        if cancelled() {
                            return Err(SpoolError::Cancelled);
                        }
                        let gray;
                        let data: &[u8] = if self.options.color && color {
                            rgb
                        } else {
                            gray = raster::to_gray(rgb);
                            if color {
                                // Bianco e nero su una stampante che accetta solo dati a colori.
                                let v: Vec<u8> = gray.iter().flat_map(|&g| [g; 3]).collect();
                                v.chunks_exact(sheet.width as usize * 3).try_for_each(|r| lines.line(r))?;
                                return Ok(());
                            }
                            &gray
                        };
                        data.chunks_exact(sheet.width as usize * bpp).try_for_each(|r| lines.line(r))?;
                        Ok(())
                    })?;
                    out = lines.finish()?;
                    let end = out.stream_position()?;
                    done.insert((side, mirror), (start, end - start));
                }
                progress(i + 1);
            }
            out.flush()?;
            let bytes = out.stream_position()?;
            parts.push(Part { path, bytes, sides: self.sides.len() as u32 });
            return Ok(Spool { format, dpi, parts });
        }

        // PDF e JPEG: ogni facciata è un'immagine a pagina intera.
        let mut pdf = None;
        let pdf_path = dir.join("stampa.pdf");
        if format == Format::Pdf {
            pdf = Some(PdfWriter::new(BufWriter::new(File::create(&pdf_path)?))?);
        }
        for (i, &side) in self.sides.iter().enumerate() {
            if cancelled() {
                return Err(SpoolError::Cancelled);
            }
            let mut raw = Vec::with_capacity(sheet.width as usize * sheet.height as usize * 3);
            render_side(self.doc, side, &sheet, self.options, (false, false), &mut |rgb, _| {
                if self.options.color { raw.extend_from_slice(rgb) } else { raw.extend(raster::to_gray(rgb)) }
                Ok(())
            })?;
            let jpeg = encode_jpeg(&raw, sheet.width, sheet.height, !self.options.color, 92);
            drop(raw);
            if let Some(p) = &mut pdf {
                p.page(&JpegPage {
                    jpeg, px: (sheet.width, sheet.height), gray: !self.options.color,
                    pt: (self.media.width as f64 * 72.0 / 2540.0, self.media.height as f64 * 72.0 / 2540.0),
                })?;
            } else {
                let path = dir.join(format!("{i}.jpg"));
                std::fs::write(&path, &jpeg)?;
                parts.push(Part { path, bytes: jpeg.len() as u64, sides: 1 });
            }
            progress(i + 1);
        }
        if let Some(p) = pdf {
            p.finish()?;
            parts.push(Part { bytes: std::fs::metadata(&pdf_path)?.len(), path: pdf_path, sides: self.sides.len() as u32 });
        }
        Ok(Spool { format, dpi, parts })
    }

    /// Attributi del lavoro: solo quelli che la stampante dichiara di capire.
    pub fn attributes(&self, format: Format, dpi: u32, copies: u32) -> Attrs {
        let (c, o) = (self.caps, self.options);
        let mut a = Attrs::default();
        if copies > 1 {
            a.set("copies", Value::Int(copies as i32));
        }
        if c.supports("media-col") {
            let mut size = Attrs::default();
            size.set("x-dimension", Value::Int(self.media.width)).set("y-dimension", Value::Int(self.media.height));
            let mut col = Attrs::default();
            col.set("media-size", Value::Collection(size));
            let m = if o.borderless && self.media.borderless { [0; 4] } else { self.media.margins };
            for (n, v) in ["top", "right", "bottom", "left"].iter().zip(m) {
                col.set(&format!("media-{n}-margin"), Value::Int(v));
            }
            if !o.media_type.is_empty() && c.media_types.contains(&o.media_type) {
                col.set("media-type", Value::kw(&o.media_type));
            }
            a.set("media-col", Value::Collection(col));
        } else {
            a.set("media", Value::kw(&self.media.key));
        }
        if c.qualities.contains(&o.quality.ipp()) {
            a.set("print-quality", Value::Enum(o.quality.ipp()));
        }
        if c.supports("print-color-mode") {
            a.set("print-color-mode", Value::kw(if o.color { "color" } else { "monochrome" }));
        }
        if c.duplex {
            a.set("sides", Value::kw(match self.duplex() {
                Duplex::Off => "one-sided",
                Duplex::LongEdge => "two-sided-long-edge",
                Duplex::ShortEdge => "two-sided-short-edge",
            }));
        }
        if c.supports("printer-resolution") && matches!(format, Format::Pwg | Format::Urf) {
            a.set("printer-resolution", Value::Resolution(dpi as i32, dpi as i32, 3));
        }
        if c.supports("print-scaling") && matches!(format, Format::Pdf | Format::Jpeg) {
            // Le pagine sono già grandi quanto il foglio: niente altri ritocchi.
            a.set("print-scaling", Value::kw(if format == Format::Pdf { "none" } else { "fill" }));
        }
        a
    }
}

fn copy_range(out: &mut BufWriter<File>, at: u64, len: u64) -> io::Result<()> {
    out.flush()?;
    let end = out.stream_position()?;
    let mut left = len;
    let mut buf = vec![0u8; 1 << 20];
    let f = out.get_mut();
    let (mut r, mut w) = (at, end);
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        f.seek(SeekFrom::Start(r))?;
        f.read_exact(&mut buf[..n])?;
        f.seek(SeekFrom::Start(w))?;
        f.write_all(&buf[..n])?;
        (r, w, left) = (r + n as u64, w + n as u64, left - n as u64);
    }
    out.seek(SeekFrom::Start(end + len))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nums(v: &[Side]) -> Vec<Option<usize>> {
        v.iter().map(|s| s.page.map(|p| p + 1)).collect()
    }

    #[test]
    fn fronte_retro_manuale() {
        let pages: Vec<usize> = (0..5).collect();
        let mut o = Options { sides: Sides::Manual, ..Default::default() };
        let p = plan(&pages, &o, false);
        assert_eq!(nums(&p[0]), [Some(1), Some(3), Some(5)]);
        assert_eq!(nums(&p[1]), [Some(2), Some(4), None]);
        assert_eq!(nums(&plan(&pages, &o, true)[1]), [None, Some(4), Some(2)]);
        o.back_reverse = true;
        assert_eq!(nums(&plan(&pages, &o, false)[1]), [None, Some(4), Some(2)]);
        o.copies = 2;
        o.back_reverse = false;
        let p = plan(&pages[..2], &o, false);
        assert_eq!((nums(&p[0]), nums(&p[1])), (vec![Some(1); 2], vec![Some(2); 2]));
        assert_eq!(plan(&pages[..1], &o, false).len(), 1);
    }

    #[test]
    fn copie_fascicolate() {
        let o = Options { copies: 2, ..Default::default() };
        assert_eq!(nums(&plan(&[0, 1], &o, false)[0]), [Some(1), Some(2), Some(1), Some(2)]);
    }

    #[test]
    fn risoluzione() {
        assert_eq!(pick_dpi(&[300, 600], Quality::Draft), 300);
        assert_eq!(pick_dpi(&[150, 300, 600], Quality::Draft), 150);
        assert_eq!(pick_dpi(&[300, 600, 1200], Quality::High), 600);
        assert_eq!(pick_dpi(&[360, 720], Quality::Normal), 360);
        assert_eq!(pick_dpi(&[600], Quality::Normal), 600);
    }
}
