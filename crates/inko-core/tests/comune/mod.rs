#![allow(dead_code)]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage};
use inko_core::doc::Document;
use inko_core::engine::{Config, Engine};
use inko_core::pdfout::{encode_jpeg, JpegPage, PdfWriter};
use serde_json::Value;

pub fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("inko-prove-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub const COLORS: [[u8; 3]; 6] = [[220, 30, 40], [20, 150, 60], [30, 70, 200], [230, 180, 20], [150, 40, 170], [20, 160, 170]];

/// PDF A4: ogni pagina ha un quadrato colorato di 100 punti a 100 punti dall'angolo in alto a sinistra
/// e una barra nera in basso lunga quanto il numero di pagina.
pub fn pdf(pages: usize) -> Vec<u8> {
    let mut objs = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), String::new()];
    let mut kids = vec![];
    for i in 0..pages {
        let [r, g, b] = COLORS[i % 6].map(|c| c as f32 / 255.0);
        let c = format!("{r:.3} {g:.3} {b:.3} rg 100 642 100 100 re f 0 0 0 rg 100 100 {} 20 re f", 40 * (i + 1));
        objs.push(format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {} 0 R /Resources << >> >>", objs.len()));
        kids.push(format!("{} 0 R", objs.len()));
    }
    objs[1] = format!("<< /Type /Pages /Count {pages} /Kids [{}] >>", kids.join(" "));
    let mut o = b"%PDF-1.4\n".to_vec();
    let mut off = vec![];
    for (i, b) in objs.iter().enumerate() {
        off.push(o.len());
        o.extend(format!("{} 0 obj\n{b}\nendobj\n", i + 1).bytes());
    }
    let x = o.len();
    o.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    for f in off {
        o.extend(format!("{f:010} 00000 n \n").bytes());
    }
    o.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF", objs.len() + 1).bytes());
    o
}

pub fn pdf_doc(d: &std::path::Path, pages: usize) -> Arc<Document> {
    let p = d.join(format!("prova-{pages}.pdf"));
    std::fs::write(&p, pdf(pages)).unwrap();
    Arc::new(Document::open(&[p], None).unwrap())
}

/// Documento pesante: rumore, che non si comprime.
pub fn noisy_doc(d: &std::path::Path, pages: usize) -> Arc<Document> {
    let mut w = PdfWriter::new(vec![]).unwrap();
    let mut s = 7u32;
    for _ in 0..pages {
        let i = RgbImage::from_fn(800, 1131, |_, _| {
            s = s.wrapping_mul(1103515245).wrapping_add(12345);
            Rgb([(s >> 16) as u8, (s >> 8) as u8, (s >> 24) as u8])
        });
        w.page(&JpegPage { jpeg: encode_jpeg(&i, 800, 1131, false, 90), px: (800, 1131), gray: false, pt: (595.0, 842.0) }).unwrap();
    }
    let p = d.join("rumore.pdf");
    std::fs::write(&p, w.finish().unwrap()).unwrap();
    Arc::new(Document::open(&[p], None).unwrap())
}

pub fn engine(d: &std::path::Path, discover: bool) -> Engine {
    Engine::start(Config { dir: d.to_path_buf(), notify: Box::new(|| {}), discover })
}

pub fn snap(e: &Engine) -> Value {
    serde_json::to_value(e.snapshot()).unwrap()
}

pub fn wait(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(secs), "tempo scaduto: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

pub fn job(e: &Engine, id: u32) -> Value {
    snap(e)["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id).cloned().unwrap_or(Value::Null)
}

pub fn phase(e: &Engine, id: u32) -> String {
    job(e, id)["phase"].as_str().unwrap_or("").to_string()
}

pub fn wait_phase(e: &Engine, id: u32, want: &str, secs: u64) {
    let t = Instant::now();
    loop {
        let p = phase(e, id);
        if p == want {
            return;
        }
        let over = ["done", "failed", "canceled", "uncertain"].contains(&p.as_str());
        assert!(!over && t.elapsed() < Duration::from_secs(secs), "attesa «{want}», trovato {}", job(e, id));
        std::thread::sleep(Duration::from_millis(30));
    }
}

pub fn close(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
    a.iter().zip(b).all(|(x, y)| (*x as i32 - y as i32).abs() <= tol)
}

/// Rettangolo che contiene tutti i pixel non bianchi.
pub fn ink_box(i: &RgbImage) -> [u32; 4] {
    let mut b = [u32::MAX, u32::MAX, 0, 0];
    for (x, y, p) in i.enumerate_pixels() {
        if p.0.iter().any(|&c| c < 200) {
            b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
        }
    }
    b
}
