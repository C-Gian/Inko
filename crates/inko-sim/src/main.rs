//! Avvia la stampante simulata. Uso: inko-sim [porta] [--annuncia] [--lenta]
//! Comandi di prova: http://<indirizzo>:<porta>/sim/{paper?0, paper, off, on, drop?200000, reasons?media-jam-error, jobs}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |n: &str| args.iter().any(|a| a == n);
    let cfg = inko_sim::Config {
        ip: std::net::IpAddr::from([0, 0, 0, 0]),
        port: args.iter().find_map(|a| a.parse().ok()).unwrap_or(8631),
        announce: has("--annuncia"),
        page_time: std::time::Duration::from_millis(if has("--lenta") { 4000 } else { 300 }),
        ..Default::default()
    };
    let sim = inko_sim::Sim::start(cfg).expect("porta occupata");
    println!("Stampante SIMULATA in ascolto sulla porta {}", sim.addr.port());
    sim.wait();
}
