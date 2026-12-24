//! Scrittura di PDF fatti di immagini JPEG: per le scansioni e per le stampanti che accettano solo PDF.

use std::io::{self, Write};

pub struct JpegPage {
    pub jpeg: Vec<u8>,
    pub px: (u32, u32),
    pub gray: bool,
    /// Dimensioni della pagina in punti.
    pub pt: (f64, f64),
}

pub struct PdfWriter<W: Write> {
    out: W,
    pos: u64,
    offsets: Vec<u64>,
    pages: Vec<usize>,
}

impl<W: Write> PdfWriter<W> {
    pub fn new(out: W) -> io::Result<Self> {
        let mut w = PdfWriter { out, pos: 0, offsets: vec![0, 0], pages: vec![] };
        w.put(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(w)
    }

    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.pos += b.len() as u64;
        self.out.write_all(b)
    }

    fn object(&mut self, dict: &str, stream: Option<&[u8]>) -> io::Result<usize> {
        self.offsets.push(self.pos);
        let id = self.offsets.len();
        self.put(format!("{id} 0 obj\n{dict}\n").as_bytes())?;
        if let Some(s) = stream {
            self.put(b"stream\n")?;
            self.put(s)?;
            self.put(b"\nendstream\n")?;
        }
        self.put(b"endobj\n")?;
        Ok(id)
    }

    pub fn page(&mut self, p: &JpegPage) -> io::Result<()> {
        let img = self.object(
            &format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /{} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
                p.px.0, p.px.1, if p.gray { "DeviceGray" } else { "DeviceRGB" }, p.jpeg.len()
            ),
            Some(&p.jpeg),
        )?;
        let c = format!("q {:.3} 0 0 {:.3} 0 0 cm /I Do Q", p.pt.0, p.pt.1);
        let content = self.object(&format!("<< /Length {} >>", c.len()), Some(c.as_bytes()))?;
        let page = self.object(
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.3} {:.3}] /Resources << /XObject << /I {img} 0 R >> >> /Contents {content} 0 R >>",
                p.pt.0, p.pt.1
            ),
            None,
        )?;
        self.pages.push(page);
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        // Catalogo e indice delle pagine occupano gli oggetti 1 e 2, riservati all'inizio.
        self.offsets[0] = self.pos;
        self.put(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n")?;
        self.offsets[1] = self.pos;
        let kids: Vec<_> = self.pages.iter().map(|p| format!("{p} 0 R")).collect();
        self.put(format!("2 0 obj\n<< /Type /Pages /Count {} /Kids [{}] >>\nendobj\n", kids.len(), kids.join(" ")).as_bytes())?;
        let start = self.pos;
        let mut x = format!("xref\n0 {}\n0000000000 65535 f \n", self.offsets.len() + 1);
        for o in &self.offsets {
            x += &format!("{o:010} 00000 n \n");
        }
        x += &format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", self.offsets.len() + 1);
        self.put(x.as_bytes())?;
        self.out.flush()?;
        Ok(self.out)
    }
}

pub fn encode_jpeg(raw: &[u8], w: u32, h: u32, gray: bool, quality: u8) -> Vec<u8> {
    let mut o = vec![];
    let ct = if gray { image::ExtendedColorType::L8 } else { image::ExtendedColorType::Rgb8 };
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut o, quality).encode(raw, w, h, ct).expect("dimensioni coerenti");
    o
}
