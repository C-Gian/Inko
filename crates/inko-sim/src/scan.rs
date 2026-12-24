//! Scanner piano eSCL simulato: restituisce una pagina di prova disegnata al volo.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use image::RgbImage;

use crate::{reply, Shared};

pub struct ScanJob {
    pub dpi: u32,
    pub gray: bool,
    pub region: [u32; 4],
    pub done: bool,
}

fn field(xml: &str, name: &str) -> Option<String> {
    let i = xml.find(&format!("{name}>"))? + name.len() + 1;
    Some(xml[i..i + xml[i..].find('<')?].trim().to_string())
}

/// Pagina di prova: bordo, quattro angoli colorati e righe. Coordinate in trecentesimi di pollice.
pub fn test_page(dpi: u32, region: [u32; 4]) -> RgbImage {
    let [x0, y0, w, h] = region;
    let k = 300.0 / dpi as f64;
    RgbImage::from_fn((w as f64 / k).round() as u32, (h as f64 / k).round() as u32, |x, y| {
        let (px, py) = ((x as f64 * k) as u32 + x0, (y as f64 * k) as u32 + y0);
        let c = if px < 300 && py < 300 {
            [220, 30, 40]
        } else if px > 2250 && py < 300 {
            [20, 140, 60]
        } else if px < 300 && py > 3208 {
            [30, 70, 200]
        } else if (400..2100).contains(&px) && (500..3000).contains(&py) && py % 120 < 26 && (px * 7 + py / 120 * 311) % 1700 > 160 {
            [40, 40, 48]
        } else {
            [250, 249, 246]
        };
        image::Rgb(c)
    })
}

pub fn serve(c: &mut TcpStream, s: &Arc<Shared>, method: &str, path: &str, body: &mut dyn Read) -> std::io::Result<()> {
    if !s.lock().cfg.scanner {
        return reply(c, "404 Not Found", "text/plain", "", b"");
    }
    let ns = r#"xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm""#;
    match (method, path) {
        ("GET", "/eSCL/ScannerCapabilities") => {
            let res: String = [75, 150, 300, 600].map(|r| format!("<scan:DiscreteResolution><scan:XResolution>{r}</scan:XResolution><scan:YResolution>{r}</scan:YResolution></scan:DiscreteResolution>")).concat();
            let x = format!(r#"<?xml version="1.0" encoding="UTF-8"?><scan:ScannerCapabilities {ns}><pwg:Version>2.63</pwg:Version><pwg:MakeAndModel>Simulatore Inko</pwg:MakeAndModel><scan:Platen><scan:PlatenInputCaps><scan:MinWidth>16</scan:MinWidth><scan:MaxWidth>2550</scan:MaxWidth><scan:MinHeight>16</scan:MinHeight><scan:MaxHeight>3508</scan:MaxHeight><scan:MaxScanRegions>1</scan:MaxScanRegions><scan:SettingProfiles><scan:SettingProfile><scan:ColorModes><scan:ColorMode>Grayscale8</scan:ColorMode><scan:ColorMode>RGB24</scan:ColorMode></scan:ColorModes><scan:DocumentFormats><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt></scan:DocumentFormats><scan:SupportedResolutions><scan:DiscreteResolutions>{res}</scan:DiscreteResolutions></scan:SupportedResolutions></scan:SettingProfile></scan:SettingProfiles></scan:PlatenInputCaps></scan:Platen></scan:ScannerCapabilities>"#);
            reply(c, "200 OK", "text/xml", "", x.as_bytes())
        }
        ("GET", "/eSCL/ScannerStatus") => {
            let x = format!(r#"<?xml version="1.0" encoding="UTF-8"?><scan:ScannerStatus {ns}><pwg:Version>2.63</pwg:Version><pwg:State>Idle</pwg:State></scan:ScannerStatus>"#);
            reply(c, "200 OK", "text/xml", "", x.as_bytes())
        }
        ("POST", "/eSCL/ScanJobs") => {
            let mut x = String::new();
            body.read_to_string(&mut x)?;
            let n = |f: &str, d: u32| field(&x, f).and_then(|v| v.parse().ok()).unwrap_or(d);
            if well_formed(&x).is_err() || n("XResolution", 0) == 0 {
                return reply(c, "409 Conflict", "text/plain", "", b"");
            }
            let mut st = s.lock();
            let id = format!("scan-{}", st.scans.len() + 1);
            let job = ScanJob {
                dpi: n("XResolution", 300), gray: field(&x, "ColorMode").is_some_and(|m| m.starts_with("Gray")),
                region: [n("XOffset", 0), n("YOffset", 0), n("Width", 2550), n("Height", 3508)], done: false,
            };
            st.scans.insert(id.clone(), job);
            drop(st);
            reply(c, "201 Created", "text/plain", &format!("Location: http://{}/eSCL/ScanJobs/{id}\r\n", c.local_addr()?), b"")
        }
        ("GET", p) if p.ends_with("/NextDocument") => {
            let id = p.trim_start_matches("/eSCL/ScanJobs/").trim_end_matches("/NextDocument").to_string();
            let mut st = s.lock();
            // Le prime richieste trovano la lampada ancora fredda, come capita davvero.
            if st.scan_busy > 0 {
                st.scan_busy -= 1;
                drop(st);
                return reply(c, "503 Service Unavailable", "text/plain", "", b"");
            }
            let Some(j) = st.scans.get_mut(&id).filter(|j| !j.done) else {
                drop(st);
                return reply(c, "404 Not Found", "text/plain", "", b"");
            };
            j.done = true;
            let (dpi, gray, region) = (j.dpi, j.gray, j.region);
            drop(st);
            let img = image::DynamicImage::from(test_page(dpi, region));
            let mut o = std::io::Cursor::new(vec![]);
            let img = if gray { img.into_luma8().into() } else { img };
            img.write_to(&mut o, image::ImageFormat::Jpeg).map_err(std::io::Error::other)?;
            // Trasferimento a pezzi, come fanno gli scanner veri.
            write!(c, "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")?;
            for part in o.get_ref().chunks(32 * 1024) {
                write!(c, "{:x}\r\n", part.len())?;
                c.write_all(part)?;
                c.write_all(b"\r\n")?;
            }
            c.write_all(b"0\r\n\r\n")
        }
        ("DELETE", _) => reply(c, "200 OK", "text/plain", "", b""),
        _ => reply(c, "404 Not Found", "text/plain", "", b""),
    }
}

/// Controllo minimo: l'XML dev'essere ben annidato.
fn well_formed(x: &str) -> Result<(), ()> {
    let mut stack = vec![];
    for t in x.split('<').skip(1) {
        let t = &t[..t.find('>').ok_or(())?];
        if t.starts_with('?') || t.ends_with('/') {
        } else if let Some(n) = t.strip_prefix('/') {
            if stack.pop() != Some(n) {
                return Err(());
            }
        } else {
            stack.push(t.split_whitespace().next().ok_or(())?);
        }
    }
    if stack.is_empty() { Ok(()) } else { Err(()) }
}
