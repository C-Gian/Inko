//! Serve `dist-ponte/` e inoltra i comandi al motore, con una stampante SIMULATA accanto.
//! Uso: inko-dev [porta] [--senza-stampante] [--cartella dir]. Solo per provare l'interfaccia in un browser.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use inko_core::app::{App, AppConfig, Reply};
use inko_core::update::Source;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let port: u16 = args.get(1).and_then(|p| p.parse().ok()).unwrap_or(1421);
    let value = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let dir = value("--cartella").map(Into::into).unwrap_or(std::env::temp_dir().join(format!("inko-dev-{port}")));
    let rev = Arc::new(AtomicU64::new(1));
    let r = rev.clone();
    let app = App::start(AppConfig {
        dir,
        notify: Arc::new(move || {
            r.fetch_add(1, Ordering::SeqCst);
        }),
        discover: args.iter().any(|a| a == "--cerca"),
        install: Box::new(|_| Ok(())),
        updates: value("--aggiornamenti").map(|base| Source { base, https_only: false }).unwrap_or_default(),
    });
    let _sim = (!args.iter().any(|a| a == "--senza-stampante")).then(|| {
        let s = inko_sim::Sim::start(inko_sim::Config {
            port: port + 1000, name: "Canon TS3700 series".into(), page_time: std::time::Duration::from_millis(1200), ..Default::default()
        }).expect("simulatore");
        let _ = app.engine.add_by_address(&s.addr.to_string());
        s
    });
    let l = TcpListener::bind(("127.0.0.1", port)).expect("porta occupata");
    println!("http://127.0.0.1:{port}");
    for c in l.incoming().flatten() {
        let (app, rev) = (app.clone(), rev.clone());
        std::thread::spawn(move || {
            let _ = serve(c, &app, &rev);
        });
    }
}

fn serve(mut c: std::net::TcpStream, app: &Arc<App>, rev: &AtomicU64) -> std::io::Result<()> {
    let mut r = BufReader::new(c.try_clone()?);
    let mut first = String::new();
    r.read_line(&mut first)?;
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut len = 0;
    loop {
        let mut l = String::new();
        r.read_line(&mut l)?;
        if l.trim().is_empty() {
            break;
        }
        if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    let (status, ty, data) = if let Some(cmd) = path.strip_prefix("/api/") {
        match app.call(cmd, &serde_json::from_slice(&body).unwrap_or_default()) {
            Ok(Reply::Json(v)) => (200, "application/json", v.to_string().into_bytes()),
            Ok(Reply::Bytes(b, t)) => (200, t, b),
            Err(e) => (400, "application/json", e.to_string().into_bytes()),
        }
    } else if path == "/rev" {
        (200, "text/plain", rev.load(Ordering::SeqCst).to_string().into_bytes())
    } else {
        let p = if path == "/" { "index.html" } else { path.trim_start_matches('/').split('?').next().unwrap() };
        let ty = match p.rsplit('.').next() {
            Some("html") => "text/html",
            Some("js") => "text/javascript",
            Some("css") => "text/css",
            Some("svg") => "image/svg+xml",
            _ => "application/octet-stream",
        };
        match std::fs::read(std::path::Path::new("dist-ponte").join(p)) {
            Ok(b) if !p.contains("..") => (200, ty, b),
            _ => (404, "text/plain", vec![]),
        }
    };
    write!(c, "HTTP/1.1 {status} OK\r\nContent-Type: {ty}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len())?;
    c.write_all(&data)
}
