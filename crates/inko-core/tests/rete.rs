//! Ricerca in rete, cambio di indirizzo, scansione, aggiornamenti e altri formati di documento.
mod comune;
use comune::*;

use inko_core::escl::ScanError;
use inko_core::scan::{acquire, ScanQuality, Scanner, Session};
use inko_core::spool::Options;
use inko_core::update::{Source, Update, UpdateError};
use inko_sim::{Config, Sim};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener};
use std::time::Duration;

fn lan_ip() -> Option<IpAddr> {
    inko_core::mdns::local_ipv4().first().map(|a| IpAddr::from(*a))
}

#[test]
fn trovata_da_sola_e_ritrovata_se_cambia_indirizzo() {
    std::env::set_var("INKO_ATTESA", "4");
    let Some(ip) = lan_ip() else { return eprintln!("nessuna rete: prova saltata") };
    let d = dir("mdns");
    let uuid = format!("1e2d3c4b-0000-4000-8000-{:012x}", std::process::id());
    let s = Sim::start(Config { ip, announce: true, uuid: uuid.clone(), ..Default::default() }).unwrap();
    let e = engine(&d, true);
    let find = |v: &serde_json::Value| v["devices"].as_array().unwrap().iter().find(|x| x["id"] == uuid.as_str()).cloned();
    wait("scoperta", 20, || find(&snap(&e)).is_some());
    e.select(&uuid);
    wait("pronta", 20, || find(&snap(&e)).unwrap()["status"]["kind"] == "ready");
    wait("scanner abbinato", 40, || find(&snap(&e)).unwrap()["canScan"] == true);
    assert_eq!(snap(&e)["devices"].as_array().unwrap().iter().filter(|x| x["id"] == uuid.as_str()).count(), 1, "nessun doppione");

    let old = s.addr;
    let s = s.move_to(ip, 0).unwrap();
    assert_ne!(old, s.addr);
    wait("persa", 25, || find(&snap(&e)).unwrap()["status"]["kind"] == "unreachable");
    // Windows ricorda gli indirizzi annunciati per due minuti. Le stampanti vere rispondono anche alle domande
    // dirette di Inko, che non passano da lì; il simulatore no, quindi qui si aspetta che Windows dimentichi.
    wait("ritrovata", if cfg!(windows) { 180 } else { 40 }, || find(&snap(&e)).unwrap()["status"]["kind"] == "ready");
    let id = e.print(pdf_doc(&d, 1), "x", Options::default()).unwrap();
    wait_phase(&e, id, "done", 30);
    assert_eq!(s.jobs().len(), 1);

    // Al riavvio la stampante scelta è già lì, senza rifare la ricerca.
    let e2 = engine(&d, false);
    wait("ricordata", 10, || find(&snap(&e2)).is_some_and(|x| x["status"]["kind"] == "ready"));
    assert_eq!(snap(&e2)["selected"], uuid.as_str());
}

/// La domanda diretta, senza il servizio di Windows né la porta riservata: è la via più affidabile.
#[test]
fn risposte_dirette() {
    let Some(ip) = lan_ip() else { return eprintln!("nessuna rete: prova saltata") };
    let s = Sim::start(Config { ip, announce: true, name: "Simulatore Inko diretto".into(), ..Default::default() }).unwrap();
    let found = inko_core::mdns::browse(Duration::from_millis(1500));
    let mine: Vec<_> = found.iter().filter(|f| f.port == s.addr.port() && f.ips.contains(&ip)).map(|f| f.kind.as_str()).collect();
    assert!(mine.contains(&"_ipp._tcp") && mine.contains(&"_uscan._tcp"), "{found:?}");
}

#[test]
fn scanner_non_annunciato() {
    let Some(ip) = lan_ip() else { return eprintln!("nessuna rete: prova saltata") };
    let uuid = format!("1e2d3c4b-0001-4000-8000-{:012x}", std::process::id());
    let _s = Sim::start(Config { ip, announce: true, announce_scanner: false, name: "Simulatore Inko senza annuncio dello scanner".into(), uuid: uuid.clone(), ..Default::default() }).unwrap();
    let e = engine(&dir("scanner"), true);
    wait("scoperta", 20, || snap(&e)["devices"].as_array().unwrap().iter().any(|x| x["id"] == uuid.as_str()));
    e.select(&uuid);
    wait("scanner trovato lo stesso", 40, || snap(&e)["devices"].as_array().unwrap().iter().any(|x| x["id"] == uuid.as_str() && x["canScan"] == true));
}

