//! Impaginazione dei file di testo semplice.

use ab_glyph::{Font, FontRef, Glyph, PxScale, ScaleFont};

use super::{Band, Placement};

const PAGE: (f32, f32) = (595.0, 842.0); // A4 in punti; viene poi adattata al foglio scelto
const MARGIN: f32 = 48.0;
const SIZE: f32 = 10.0;
const LEADING: f32 = 13.0;

fn font() -> &'static FontRef<'static> {
    static F: std::sync::OnceLock<FontRef<'static>> = std::sync::OnceLock::new();
    F.get_or_init(|| FontRef::try_from_slice(include_bytes!("../../assets/DejaVuSansMono.ttf")).expect("font incluso"))
}

pub struct TextDoc {
    pub pages: Vec<Vec<String>>,
}

/// UTF-8, UTF-16 con BOM, altrimenti la codifica occidentale di Windows.
pub fn decode(b: &[u8]) -> String {
    let (enc, skip) = encoding_rs::Encoding::for_bom(b).unwrap_or_else(|| {
        (if std::str::from_utf8(b).is_ok() { encoding_rs::UTF_8 } else { encoding_rs::WINDOWS_1252 }, 0)
    });
    enc.decode_without_bom_handling(&b[skip..]).0.into_owned()
}

impl TextDoc {
    pub fn new(text: &str) -> TextDoc {
        let advance = font().as_scaled(PxScale::from(em_scale(SIZE))).h_advance(font().glyph_id('M'));
        let cols = ((PAGE.0 - 2.0 * MARGIN) / advance).floor() as usize;
        let rows = ((PAGE.1 - 2.0 * MARGIN) / LEADING).floor() as usize;
        let mut pages: Vec<Vec<String>> = vec![vec![]];
        let mut push = |l: String, brk: bool| {
            if brk || pages.last().unwrap().len() >= rows {
                pages.push(vec![]);
            }
            pages.last_mut().unwrap().push(l);
        };
        for raw in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
            for (i, part) in raw.split('\u{c}').enumerate() {
                for (j, l) in wrap(&expand_tabs(part), cols).into_iter().enumerate() {
                    push(l, i > 0 && j == 0);
                }
            }
        }
        // Righe vuote in coda: niente fogli bianchi sprecati.
        while pages.len() > 1 && pages.last().unwrap().iter().all(|l| l.trim().is_empty()) {
            pages.pop();
        }
        TextDoc { pages }
    }

    pub fn size(&self) -> (f32, f32) {
        PAGE
    }

    pub fn draw(&self, page: usize, at: &Placement, band: &mut Band) {
        // Dimensioni della pagina prima della rotazione, in pixel.
        let (pw, ph) = if at.turned { (at.h, at.w) } else { (at.w, at.h) };
        let k = (pw / PAGE.0 as f64) as f32;
        let f = font();
        let scale = PxScale::from(em_scale(SIZE) * k);
        let sf = f.as_scaled(scale);
        let adv = sf.h_advance(f.glyph_id('M'));
        for (row, line) in self.pages[page].iter().enumerate() {
            let base = (MARGIN + LEADING * row as f32) * k + sf.ascent();
            if !at.turned {
                let y = at.y as f32 + base - band.y0 as f32;
                if y + LEADING * k < 0.0 || y - LEADING * 1.5 * k > band.height as f32 {
                    continue;
                }
            }
            for (col, c) in line.chars().enumerate() {
                if c == ' ' {
                    continue;
                }
                let g: Glyph = f.glyph_id(c).with_scale_and_position(scale, ab_glyph::point(MARGIN * k + adv * col as f32, base));
                let Some(o) = f.outline_glyph(g) else { continue };
                let b = o.px_bounds();
                o.draw(|gx, gy, cov| {
                    let (x, y) = (b.min.x as f64 + gx as f64, b.min.y as f64 + gy as f64);
                    let (x, y) = if at.turned { (ph - 1.0 - y, x) } else { (x, y) };
                    band.darken((at.x + x).round() as i64, (at.y + y).round() as i64, cov);
                });
            }
        }
    }
}

/// ab_glyph misura l'altezza totale del carattere, non il corpo tipografico.
fn em_scale(pt: f32) -> f32 {
    let f = font();
    pt * f.height_unscaled() / f.units_per_em().unwrap_or(2048.0)
}

fn expand_tabs(s: &str) -> String {
    if !s.contains('\t') {
        return s.to_string();
    }
    let mut o = String::new();
    let mut col = 0;
    for c in s.chars() {
        if c == '\t' {
            let n = 4 - col % 4;
            o.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            o.push(c);
            col += 1;
        }
    }
    o
}

fn wrap(s: &str, cols: usize) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    loop {
        if chars.len() - i <= cols {
            out.push(chars[i..].iter().collect());
            return out;
        }
        let end = i + cols;
        // Si va a capo sull'ultimo spazio; le parole più lunghe della riga si spezzano.
        let cut = (i + 1..=end).rev().find(|&j| chars[j] == ' ').unwrap_or(end);
        out.push(chars[i..cut].iter().collect());
        i = if cut < chars.len() && chars[cut] == ' ' { cut + 1 } else { cut };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capo_e_codifiche() {
        assert_eq!(wrap("uno due tre", 7), ["uno due", "tre"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("", 4), [""]);
        assert_eq!(decode(b"perch\xe9"), "perché");
        assert_eq!(decode("\u{feff}è".as_bytes()), "è");
        assert_eq!(decode(b"\xff\xfeA\0"), "A");
    }

    #[test]
    fn pagine() {
        assert_eq!(TextDoc::new(&"riga\n".repeat(200)).pages.len(), 4);
        assert_eq!(TextDoc::new("a\u{c}b\n\n\n").pages.len(), 2);
    }
}
