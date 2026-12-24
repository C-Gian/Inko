//! Stampanti installate in Windows, tramite GDI e lo spooler.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Printing::*;
use windows::Win32::Storage::Xps::*;

use crate::caps::{media_label, Caps, Media, Status, StatusKind};
use crate::doc::Sheet;
use crate::jobs::{Ctx, End, Phase};
use crate::log;
use crate::spool::{band_height, render_side, Job, Quality, SpoolError};
use crate::system::Installed;

struct Printer(PRINTER_HANDLE);
impl Printer {
    fn open(name: &str) -> Option<Printer> {
        let n = HSTRING::from(name);
        let mut h = PRINTER_HANDLE::default();
        let d = PRINTER_DEFAULTSW { pDatatype: PWSTR::null(), pDevMode: std::ptr::null_mut(), DesiredAccess: PRINTER_ACCESS_USE };
        unsafe { OpenPrinterW(PCWSTR(n.as_ptr()), &mut h, Some(&d)) }.ok()?;
        Some(Printer(h))
    }
}
impl Drop for Printer {
    fn drop(&mut self) {
        let _ = unsafe { ClosePrinter(self.0) };
    }
}

struct Dc(HDC);
impl Drop for Dc {
    fn drop(&mut self) {
        let _ = unsafe { DeleteDC(self.0) };
    }
}

fn text(p: PWSTR) -> String {
    if p.is_null() { String::new() } else { unsafe { p.to_string() }.unwrap_or_default() }
}

/// Memoria allineata per le strutture a lunghezza variabile dello spooler.
fn buffer(bytes: u32) -> Vec<u64> {
    vec![0u64; bytes as usize / 8 + 1]
}
fn bytes_of(v: &mut [u64]) -> &mut [u8] {
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), v.len() * 8) }
}

/// Stampanti virtuali che chiedono dove salvare un file: non portano nulla sulla carta.
fn is_virtual(driver: &str, port: &str) -> bool {
    let (d, p) = (driver.to_lowercase(), port.to_lowercase());
    p == "portprompt:" || p == "nul:" || p == "file:" || p.starts_with("shrfax") || p.starts_with("microsoft.office")
        || ["fax", "xps document", "print to pdf", "onenote", "pdf printer", "pdfcreator", "anydesk"].iter().any(|k| d.contains(k))
}

pub fn list() -> Vec<Installed> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut need, mut count) = (0, 0);
    unsafe {
        let _ = EnumPrintersW(flags, PCWSTR::null(), 2, None, &mut need, &mut count);
        if need == 0 {
            return vec![];
        }
        let mut buf = buffer(need);
        if EnumPrintersW(flags, PCWSTR::null(), 2, Some(bytes_of(&mut buf)), &mut need, &mut count).is_err() {
            return vec![];
        }
        std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_2W, count as usize).iter()
            .map(|p| Installed { name: text(p.pPrinterName), driver: text(p.pDriverName), port: text(p.pPortName), location: text(p.pLocation) })
            .filter(|p| !p.name.is_empty() && !is_virtual(&p.driver, &p.port))
            .collect()
    }
}

fn with_info<R>(p: &Printer, f: impl FnOnce(&PRINTER_INFO_2W) -> R) -> Option<R> {
    let mut need = 0;
    unsafe {
        let _ = GetPrinterW(p.0, 2, None, &mut need);
        if need == 0 {
            return None;
        }
        let mut buf = buffer(need);
        GetPrinterW(p.0, 2, Some(bytes_of(&mut buf)), &mut need).ok()?;
        Some(f(&*(buf.as_ptr() as *const PRINTER_INFO_2W)))
    }
}

