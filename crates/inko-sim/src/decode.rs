//! Lettura dei formati di stampa, scritta in modo indipendente dal codice che li produce.

use std::io::Read;

use crate::Page;

fn take(r: &mut dyn Read, n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0; n];
    r.read_exact(&mut b).map_err(|e| format!("connessione: {e}"))?;
    Ok(b)
}

/// `Ok(false)` se la stampa è stata interrotta da `on_page`.
pub fn pages(format: &str, r: &mut dyn Read, on_page: &mut dyn FnMut(Page) -> bool) -> Result<bool, String> {
    let mut r = std::io::BufReader::with_capacity(4096, r);
    match format {
        "image/pwg-raster" => {
            if take(&mut r, 4)? != b"RaS2" {
                return Err("firma PWG assente".into());
            }
            loop {
                let mut h = vec![0; 1796];
                // La fine del documento cade solo tra una pagina e l'altra.
                if r.read(&mut h[..1]).map_err(|e| format!("connessione: {e}"))? == 0 {
                    return Ok(true);
                }
                h[1..].copy_from_slice(&take(&mut r, 1795)?);
                let n = |o: usize| u32::from_be_bytes(h[o..o + 4].try_into().unwrap());
                if &h[..9] != b"PwgRaster" {
                    return Err("intestazione PWG non valida".into());
                }
                let (w, ht, bpp, bpl) = (n(372), n(376), n(388), n(392));
                if bpl != w * bpp / 8 || !matches!((bpp, n(400)), (24, 19) | (8, 18)) {
                    return Err("intestazione PWG incoerente".into());
                }
                let image = bitmap(&mut r, w, ht, bpp as usize / 8)?;
                if !on_page(Page { image, dpi: n(276), gray: bpp == 8, header: h }) {
                    return Ok(false);
                }
            }
        }
        "image/urf" => {
            let h = take(&mut r, 12)?;
            if &h[..8] != b"UNIRAST\0" {
                return Err("firma URF assente".into());
            }
            for _ in 0..u32::from_be_bytes(h[8..].try_into().unwrap()) {
                let h = take(&mut r, 32)?;
                let n = |o: usize| u32::from_be_bytes(h[o..o + 4].try_into().unwrap());
                let bpp = h[0] as usize / 8;
                if !matches!((h[0], h[1]), (24, 1) | (8, 0)) {
                    return Err("intestazione URF non valida".into());
                }
                let image = bitmap(&mut r, n(12), n(16), bpp)?;
                if !on_page(Page { image, dpi: n(20), gray: bpp == 1, header: h.clone() }) {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        "image/jpeg" => {
            let mut b = vec![];
            r.read_to_end(&mut b).map_err(|e| format!("connessione: {e}"))?;
            let i = image::load_from_memory(&b).map_err(|e| e.to_string())?;
            Ok(on_page(Page { gray: !i.color().has_color(), image: i.into_rgb8(), dpi: 0, header: vec![] }))
        }
        "application/pdf" => {
            let mut b = vec![];
            r.read_to_end(&mut b).map_err(|e| format!("connessione: {e}"))?;
            // Il simulatore non disegna i PDF: conserva il file nell'intestazione della pagina.
            Ok(on_page(Page { image: image::RgbImage::new(1, 1), dpi: 0, gray: false, header: b }))
        }
        f => Err(format!("formato sconosciuto {f}")),
    }
}

fn bitmap(r: &mut dyn Read, w: u32, h: u32, bpp: usize) -> Result<image::RgbImage, String> {
    let row = w as usize * bpp;
    let mut data: Vec<u8> = Vec::with_capacity(w as usize * h as usize * 3);
    let mut y = 0;
    while y < h {
        let rep = take(r, 1)?[0] as u32 + 1;
        let mut line = Vec::with_capacity(row);
        while line.len() < row {
            let c = take(r, 1)?[0];
            match c {
                0..=127 => {
                    let p = take(r, bpp)?;
                    for _ in 0..=c {
                        line.extend(&p);
                    }
                }
                128 => line.resize(row, 255),
                _ => line.extend(take(r, (257 - c as usize) * bpp)?),
            }
        }
        if line.len() != row || y + rep > h {
            return Err("dati oltre il bordo della pagina".into());
        }
        let rgb = if bpp == 3 { line } else { line.iter().flat_map(|&g| [g; 3]).collect() };
        for _ in 0..rep {
            data.extend(&rgb);
        }
        y += rep;
    }
    image::RgbImage::from_raw(w, h, data).ok_or("dimensioni errate".into())
}