#[test]
fn indirizzi_sbagliati() {
    let e = engine(&dir("sbagliati"), false);
    let err = |a: &str| serde_json::to_value(e.add_by_address(a).unwrap_err()).unwrap();
    assert_eq!(err(""), "bad-address");
    assert_eq!(err("127.0.0.1:99999"), "bad-address");
    assert_eq!(err("127.0.0.1:1"), "unreachable");
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let _ = c.read(&mut [0; 4096]);
            let _ = c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        }
    });
    assert_eq!(err(&a.to_string()), "not-a-printer");
}

#[test]
fn scansione_completa() {
    let s = Sim::start(Config::default()).unwrap();
    let ep = inko_core::escl::probe(s.addr.ip(), s.addr.port()).expect("scanner");
    let sc = Scanner::Network(ep);
    let (j, dpi) = acquire(&sc, ScanQuality::Fast, true, &|| false).unwrap();
    assert_eq!(dpi, 150);
    let mut ses = Session::new().unwrap();
    let a = ses.add(&j, dpi).unwrap();
    let (j, dpi) = acquire(&sc, ScanQuality::Good, false, &|| false).unwrap();
    let b = ses.add(&j, dpi).unwrap();
    let v = ses.views();
    assert_eq!((v[0].width, v[0].height, v[1].width, v[1].height), (1275, 1754, 2550, 3508));

    // Angoli colorati: verificano verso e ritaglio.
    ses.rotate(a);
    let img = image::load_from_memory(&ses.preview(a, 4000).unwrap()).unwrap().to_rgb8();
    assert_eq!(img.dimensions(), (1754, 1275));
    assert!(close(img.get_pixel(1700, 50).0, [220, 30, 40], 12), "il rosso passa in alto a destra");
    assert!(close(img.get_pixel(50, 50).0, [30, 70, 200], 12), "il blu passa in alto a sinistra");
    ses.crop(a, [0.95, 0.0, 1.0, 0.1]);
    ses.crop(a, [0.5, 0.5, 0.5, 0.5]); // ritaglio nullo: ignorato
    ses.shift(b, -1);

    let d = dir("scan");
    let pdf = d.join("scansione.pdf");
    ses.save_pdf(&pdf).unwrap();
    let doc = inko_core::doc::Document::open(&[&pdf], None).unwrap();
    assert_eq!(doc.page_count(), 2);
    let (w, h) = doc.page_size(0);
    assert!((w - 612.0).abs() < 1.0 && (h - 842.0).abs() < 1.0, "dimensioni reali della pagina: {w} {h}");
    let jpgs = ses.save_jpg(&d.join("foto.jpg")).unwrap();
    assert_eq!(jpgs.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["foto-1.jpg", "foto-2.jpg"]);
    let c = image::open(&jpgs[1]).unwrap().to_rgb8();
    assert!(close(c.get_pixel(c.width() / 2, c.height() / 2).0, [220, 30, 40], 12), "ritagliato l'angolo rosso");

    let cancel = acquire(&sc, ScanQuality::Fast, true, &|| true);
    assert_eq!(cancel.unwrap_err(), ScanError::Cancelled);
    let s2 = Sim::start(Config { scanner: false, ..Default::default() }).unwrap();
    assert!(inko_core::escl::probe(s2.addr.ip(), s2.addr.port()).is_none());
}

fn serve(files: Vec<(String, Vec<u8>)>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let mut b = [0; 4096];
            let n = c.read(&mut b).unwrap_or(0);
            let req = String::from_utf8_lossy(&b[..n]).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("");
            match files.iter().find(|f| f.0 == path) {
                Some((_, d)) => {
                    let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", d.len());
                    let _ = c.write_all(d);
                }
                None => {
                    let _ = c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            }
        }
    });
    base
}