fn status(p: &Printer) -> Status {
    let (bits, attrs) = with_info(p, |i| (i.Status, i.Attributes)).unwrap_or((0, 0));
    let on = |b: u32| bits & b != 0;
    if attrs & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0 || on(PRINTER_STATUS_OFFLINE) || on(PRINTER_STATUS_NOT_AVAILABLE) {
        return Status::of(StatusKind::Unreachable);
    }
    let table = [
        (PRINTER_STATUS_PAPER_OUT, "media-empty"), (PRINTER_STATUS_PAPER_JAM, "media-jam"), (PRINTER_STATUS_DOOR_OPEN, "cover-open"),
        (PRINTER_STATUS_NO_TONER, "ink-empty"), (PRINTER_STATUS_OUTPUT_BIN_FULL, "output-full"), (PRINTER_STATUS_PAUSED, "paused"),
        (PRINTER_STATUS_PAPER_PROBLEM, "media-empty"), (PRINTER_STATUS_USER_INTERVENTION, "other"), (PRINTER_STATUS_ERROR, "other"),
    ];
    let mut s = Status::of(StatusKind::Ready);
    s.reasons = table.iter().filter(|t| on(t.0)).map(|t| t.1.to_string()).collect();
    s.reasons.dedup();
    if s.reasons.len() > 1 {
        s.reasons.retain(|r| r != "other");
    }
    if on(PRINTER_STATUS_TONER_LOW) {
        s.notices.push("ink-low".into());
    }
    s.kind = if !s.reasons.is_empty() { StatusKind::Attention }
        else if on(PRINTER_STATUS_PRINTING) || on(PRINTER_STATUS_PROCESSING) || on(PRINTER_STATUS_BUSY) { StatusKind::Printing }
        else { StatusKind::Ready };
    s
}

/// Impostazioni predefinite dell'utente per questa stampante.
fn devmode(p: &Printer, name: &HSTRING) -> Option<Vec<u64>> {
    unsafe {
        let n = DocumentPropertiesW(None, p.0, PCWSTR(name.as_ptr()), None, None, 0);
        if n <= 0 {
            return None;
        }
        let mut b = buffer(n as u32);
        (DocumentPropertiesW(None, p.0, PCWSTR(name.as_ptr()), Some(b.as_mut_ptr().cast()), None, DM_OUT_BUFFER.0) > 0).then_some(b)
    }
}

unsafe fn capability(name: &HSTRING, what: PRINTER_DEVICE_CAPABILITIES, out: Option<PWSTR>) -> i32 {
    DeviceCapabilitiesW(PCWSTR(name.as_ptr()), PCWSTR::null(), what, out, None)
}

fn capability_list<T: Clone + Default>(name: &HSTRING, what: PRINTER_DEVICE_CAPABILITIES, per_item: usize) -> Vec<T> {
    unsafe {
        let n = capability(name, what, None);
        if n <= 0 {
            return vec![];
        }
        let mut v = vec![T::default(); n as usize * per_item];
        let got = capability(name, what, Some(PWSTR(v.as_mut_ptr().cast())));
        v.truncate(got.max(0) as usize * per_item);
        v
    }
}

/// Foglio fisico e margini del contesto, in pixel della stampante.
struct Geometry {
    dpi: (i32, i32),
    phys: (i32, i32),
    offset: (i32, i32),
    area: (i32, i32),
}

fn geometry(dc: &Dc) -> Geometry {
    let g = |i| unsafe { GetDeviceCaps(Some(dc.0), i) };
    Geometry {
        dpi: (g(LOGPIXELSX).max(1), g(LOGPIXELSY).max(1)),
        phys: (g(PHYSICALWIDTH).max(1), g(PHYSICALHEIGHT).max(1)),
        offset: (g(PHYSICALOFFSETX).max(0), g(PHYSICALOFFSETY).max(0)),
        area: (g(HORZRES).max(1), g(VERTRES).max(1)),
    }
}

impl Geometry {
    /// Margini in centesimi di millimetro: alto, destra, basso, sinistra.
    fn margins(&self) -> [i32; 4] {
        let x = |v: i32| (v.max(0) as f64 * 2540.0 / self.dpi.0 as f64).round() as i32;
        let y = |v: i32| (v.max(0) as f64 * 2540.0 / self.dpi.1 as f64).round() as i32;
        [y(self.offset.1), x(self.phys.0 - self.offset.0 - self.area.0), y(self.phys.1 - self.offset.1 - self.area.1), x(self.offset.0)]
    }
}

