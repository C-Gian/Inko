//! Strada di riserva: stampa attraverso lo spooler di Windows. Si compila e si prova solo lì.
#![cfg(windows)]
mod comune;
use comune::*;

use inko_core::caps::Caps;
use inko_core::doc::{Document, Fit, Orient, Sheet};
use inko_core::spool::{plan, render_side, Job, Options, Side};
use inko_core::system;
use std::process::Command;

fn powershell(s: &str) -> bool {
    Command::new("powershell").args(["-NoProfile", "-Command", s]).status().is_ok_and(|s| s.success())
}

/// Consegna a "Microsoft Print to PDF" scrivendo su file, poi rilegge il PDF: pagine, colori, posizione, copie.
#[test]
fn spooler_verso_pdf() {
    let name = "Microsoft Print to PDF";
    let Some((caps, _)) = system::query(name) else { return eprintln!("{name} assente: prova saltata") };
    let caps: Caps = caps;
    assert!(caps.color && caps.media.iter().any(|m| m.label == "A4"), "{:?}", caps.media);
    assert!(!system::list().iter().any(|p| p.name == name), "le stampanti finte non vanno mostrate");
    let d = dir("spooler");
    let doc = pdf_doc(&d, 2);
    let media = caps.media.iter().find(|m| m.label == "A4").unwrap();
    let o = Options { copies: 2, ..Default::default() };
    let sides = &plan(&[0, 1], &o, false)[0];
    let out = d.join("uscita.pdf");
    let n = system::deliver(name, &Job { doc: &doc, caps: &caps, media, options: &o, sides }, out.to_str(), &|| false, &mut |_| {}).map(|_| ());
    assert!(n.is_ok(), "{:?}", n.err());
    wait("file pronto", 40, || Document::open(&[&out], None).is_ok_and(|d| d.page_count() == 4));
    let back = Document::open(&[&out], None).unwrap();
    let sheet = Sheet::new(&inko_core::caps::Media { margins: [0; 4], ..media.clone() }, false, 72.0);
    for p in 0..4 {
        let mut rgb = vec![];
        let o = Options { fit: Fit::Actual, orient: Orient::Auto, ..Default::default() };
        render_side(&back, Side::page(p), &sheet, &o, (false, false), &mut |b, _| {
            rgb.extend_from_slice(b);
            Ok(())
        }).unwrap();
        let i = image::RgbImage::from_raw(sheet.width, sheet.height, rgb).unwrap();
        assert!(close(i.get_pixel(150, 150).0, COLORS[p % 2], 12), "pagina {p}: {:?}", i.get_pixel(150, 150));
        assert!(close(i.get_pixel(300, 300).0, [255; 3], 4));
        let b = ink_box(&i);
        assert!((b[0] as i32 - 100).abs() < 6 && (b[1] as i32 - 100).abs() < 6, "posizione {b:?}");
    }
}

/// Lavoro intero su una stampante installata, dal motore: scelta della strada, coda, conclusione.
#[test]
fn stampante_installata() {
    let d = dir("installata");
    // Una stampante di rete vecchio stile: riceve i dati già pronti su una porta TCP. Qui dietro c'è la prova.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let got = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let sink = got.clone();
    std::thread::spawn(move || for c in l.incoming().flatten() {
        let mut b = vec![];
        let _ = std::io::Read::read_to_end(&mut { c }, &mut b);
        sink.lock().unwrap().extend(b);
    });
    let name = "Inko prova PCL";
    let setup = format!("$ErrorActionPreference='Stop'; Add-PrinterDriver -Name 'Microsoft PCL6 Class Driver'; Add-PrinterPort -Name 'InkoProva' -PrinterHostAddress 127.0.0.1 -PortNumber {port}; Add-Printer -Name '{name}' -DriverName 'Microsoft PCL6 Class Driver' -PortName 'InkoProva'");
    if !powershell(&setup) {
        return eprintln!("impossibile installare la stampante di prova: prova saltata");
    }
    let e = engine(&d, true);
    wait("trovata tra quelle di Windows", 40, || snap(&e)["devices"].as_array().unwrap().iter().any(|x| x["name"] == name));
    let id = snap(&e)["devices"].as_array().unwrap().iter().find(|x| x["name"] == name).unwrap()["id"].as_str().unwrap().to_string();
    e.select(&id);
    wait("capacità", 20, || snap(&e)["devices"].as_array().unwrap().iter().any(|x| x["id"] == id.as_str() && x["caps"].is_object()));
    let j = e.print(pdf_doc(&d, 3), "x", Options::default()).unwrap();
    wait_phase(&e, j, "done", 60);
    assert_eq!(job(&e, j)["total"], 3);
    wait("dati di stampa", 20, || got.lock().unwrap().len() > 2000);
    let b = got.lock().unwrap().clone();
    assert!(b.windows(9).any(|w| w == b"HP-PCL XL"), "atteso PCL XL");
    assert!(powershell(&format!("Remove-Printer -Name '{name}'")));
}
