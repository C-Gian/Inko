//! Il motore contro la stampante simulata: contenuto corretto e guasti.
mod comune;
use comune::*;

use image::RgbImage;
use inko_core::spool::{Options, Quality, Sides};
use inko_sim::{Config, Sim};
use std::time::Duration;

fn setup(name: &str, cfg: Config) -> (std::path::PathBuf, Sim, inko_core::engine::Engine) {
    std::env::set_var("INKO_ATTESA", "4");
    let d = dir(name);
    let s = Sim::start(cfg).unwrap();
    let e = engine(&d, false);
    e.add_by_address(&s.addr.to_string()).unwrap();
    (d, s, e)
}

#[test]
fn pagine_colori_margini_e_copie() {
    for format in ["image/pwg-raster", "image/urf"] {
        let (d, s, e) = setup(&format[6..9], Config { formats: vec![format], ..Default::default() });
        let id = e.print(pdf_doc(&d, 3), "x", Options { copies: 2, ..Default::default() }).unwrap();
        wait_phase(&e, id, "done", 30);
        let j = &s.jobs()[0];
        assert_eq!(j.format, format);
        assert_eq!(j.pages.len(), 6, "tre pagine per due copie");
        for (n, p) in j.pages.iter().enumerate() {
            assert_eq!((p.image.dimensions(), p.dpi, p.gray), ((2480, 3508), 300, false));
            // Copie fascicolate: 1 2 3 1 2 3.
            let page = n % 3;
            let b = ink_box(&p.image);
            // Scala attesa: A4 dentro i margini dichiarati (3 mm sopra, 5 sotto, 3,4 ai lati).
            let (mw, mh) = (2480.0 - 2.0 * 41.0, 3508.0 - 36.0 - 60.0);
            let k = f64::min(mw / 595.0, mh / 842.0);
            let (x0, y0) = (41.0 + (mw - 595.0 * k) / 2.0, 36.0 + (mh - 842.0 * k) / 2.0);
            let near = |a: u32, b: f64| (a as f64 - b).abs() <= 3.0;
            assert!(near(b[0], x0 + 100.0 * k) && near(b[1], y0 + 100.0 * k), "angolo {b:?}, atteso {} {}", x0 + 100.0 * k, y0 + 100.0 * k);
            assert!(near(b[3], y0 + 742.0 * k), "fondo {b:?}");
            let at = |x: f64, y: f64| p.image.get_pixel((x0 + x * k) as u32, (y0 + y * k) as u32).0;
            assert!(close(at(150.0, 150.0), COLORS[page], 3), "colore {:?}", at(150.0, 150.0));
            // Il quadrato resta quadrato e la barra identifica la pagina.
            assert_eq!(at(98.0, 150.0), [255; 3]);
            assert_eq!(at(150.0, 202.0), [255; 3]);
            assert_eq!(at(100.0 + 40.0 * (page + 1) as f64 - 3.0, 732.0), [0; 3]);
            assert_eq!(at(100.0 + 40.0 * (page + 1) as f64 + 3.0, 732.0), [255; 3]);
        }
    }
}

#[test]
fn bianco_e_nero_alta_qualita_e_attributi() {
    let (d, s, e) = setup("bn", Config::default());
    let o = Options { color: false, quality: Quality::High, copies: 3, media: "na_index-4x6_4x6in".into(), media_type: "photographic-glossy".into(), borderless: true, ..Default::default() };
    let foto = d.join("foto.png");
    RgbImage::from_pixel(600, 400, image::Rgb([200, 40, 40])).save(&foto).unwrap();
    let doc = std::sync::Arc::new(inko_core::doc::Document::open(&[foto], None).unwrap());
    let id = e.print(doc, "x", o).unwrap();
    wait_phase(&e, id, "done", 30);
    let j = &s.jobs()[0];
    // Una sola facciata: le copie le fa la stampante.
    assert_eq!((j.pages.len(), j.attrs.int("copies")), (1, Some(3)));
    assert_eq!(j.attrs.str("print-color-mode"), Some("monochrome"));
    assert_eq!(j.attrs.int("print-quality"), Some(5));
    let col = j.attrs.get("media-col")[0].to_string();
    assert!(col.contains("x-dimension=10160") && col.contains("media-top-margin=0") && col.contains("photographic-glossy"), "{col}");
    let p = &j.pages[0];
    assert!(p.gray);
    assert_eq!(p.image.dimensions(), (2400, 3600));
    // Foto orizzontale 3:2 su 10x15 verticale: ruotata e senza bordi riempie il foglio.
    assert_eq!(ink_box(&p.image), [0, 0, 2400, 3600]);
}