pub fn query(name: &str) -> Option<(Caps, Status)> {
    let p = Printer::open(name)?;
    let h = HSTRING::from(name);
    let dm = devmode(&p, &h)?;
    let mode = unsafe { &*(dm.as_ptr() as *const DEVMODEW) };
    let margins = unsafe {
        let ic = Dc(CreateICW(windows::core::w!("WINSPOOL"), PCWSTR(h.as_ptr()), PCWSTR::null(), Some(mode)));
        if ic.0.is_invalid() { [423; 4] } else { geometry(&ic).margins() }
    };
    let ids: Vec<u16> = capability_list(&h, DC_PAPERS, 1);
    let sizes: Vec<[i32; 2]> = capability_list(&h, DC_PAPERSIZE, 1);
    let mut media: Vec<Media> = vec![];
    for (id, [w, hh]) in ids.iter().zip(&sizes) {
        // Decimi di millimetro; si scartano formati ruotati, doppioni e misure assurde.
        let (w, hh) = (w * 10, hh * 10);
        if w <= 0 || w > hh || hh > 50000 || media.iter().any(|m| (m.width - w).abs() < 50 && (m.height - hh).abs() < 50) {
            continue;
        }
        media.push(Media { key: format!("sistema:{id}"), label: media_label("", w, hh), width: w, height: hh, margins, borderless: false });
    }
    media.sort_by_key(|m| match m.label.as_str() { "A4" => 0, "A5" => 1, "Foto 10 × 15" => 2, "Letter" => 3, _ => 9 });
    let cap = |c| unsafe { capability(&h, c, None) };
    let caps = Caps {
        model: with_info(&p, |i| text(i.pDriverName)).unwrap_or_default(),
        name: name.into(),
        color: cap(DC_COLORDEVICE) == 1,
        duplex: cap(DC_DUPLEX) == 1,
        media_default: format!("sistema:{}", unsafe { mode.Anonymous1.Anonymous1.dmPaperSize }),
        media,
        qualities: vec![3, 4, 5],
        copies_max: 99,
        // Qui è Windows a parlare con la stampante: si può sempre stampare.
        pdf: true,
        ..Default::default()
    };
    Some((caps, status(&p)))
}

fn spool_job<R>(p: &Printer, id: u32, f: impl FnOnce(&JOB_INFO_2W) -> R) -> Option<R> {
    let mut need = 0;
    unsafe {
        let _ = GetJobW(p.0, id, 2, None, &mut need);
        if need == 0 {
            return None;
        }
        let mut buf = buffer(need);
        GetJobW(p.0, id, 2, Some(bytes_of(&mut buf)), &mut need).as_bool().then(|| f(&*(buf.as_ptr() as *const JOB_INFO_2W)))
    }
}

pub struct Sent {
    pub id: u32,
}

