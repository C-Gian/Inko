//! Strumento per sviluppatori: stampa un file verso un indirizzo e aspetta la fine.
//! cargo run -p inko-core --example stampa -- 127.0.0.1:8631 file.pdf '{"copies":2}'
use inko_core::{doc::Document, engine::{Config, Engine}};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::env::temp_dir().join(format!("inko-esempio-{}", std::process::id()));
    let e = Engine::start(Config { dir: dir.clone(), notify: Box::new(|| {}), discover: false });
    e.add_by_address(&a[1]).expect("stampante non trovata");
    let doc = Document::open(&a[2].split(',').collect::<Vec<_>>(), None).expect("documento");
    let o = a.get(3).map(|o| serde_json::from_str(o).expect("opzioni")).unwrap_or_default();
    let id = e.print(doc.into(), "prova", o).unwrap();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let s = serde_json::to_value(e.snapshot()).unwrap();
        let j = &s["jobs"][0];
        if j["phase"] == "flip" { e.continue_job(id); }
        if ["done", "failed", "uncertain", "canceled"].contains(&j["phase"].as_str().unwrap()) {
            println!("{j}");
            let _ = std::fs::remove_dir_all(dir);
            std::process::exit((j["phase"] != "done") as i32);
        }
    }
}