#[test]
fn solo_jpeg_solo_pdf_e_formato_rifiutato() {
    let (d, s, e) = setup("jpeg", Config { formats: vec!["image/jpeg"], ..Default::default() });
    let id = e.print(pdf_doc(&d, 2), "x", Options::default()).unwrap();
    wait_phase(&e, id, "done", 30);
    assert_eq!(s.jobs().iter().map(|j| j.pages.len()).sum::<usize>(), 2);

    let (d, s, e) = setup("pdf", Config { formats: vec!["application/pdf"], ..Default::default() });
    let id = e.print(pdf_doc(&d, 2), "x", Options::default()).unwrap();
    wait_phase(&e, id, "done", 30);
    let got = d.join("ricevuto.pdf");
    std::fs::write(&got, &s.jobs()[0].pages[0].header).unwrap();
    assert_eq!(inko_core::doc::Document::open(&[got], None).unwrap().page_count(), 2);

    // PWG dichiarato ma rifiutato: si passa a URF senza stampe doppie.
    let (d, s, e) = setup("rifiuto", Config::default());
    s.reject_format("image/pwg-raster");
    let id = e.print(pdf_doc(&d, 2), "x", Options::default()).unwrap();
    wait_phase(&e, id, "done", 30);
    let printed: Vec<_> = s.jobs().iter().filter(|j| !j.pages.is_empty()).map(|j| (j.format.clone(), j.pages.len())).collect();
    assert_eq!(printed, [("image/urf".to_string(), 2)]);
}

#[test]
fn senza_create_job() {
    let (d, s, e) = setup("semplice", Config { create_job: false, impressions: false, ..Default::default() });
    let id = e.print(pdf_doc(&d, 2), "x", Options::default()).unwrap();
    wait_phase(&e, id, "done", 30);
    assert_eq!(s.jobs().len(), 1);
}

#[test]
fn fronte_retro_manuale() {
    let (d, s, e) = setup("fr", Config::default());
    let id = e.print(pdf_doc(&d, 5), "x", Options { sides: Sides::Manual, ..Default::default() }).unwrap();
    wait_phase(&e, id, "flip", 30);
    let bar = |p: &RgbImage| ((ink_box(p)[2] as f64 / 2480.0 * 595.0 - 100.0) / 40.0).round().max(1.0) as i32;
    // Le barre fino a 100 punti sono nascoste dal quadrato: si guarda il colore.
    let color = |p: &RgbImage| COLORS.iter().position(|c| p.pixels().any(|q| close(q.0, *c, 3))).map(|i| i + 1);
    let _ = bar;
    let jobs = s.jobs();
    assert_eq!(jobs[0].pages.iter().map(|p| color(&p.image)).collect::<Vec<_>>(), [Some(1), Some(3), Some(5)]);
    // Non riparte finché l'utente non ha girato i fogli.
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(s.jobs().len(), 1);
    e.continue_job(id);
    wait_phase(&e, id, "done", 30);
    assert_eq!(s.jobs()[1].pages.iter().map(|p| color(&p.image)).collect::<Vec<_>>(), [Some(2), Some(4), None]);
}

#[test]
fn carta_finita_poi_riprende() {
    let (d, s, e) = setup("carta", Config::default());
    s.set_paper(Some(2));
    let id = e.print(noisy_doc(&d, 5), "x", Options::default()).unwrap();
    wait_phase(&e, id, "paused", 30);
    assert_eq!(job(&e, id)["reasons"][0], "media-empty", "il motivo arriva insieme alla pausa");
    assert_eq!(job(&e, id)["done"], 2);
    assert_eq!(snap(&e)["devices"][0]["status"]["kind"], "attention");
    // Resta in pausa oltre la pazienza massima: la stampante è viva, non è un errore.
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(phase(&e, id), "paused");
    s.set_paper(None);
    wait_phase(&e, id, "done", 30);
    assert_eq!((s.jobs().len(), s.jobs()[0].pages.len()), (1, 5), "nessuna pagina persa o ripetuta");
}

#[test]
fn spenta_prima_di_stampare() {
    let (d, s, e) = setup("spenta", Config::default());
    let addr = s.addr;
    drop(s);
    let id = e.print(pdf_doc(&d, 1), "x", Options::default()).unwrap();
    wait_phase(&e, id, "paused", 10);
    wait("fallimento certo", 20, || phase(&e, id) == "failed");
    assert_eq!(job(&e, id)["reasons"][0], "unreachable");
    wait("stato non raggiungibile", 15, || snap(&e)["devices"][0]["status"]["kind"] == "unreachable");
    // Torna accesa: lo stato si aggiorna da solo e la ristampa richiesta funziona.
    let s = Sim::start(Config { ip: addr.ip(), port: addr.port(), ..Default::default() }).unwrap();
    wait("di nuovo pronta", 15, || snap(&e)["devices"][0]["status"]["kind"] == "ready");
    let id = e.reprint(id, 0).unwrap();
    wait_phase(&e, id, "done", 20);
    assert_eq!(s.jobs().len(), 1);
}