#[test]
fn aggiornamento_verificato() {
    let exe = vec![7u8; 300_000];
    let sha: String = Sha256::digest(&exe).iter().map(|b| format!("{b:02x}")).collect();
    let u = Update { version: "1.2.3".into(), notes: "Novità".into(), file: "Inko-setup.exe".into(), sha256: sha, size: exe.len() as u64 };
    let mut bad = exe.clone();
    bad[1000] = 8;
    let files = |body: Vec<u8>| vec![
        ("/latest/download/aggiornamento.json".to_string(), serde_json::to_vec(&u).unwrap()),
        ("/download/v1.2.3/Inko-setup.exe".to_string(), body),
    ];
    let d = dir("agg");
    let s = Source { base: serve(files(exe.clone())), https_only: false };
    assert_eq!(s.check("1.2.3").unwrap(), None);
    assert_eq!(s.check("1.2.2").unwrap().as_ref(), Some(&u));
    let mut seen = 0;
    let p = s.download(&u, &d.join("a"), &mut |n| seen = n, &|| false).unwrap();
    assert_eq!((std::fs::read(p).unwrap(), seen), (exe.clone(), 300_000));

    let s = Source { base: serve(files(bad)), https_only: false };
    assert_eq!(s.download(&u, &d.join("b"), &mut |_| {}, &|| false).unwrap_err(), UpdateError::Checksum);
    assert!(!d.join("b").exists(), "il file alterato viene cancellato");
    // La vera sorgente rifiuta connessioni non cifrate.
    let s = Source { base: serve(files(exe)), https_only: true };
    assert_eq!(s.check("1.0.0").unwrap_err(), UpdateError::Offline);
}

#[test]
fn altri_documenti() {
    use inko_core::doc::{DocError, Document};
    let d = dir("doc");
    let w = |n: &str, b: &[u8]| {
        std::fs::write(d.join(n), b).unwrap();
        d.join(n)
    };
    let txt = w("nota.txt", "Perché no?\nSeconda riga\n".as_bytes());
    let png = d.join("trasparente.png");
    image::RgbaImage::from_pixel(50, 50, image::Rgba([0, 0, 0, 0])).save(&png).unwrap();
    let webp = d.join("foto.webp");
    image::RgbImage::from_pixel(60, 40, image::Rgb([10, 200, 30])).save(&webp).unwrap();
    // Estensione sbagliata: conta il contenuto.
    let finto = w("finto.jpg", &pdf(2));
    let doc = Document::open(&[&txt, &png, &webp, &finto], None).unwrap();
    assert_eq!(doc.page_count(), 5);

    let open = |p: &std::path::Path| Document::open(&[p], None).err();
    assert_eq!(open(&w("rotto.pdf", b"%PDF-1.4 niente")), Some(DocError::Damaged));
    assert_eq!(open(&w("rotto.jpg", b"xx")), Some(DocError::Damaged));
    assert_eq!(open(&w("vuoto.txt", b"")), Some(DocError::Empty));
    assert_eq!(open(&w("programma.exe", b"MZ")), Some(DocError::Unsupported));
    assert_eq!(open(&d.join("manca.pdf")), Some(DocError::Unreadable));

    let s = Sim::start(Config::default()).unwrap();
    let e = engine(&d, false);
    e.add_by_address(&s.addr.to_string()).unwrap();
    let id = e.print(doc.into(), "x", Options::default()).unwrap();
    wait_phase(&e, id, "done", 30);
    let pages = &s.jobs()[0].pages;
    assert_eq!(pages.len(), 5);
    let b = ink_box(&pages[0].image);
    assert!(b[0] > 200 && b[0] < 260 && b[3] < 500 && b[2] > 500, "testo dentro i margini: {b:?}");
    assert_eq!(ink_box(&pages[1].image)[2], 0, "la trasparenza resta bianca");
    // Il rapporto non deve rivelare indirizzi o documenti.
    let r = inko_core::report::build(&e);
    assert!(r.contains("pwg-raster-document-type-supported") && r.contains("Registro"));
    for no in ["nota.txt", "127.0.0.1", "513a", d.to_str().unwrap()] {
        assert!(!r.contains(no), "nel rapporto c'è {no}");
    }
}

#[test]
fn documento_office_con_libreoffice() {
    if !std::path::Path::new("/usr/bin/soffice").exists() {
        return eprintln!("LibreOffice assente: prova saltata");
    }
    let d = dir("office");
    let p = d.join("lettera con spazi.rtf");
    std::fs::write(&p, br"{\rtf1\ansi Ciao da Inko\page Seconda pagina}").unwrap();
    assert_eq!(inko_core::doc::Document::open(&[p], None).unwrap().page_count(), 2);
    let _ = Duration::ZERO;
}