/// Disegna e consegna le facciate allo spooler di Windows.
pub fn deliver(name: &str, job: &Job, output: Option<&str>, cancelled: &dyn Fn() -> bool, progress: &mut dyn FnMut(usize)) -> Result<Sent, SpoolError> {
    let fail = |s: &str| SpoolError::Io(std::io::Error::other(s.to_string()));
    let p = Printer::open(name).ok_or_else(|| fail("stampante di sistema non disponibile"))?;
    let h = HSTRING::from(name);
    let mut dm = devmode(&p, &h).ok_or_else(|| fail("impostazioni non disponibili"))?;
    let o = job.options;
    unsafe {
        let m = &mut *(dm.as_mut_ptr() as *mut DEVMODEW);
        m.dmFields |= DM_ORIENTATION | DM_PAPERSIZE | DM_COLOR | DM_COPIES | DM_PRINTQUALITY | DM_DUPLEX;
        let a = &mut m.Anonymous1.Anonymous1;
        a.dmOrientation = 1; // sempre verticale: la rotazione la fa Inko, come nell'anteprima
        if let Some(id) = job.media.key.strip_prefix("sistema:").and_then(|v| v.parse().ok()) {
            a.dmPaperSize = id;
        }
        a.dmCopies = 1;
        a.dmPrintQuality = match o.quality { Quality::Draft => -1, Quality::Normal => -3, Quality::High => -4 };
        m.dmColor = if o.color { DMCOLOR_COLOR } else { DMCOLOR_MONOCHROME };
        m.dmDuplex = match job.duplex() {
            crate::raster::Duplex::Off => DMDUP_SIMPLEX,
            crate::raster::Duplex::LongEdge => DMDUP_VERTICAL,
            crate::raster::Duplex::ShortEdge => DMDUP_HORIZONTAL,
        };
        // Il driver controlla e completa le scelte.
        let ptr = dm.as_mut_ptr() as *mut DEVMODEW;
        DocumentPropertiesW(None, p.0, PCWSTR(h.as_ptr()), Some(ptr), Some(ptr), (DM_IN_BUFFER | DM_OUT_BUFFER).0);
        let dc = Dc(CreateDCW(windows::core::w!("WINSPOOL"), PCWSTR(h.as_ptr()), PCWSTR::null(), Some(ptr)));
        if dc.0.is_invalid() {
            return Err(fail("contesto di stampa non disponibile"));
        }
        let g = geometry(&dc);
        // Oltre i 300-600 punti il driver ingrandisce da sé: niente lavoro inutile.
        let limit = if o.quality == Quality::High { 600.0 } else { 300.0 };
        let dpi = (g.dpi.1.min(g.dpi.0) as f64).min(limit);
        let (kx, ky) = (g.dpi.0 as f64 / dpi, g.dpi.1 as f64 / dpi);
        let real = Media {
            width: (g.phys.0 as f64 * 2540.0 / g.dpi.0 as f64).round() as i32,
            height: (g.phys.1 as f64 * 2540.0 / g.dpi.1 as f64).round() as i32,
            margins: g.margins(), ..job.media.clone()
        };
        let sheet = Sheet::new(&real, false, dpi);
        SetStretchBltMode(dc.0, HALFTONE);

        let title = HSTRING::from("Inko");
        let out = output.map(HSTRING::from);
        let info = DOCINFOW {
            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(title.as_ptr()),
            lpszOutput: out.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())),
            ..Default::default()
        };
        let id = StartDocW(dc.0, &info);
        if id <= 0 {
            return Err(fail("lo spooler ha rifiutato il lavoro"));
        }
        let mut draw = || -> Result<(), SpoolError> {
            for (n, &side) in job.sides.iter().enumerate() {
                if cancelled() {
                    return Err(SpoolError::Cancelled);
                }
                if StartPage(dc.0) <= 0 {
                    return Err(fail("pagina rifiutata"));
                }
                let mut y = 0u32;
                let stride = (sheet.width as usize * 3).div_ceil(4) * 4;
                let mut dib = Vec::with_capacity(stride * band_height(sheet.width) as usize);
                render_side(job.doc, side, &sheet, o, (false, false), &mut |rgb, rows| {
                    if cancelled() {
                        return Err(SpoolError::Cancelled);
                    }
                    if side.page.is_none() {
                        return Ok(());
                    }
                    dib.clear();
                    for r in rgb.chunks_exact(sheet.width as usize * 3) {
                        for px in r.chunks_exact(3) {
                            if o.color {
                                dib.extend([px[2], px[1], px[0]]);
                            } else {
                                let l = crate::raster::to_gray(px)[0];
                                dib.extend([l, l, l]);
                            }
                        }
                        dib.resize(dib.len().div_ceil(stride) * stride, 0);
                    }
                    let mut bi = BITMAPINFO::default();
                    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                    bi.bmiHeader.biWidth = sheet.width as i32;
                    bi.bmiHeader.biHeight = -(rows as i32); // dall'alto in basso
                    bi.bmiHeader.biPlanes = 1;
                    bi.bmiHeader.biBitCount = 24;
                    let (y0, y1) = ((y as f64 * ky).round() as i32, ((y + rows) as f64 * ky).round() as i32);
                    let w = (sheet.width as f64 * kx).round() as i32;
                    let r = StretchDIBits(
                        dc.0, -g.offset.0, y0 - g.offset.1, w, y1 - y0, 0, 0, sheet.width as i32, rows as i32,
                        Some(dib.as_ptr().cast()), &bi, DIB_RGB_COLORS, SRCCOPY,
                    );
                    y += rows;
                    if r == 0 || r == -1 { Err(fail("disegno rifiutato dal driver")) } else { Ok(()) }
                })?;
                if EndPage(dc.0) <= 0 {
                    return Err(fail("pagina non accettata"));
                }
                progress(n + 1);
            }
            Ok(())
        };
        if let Err(e) = draw() {
            AbortDoc(dc.0);
            return Err(e);
        }
        if EndDoc(dc.0) <= 0 {
            return Err(fail("il lavoro non è stato consegnato"));
        }
        Ok(Sent { id: id as u32 })
    }
}

