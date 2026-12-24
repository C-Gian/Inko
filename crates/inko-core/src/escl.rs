//! Scansione dal piano di vetro con eSCL (il protocollo di AirScan e Mopria Scan).

use std::net::IpAddr;
use std::time::{Duration, Instant};

use roxmltree::{Document, Node};
use serde::Serialize;

use crate::http::{self, Endpoint, HttpError, Response, Stall};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanCaps {
    pub dpis: Vec<u32>,
    pub color: bool,
    pub gray: bool,
    /// Area massima in trecentesimi di pollice.
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScanError {
    Unreachable,
    Busy,
    Cancelled,
    Unsupported,
    Failed,
}

pub struct Scanned {
    pub jpeg: Vec<u8>,
}

fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.descendants().find(|d| d.is_element() && d.tag_name().name() == name)
}

fn number(n: Node, name: &str) -> Option<u32> {
    child(n, name)?.text()?.trim().parse().ok()
}

pub fn parse_caps(xml: &str) -> Option<ScanCaps> {
    let doc = Document::parse(xml).ok()?;
    let platen = child(doc.root_element(), "PlatenInputCaps")?;
    let mut dpis: Vec<u32> = platen.descendants().filter(|n| n.tag_name().name() == "DiscreteResolution")
        .filter_map(|r| number(r, "XResolution").filter(|x| Some(*x) == number(r, "YResolution"))).collect();
    if dpis.is_empty() {
        // Intervallo continuo: si offrono i valori usuali che ci stanno dentro.
        if let Some(r) = child(platen, "XResolutionRange") {
            let (lo, hi) = (number(r, "Min")?, number(r, "Max")?);
            dpis = [75, 100, 150, 200, 300, 600].into_iter().filter(|d| (lo..=hi).contains(d)).collect();
        }
    }
    dpis.sort();
    dpis.dedup();
    let modes: Vec<&str> = platen.descendants().filter(|n| n.tag_name().name() == "ColorMode").filter_map(|n| n.text()).map(str::trim).collect();
    let jpeg = platen.descendants().filter(|n| n.tag_name().name().starts_with("DocumentFormat")).any(|n| n.text().map(str::trim) == Some("image/jpeg"));
    let c = ScanCaps {
        dpis,
        color: modes.contains(&"RGB24"),
        gray: modes.contains(&"Grayscale8"),
        width: number(platen, "MaxWidth")?,
        height: number(platen, "MaxHeight")?,
    };
    (jpeg && !c.dpis.is_empty() && (c.color || c.gray)).then_some(c)
}

pub fn caps(ep: &Endpoint) -> Result<ScanCaps, ScanError> {
    let r = get(ep, &format!("{}/ScannerCapabilities", ep.path), Duration::from_secs(8)).map_err(|_| ScanError::Unreachable)?;
    if r.status != 200 {
        return Err(ScanError::Unsupported);
    }
    parse_caps(&String::from_utf8_lossy(&r.body)).ok_or(ScanError::Unsupported)
}

fn get(ep: &Endpoint, path: &str, timeout: Duration) -> Result<Response, HttpError> {
    http::simple(ep, "GET", path, "", b"", timeout)
}

/// Cerca uno scanner su un indirizzo aggiunto a mano.
pub fn probe(ip: IpAddr, ipp_port: u16) -> Option<Endpoint> {
    let mut ports = vec![(80, false), (443, true), (ipp_port, false), (8080, false)];
    ports.dedup();
    ports.into_iter().map(|(port, tls)| Endpoint { ip, port, tls, path: "/eSCL".into() }).find(|ep| caps(ep).is_ok())
}

pub struct Settings {
    pub dpi: u32,
    pub color: bool,
    pub caps: ScanCaps,
}

fn request_xml(s: &Settings) -> String {
    let mode = if s.color && s.caps.color || !s.caps.gray { "RGB24" } else { "Grayscale8" };
    // Il piano intero, ma non oltre l'A4: di più sarebbe solo il bordo del vetro.
    let (w, h) = (s.caps.width.min(2550), s.caps.height.min(3508));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<scan:ScanSettings xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm"><pwg:Version>2.0</pwg:Version><scan:Intent>Document</scan:Intent><pwg:ScanRegions><pwg:ScanRegion><pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits><pwg:Height>{h}</pwg:Height><pwg:Width>{w}</pwg:Width><pwg:XOffset>0</pwg:XOffset><pwg:YOffset>0</pwg:YOffset></pwg:ScanRegion></pwg:ScanRegions><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt><pwg:InputSource>Platen</pwg:InputSource><scan:XResolution>{0}</scan:XResolution><scan:YResolution>{0}</scan:YResolution><scan:ColorMode>{mode}</scan:ColorMode></scan:ScanSettings>"#,
        s.dpi
    )
}

/// Esegue una scansione e restituisce il JPEG.
pub fn scan(ep: &Endpoint, s: &Settings, cancelled: &dyn Fn() -> bool) -> Result<Scanned, ScanError> {
    let start = Instant::now();
    let xml = request_xml(s);
    let location = loop {
        if cancelled() {
            return Err(ScanError::Cancelled);
        }
        let r = http::simple(ep, "POST", &format!("{}/ScanJobs", ep.path), "text/xml", xml.as_bytes(), Duration::from_secs(30))
            .map_err(|_| ScanError::Unreachable)?;
        match r.status {
            201 | 200 => break r.header("location").map(String::from).ok_or(ScanError::Failed)?,
            // Occupato: di solito sta finendo una stampa o si sta scaldando.
            503 | 409 if start.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_secs(1)),
            503 => return Err(ScanError::Busy),
            s => {
                crate::log::warn(&format!("scanner: HTTP {s} alla richiesta"));
                return Err(ScanError::Failed);
            }
        }
    };
    // Location può essere assoluta o relativa: conta solo il percorso, l'indirizzo lo conosciamo già.
    let path = match location.split_once("://") {
        Some((_, rest)) => &rest[rest.find('/').unwrap_or(rest.len())..],
        None => &location,
    }.trim_end_matches('/').to_string();
    let delete = || {
        let _ = http::simple(ep, "DELETE", &path, "", b"", Duration::from_secs(5));
    };
    let start = Instant::now();
    loop {
        if cancelled() {
            delete();
            return Err(ScanError::Cancelled);
        }
        let r = http::send(ep, http::Request {
            method: "GET", path: &format!("{path}/NextDocument"), content_type: "", head: b"", body: None,
            timeout: Duration::from_secs(120), cancelled, progress: &mut |_| {}, on_stall: &mut |_| Stall::GiveUp,
        });
        match r {
            Ok(r) if r.status == 200 && r.body.starts_with(&[0xFF, 0xD8]) => {
                delete();
                return Ok(Scanned { jpeg: r.body });
            }
            // Non ancora pronta.
            Ok(r) if matches!(r.status, 503 | 202) && start.elapsed() < Duration::from_secs(90) => std::thread::sleep(Duration::from_millis(700)),
            Ok(r) => {
                crate::log::warn(&format!("scanner: HTTP {} alla consegna", r.status));
                delete();
                return Err(ScanError::Failed);
            }
            Err(HttpError::Cancelled) => {
                delete();
                return Err(ScanError::Cancelled);
            }
            Err(e) => {
                crate::log::warn(&format!("scanner: {e}"));
                return Err(ScanError::Unreachable);
            }
        }
    }
}
