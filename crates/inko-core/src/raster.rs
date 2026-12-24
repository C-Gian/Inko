//! Formati raster accettati dalle stampanti: PWG Raster (PWG 5102.4) e URF.

use std::io::{self, Write};

use crate::caps::SheetBack;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Format {
    Pwg,
    Urf,
    Pdf,
    Jpeg,
}

impl Format {
    pub fn mime(self) -> &'static str {
        match self {
            Format::Pwg => "image/pwg-raster",
            Format::Urf => "image/urf",
            Format::Pdf => "application/pdf",
            Format::Jpeg => "image/jpeg",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PageInfo<'a> {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub color: bool,
    /// Dimensioni del foglio in centesimi di millimetro.
    pub media: (i32, i32),
    pub media_name: &'a str,
    pub media_type: &'a str,
    /// Area con contenuto: x0, y0, x1, y1.
    pub bbox: [u32; 4],
    /// 3 bozza, 4 normale, 5 alta.
    pub quality: i32,
    pub total: u32,
    pub duplex: Duplex,
    /// Specchiature della facciata posteriore: orizzontale, verticale.
    pub mirror: (bool, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duplex {
    Off,
    LongEdge,
    ShortEdge,
}

/// Specchiature richieste per il retro, secondo PWG 5102.4 tabella "sheet back".
pub fn back_mirror(back: SheetBack, d: Duplex) -> (bool, bool) {
    match (back, d) {
        (_, Duplex::Off) | (SheetBack::Normal, _) => (false, false),
        (SheetBack::Flipped, Duplex::LongEdge) => (false, true),
        (SheetBack::Flipped, Duplex::ShortEdge) => (true, false),
        (SheetBack::Rotated, Duplex::LongEdge) => (true, true),
        (SheetBack::Rotated, Duplex::ShortEdge) => (false, false),
        (SheetBack::ManualTumble, Duplex::LongEdge) => (false, false),
        (SheetBack::ManualTumble, Duplex::ShortEdge) => (true, true),
    }
}

pub fn file_header(f: Format, pages: u32) -> Vec<u8> {
    match f {
        Format::Pwg => b"RaS2".to_vec(),
        Format::Urf => [b"UNIRAST\0".as_slice(), &pages.to_be_bytes()].concat(),
        _ => vec![],
    }
}

pub fn page_header(f: Format, p: &PageInfo) -> Vec<u8> {
    match f {
        Format::Pwg => pwg_header(p),
        _ => urf_header(p),
    }
}

fn pwg_header(p: &PageInfo) -> Vec<u8> {
    let mut h = vec![0u8; 1796];
    let mut s = |o: usize, t: &str| {
        let b = &t.as_bytes()[..t.len().min(63)];
        h[o..o + b.len()].copy_from_slice(b);
    };
    s(0, "PwgRaster");
    s(128, p.media_type);
    s(1732, p.media_name);
    let bpp = if p.color { 24 } else { 8 };
    let pt = |v: i32| (v as f64 * 72.0 / 2540.0).round() as u32;
    let mut n = |o: usize, v: u32| h[o..o + 4].copy_from_slice(&v.to_be_bytes());
    n(272, (p.duplex != Duplex::Off) as u32);
    n(276, p.dpi);
    n(280, p.dpi);
    n(340, 1);
    n(352, pt(p.media.0));
    n(356, pt(p.media.1));
    n(368, (p.duplex == Duplex::ShortEdge) as u32);
    n(372, p.width);
    n(376, p.height);
    n(384, 8);
    n(388, bpp);
    n(392, p.width * bpp / 8);
    n(400, if p.color { 19 } else { 18 }); // sRGB, sGray
    n(420, bpp / 8);
    n(452, p.total);
    n(456, if p.mirror.0 { -1i32 as u32 } else { 1 });
    n(460, if p.mirror.1 { -1i32 as u32 } else { 1 });
    for (i, v) in p.bbox.iter().enumerate() {
        n(464 + i * 4, *v);
    }
    n(480, 0x00FF_FFFF);
    n(484, p.quality as u32);
    h
}

fn urf_header(p: &PageInfo) -> Vec<u8> {
    let mut h = vec![0u8; 32];
    h[0] = if p.color { 24 } else { 8 };
    h[1] = if p.color { 1 } else { 0 };
    h[2] = match p.duplex {
        Duplex::Off => 1,
        Duplex::ShortEdge => 2,
        Duplex::LongEdge => 3,
    };
    h[3] = p.quality.clamp(3, 5) as u8;
    h[12..16].copy_from_slice(&p.width.to_be_bytes());
    h[16..20].copy_from_slice(&p.height.to_be_bytes());
    h[20..24].copy_from_slice(&p.dpi.to_be_bytes());
    h
}

/// Compressione PackBits a pixel, comune a PWG e URF, con le righe uguali accorpate.
pub struct Lines<W: Write> {
    out: W,
    bpp: usize,
    prev: Vec<u8>,
    repeat: u16,
    buf: Vec<u8>,
}

impl<W: Write> Lines<W> {
    pub fn new(out: W, color: bool) -> Self {
        Lines { out, bpp: if color { 3 } else { 1 }, prev: vec![], repeat: 0, buf: vec![] }
    }

    pub fn line(&mut self, row: &[u8]) -> io::Result<()> {
        if self.repeat > 0 && self.repeat < 256 && row == self.prev {
            self.repeat += 1;
            return Ok(());
        }
        self.flush_line()?;
        self.prev.clear();
        self.prev.extend(row);
        self.repeat = 1;
        Ok(())
    }

    fn flush_line(&mut self) -> io::Result<()> {
        if self.repeat == 0 {
            return Ok(());
        }
        self.buf.clear();
        self.buf.push((self.repeat - 1) as u8);
        packbits(&self.prev, self.bpp, &mut self.buf);
        self.repeat = 0;
        self.out.write_all(&self.buf)
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.flush_line()?;
        Ok(self.out)
    }
}

fn packbits(row: &[u8], bpp: usize, out: &mut Vec<u8>) {
    let n = row.len() / bpp;
    let px = |i: usize| &row[i * bpp..(i + 1) * bpp];
    let mut i = 0;
    while i < n {
        let mut run = 1;
        while run < 128 && i + run < n && px(i + run) == px(i) {
            run += 1;
        }
        if run > 1 {
            out.push((run - 1) as u8);
            out.extend(px(i));
            i += run;
            continue;
        }
        // Sequenza di pixel diversi: finisce dove ne iniziano due uguali.
        let mut lit = 1;
        while lit < 128 && i + lit < n && !(i + lit + 1 < n && px(i + lit) == px(i + lit + 1)) {
            lit += 1;
        }
        if lit == 1 {
            out.push(0);
        } else {
            out.push((257 - lit) as u8);
        }
        out.extend(&row[i * bpp..(i + lit) * bpp]);
        i += lit;
    }
}

pub fn to_gray(rgb: &[u8]) -> Vec<u8> {
    rgb.chunks_exact(3).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29 + 128) >> 8) as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(mut d: &[u8], width: usize, bpp: usize) -> Vec<Vec<u8>> {
        let mut rows = vec![];
        while !d.is_empty() {
            let rep = d[0] as usize + 1;
            d = &d[1..];
            let mut r = vec![];
            while r.len() < width * bpp {
                let c = d[0] as usize;
                d = &d[1..];
                if c < 128 {
                    for _ in 0..=c {
                        r.extend(&d[..bpp]);
                    }
                    d = &d[bpp..];
                } else {
                    let n = 257 - c;
                    r.extend(&d[..n * bpp]);
                    d = &d[n * bpp..];
                }
            }
            assert_eq!(r.len(), width * bpp);
            rows.extend(std::iter::repeat_n(r, rep));
        }
        rows
    }

    #[test]
    fn compressione_reversibile() {
        // Generatore pseudo-casuale semplice, con molte ripetizioni.
        let mut seed = 12345u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        for bpp in [1usize, 3] {
            for width in [1usize, 2, 127, 128, 129, 300, 2480] {
                let mut rows: Vec<Vec<u8>> = vec![];
                for y in 0..400 {
                    if y > 0 && (rnd() % 3 == 0 || y > 100 && y < 390) {
                        rows.push(rows[y - 1].clone());
                    } else {
                        let mut r = vec![];
                        while r.len() < width * bpp {
                            let v = (rnd() % 3) as u8;
                            let n = if rnd() % 2 == 0 { 1 } else { rnd() % 200 };
                            for _ in 0..n {
                                r.extend(std::iter::repeat_n(v, bpp));
                            }
                        }
                        r.truncate(width * bpp);
                        rows.push(r);
                    }
                }
                let mut l = Lines::new(vec![], bpp == 3);
                for r in &rows {
                    l.line(r).unwrap();
                }
                assert_eq!(unpack(&l.finish().unwrap(), width, bpp), rows, "bpp {bpp} larghezza {width}");
            }
        }
    }
}