#[test]
fn rete_che_cade_a_meta() {
    // La stampante resta viva e lo ammette: esito certo, con le pagine contate.
    let (d, s, e) = setup("cade", Config::default());
    s.drop_after(9_000_000, false);
    let doc = noisy_doc(&d, 4);
    let id = e.print(doc.clone(), "x", Options::default()).unwrap();
    wait("interrotta", 30, || phase(&e, id) == "failed");
    let j = job(&e, id);
    assert_eq!(j["reasons"][0], "interrupted");
    let printed = s.jobs()[0].pages.len();
    assert!(printed > 0 && printed < 4);
    assert_eq!(j["done"], printed);
    // Nessun nuovo tentativo automatico.
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(s.jobs().len(), 1);
    // L'utente sceglie di riprendere da dove era arrivata.
    let id = e.reprint(id, printed as u32).unwrap();
    wait_phase(&e, id, "done", 30);
    assert_eq!(s.jobs()[1].pages.len(), 4 - printed);
}

#[test]
fn sparita_a_meta_esito_incerto() {
    let (d, s, e) = setup("sparita", Config::default());
    s.drop_after(9_000_000, true);
    let id = e.print(noisy_doc(&d, 4), "x", Options::default()).unwrap();
    wait("incerto", 40, || phase(&e, id) == "uncertain");
    s.set_off(false);
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(s.jobs().len(), 1, "mai ristampare da soli");
    assert_eq!(phase(&e, id), "uncertain");
}

#[test]
fn annullamento() {
    let (d, s, e) = setup("annulla", Config { page_time: Duration::from_millis(400), ..Default::default() });
    let a = e.print(noisy_doc(&d, 6), "x", Options::default()).unwrap();
    let b = e.print(pdf_doc(&d, 1), "y", Options::default()).unwrap();
    wait("prima pagina", 30, || s.jobs().first().is_some_and(|j| !j.pages.is_empty()));
    assert_eq!(phase(&e, b), "queued", "una stampa per volta");
    e.cancel(a);
    wait("annullata", 15, || phase(&e, a) == "canceled");
    // Annullato (7) o interrotto dalla chiusura della linea (8), secondo cosa arriva prima.
    assert!(matches!(s.jobs()[0].state, 7 | 8));
    assert!(s.jobs()[0].pages.len() < 6);
    // La coda prosegue.
    wait_phase(&e, b, "done", 30);
    // Annullare durante l'attesa della carta.
    s.set_paper(Some(0));
    let c = e.print(noisy_doc(&d, 3), "z", Options::default()).unwrap();
    wait_phase(&e, c, "paused", 30);
    e.cancel(c);
    wait("annullata in pausa", 15, || phase(&e, c) == "canceled");
}

#[test]
fn chiusura_improvvisa() {
    let (d, s, e) = setup("chiusa", Config { page_time: Duration::from_millis(1500), ..Default::default() });
    let id = e.print(pdf_doc(&d, 6), "Documento segreto", Options::default()).unwrap();
    wait_phase(&e, id, "printing", 20);
    let j = std::fs::read_to_string(d.join("lavori.json")).unwrap();
    assert!(!j.contains("segreto"), "il registro non contiene il nome del documento");
    // Un secondo motore con gli stessi dati è come riaprire l'app dopo un arresto.
    s.set_off(true);
    let e2 = engine(&d, false);
    wait("domanda all'utente", 25, || snap(&e2)["jobs"][0]["phase"] == "uncertain");
    assert_eq!(snap(&e2)["jobs"][0]["reasons"][0], "app-closed");
    e2.dismiss(id);
    assert!(!std::fs::read_to_string(d.join("lavori.json")).unwrap().contains("Inko"));
}

#[test]
fn problemi_segnalati_dalla_stampante() {
    let (_d, s, e) = setup("problemi", Config::default());
    for (r, code) in [("media-jam-error", "media-jam"), ("cover-open-error", "cover-open"), ("marker-supply-empty-error", "ink-empty")] {
        s.set_reasons(&[r]);
        e.retry();
        wait(code, 15, || {
            let st = snap(&e)["devices"][0]["status"].clone();
            st["kind"] == "attention" && st["reasons"][0] == code
        });
    }
    s.set_reasons(&[]);
    wait("pronta", 15, || snap(&e)["devices"][0]["status"]["kind"] == "ready");
    let sup = snap(&e)["devices"][0]["status"]["supplies"].clone();
    assert_eq!((sup[0]["name"].as_str(), sup[0]["level"].is_null()), (Some("Nero"), true), "livello non comunicato: nessun numero");
}