pub fn print(c: &Ctx, name: &str, job: &Job, before: usize, total: usize) -> End {
    c.set(Phase::Printing, |_| {});
    let drawn = AtomicU32::new(0);
    let sent = deliver(name, job, None, &|| c.cancelled(), &mut |n| {
        drawn.store(n as u32, Ordering::Relaxed);
        // Consegnato allo spooler, non ancora stampato: l'avanzamento resta sotto la metà.
        c.set(Phase::Printing, |j| j.progress = j.progress.max((before as f32 + n as f32 * 0.4) / total as f32));
    });
    let id = match sent {
        Ok(s) => s.id,
        Err(SpoolError::Cancelled) => return End::Canceled,
        Err(SpoolError::Doc(e)) => {
            log::warn(&format!("disegno: {e:?}"));
            return End::Failed("document");
        }
        Err(SpoolError::Io(e)) => {
            log::warn(&format!("sistema di stampa: {e}"));
            return End::Failed("rejected");
        }
    };
    let Some(p) = Printer::open(name) else { return End::Uncertain("lost") };
    let sides = job.sides.len();
    let (mut asked, mut seen) = (None, 0);
    loop {
        if c.cancelled() && asked.is_none() {
            asked = Some(Instant::now());
            let _ = unsafe { SetJobW(p.0, id, 0, None, JOB_CONTROL_DELETE) };
        }
        let Some((bits, pages)) = spool_job(&p, id, |j| (j.Status, j.PagesPrinted)) else {
            // Sparito dalla coda: Windows lo toglie quando la stampante ha ricevuto tutto.
            return if c.cancelled() { End::Canceled } else { End::Done };
        };
        if bits != seen {
            log::info(&format!("lavoro nella coda di Windows: stato {bits:#x}, pagine {pages}"));
            seen = bits;
        }
        let on = |b: u32| bits & b != 0;
        if on(JOB_STATUS_PRINTED) || on(JOB_STATUS_COMPLETE) {
            return End::Done;
        }
        if asked.is_some_and(|t| t.elapsed() > Duration::from_secs(30)) {
            return End::Uncertain("cancel");
        }
        let st = status(&p);
        let frac = (pages.min(sides as u32) as f32 / sides as f32) * 0.6 + 0.4;
        let phase = if on(JOB_STATUS_OFFLINE) || st.kind == StatusKind::Unreachable {
            (Phase::Paused, vec!["offline".to_string()])
        } else if on(JOB_STATUS_PAPEROUT) {
            (Phase::Paused, vec!["media-empty".to_string()])
        } else if on(JOB_STATUS_ERROR) || on(JOB_STATUS_USER_INTERVENTION) || on(JOB_STATUS_BLOCKED_DEVQ) || st.kind == StatusKind::Attention {
            (Phase::Paused, if st.reasons.is_empty() { vec!["other".to_string()] } else { st.reasons })
        } else {
            (Phase::Printing, vec![])
        };
        c.set(phase.0, |j| {
            j.reasons = phase.1;
            j.progress = j.progress.max((before as f32 + sides as f32 * frac) / total as f32).min(0.99);
            j.done = j.done.max(before as u32 + pages.min(sides as u32));
        });
        std::thread::sleep(Duration::from_millis(400));
    }
}
