//! Multifunzione a getto d'inchiostro SIMULATA.
//!
//! Serve solo alle prove: parla IPP ed eSCL come una stampante economica, si annuncia via mDNS
//! e può rompersi a comando (carta finita, spenta, rete che cade, indirizzo che cambia).
//! Non è inclusa nell'app installata e non riproduce il comportamento di alcun modello reale.

mod diretto;
mod decode;
mod scan;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use image::RgbImage;
use inko_core::ipp::{op, tag, Attrs, Message, Value};

#[derive(Clone)]
pub struct Config {
    pub ip: IpAddr,
    pub port: u16,
    pub name: String,
    pub uuid: String,
    pub formats: Vec<&'static str>,
    pub color: bool,
    pub announce: bool,
    /// Tempo per stampare una facciata.
    pub page_time: Duration,
    /// Come alcune stampanti molto semplici: solo Print-Job.
    pub create_job: bool,
    pub scanner: bool,
    /// Con `false` lo scanner c'è ma non viene annunciato in rete.
    pub announce_scanner: bool,
    /// Comunica le facciate completate.
    pub impressions: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            ip: IpAddr::from([127, 0, 0, 1]),
            port: 0,
            name: "Simulatore Inko (non è una stampante vera)".into(),
            uuid: "1e2d3c4b-0000-4000-8000-00000000513a".into(),
            formats: vec!["image/pwg-raster", "image/urf", "image/jpeg"],
            color: true,
            announce: false,
            page_time: Duration::from_millis(30),
            create_job: true,
            announce_scanner: true, scanner: true,
            impressions: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SimJob {
    pub id: i32,
    pub name: String,
    pub state: i32,
    pub reasons: Vec<String>,
    pub format: String,
    pub attrs: Attrs,
    pub pages: Vec<Page>,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub image: RgbImage,
    pub dpi: u32,
    pub gray: bool,
    /// Intestazione di pagina così com'è arrivata.
    pub header: Vec<u8>,
}

struct State {
    cfg: Config,
    jobs: Vec<SimJob>,
    /// Fogli nel vassoio; None = infiniti.
    paper: Option<u32>,
    reasons: Vec<String>,
    /// Chiude la connessione dopo questi byte di documento.
    drop_after: Option<u64>,
    /// Dopo la prossima caduta di rete la stampante resta spenta.
    die_on_drop: bool,
    reject_formats: Vec<String>,
    scans: HashMap<String, scan::ScanJob>,
    scan_busy: u32,
}

struct Shared {
    state: Mutex<State>,
    off: AtomicBool,
    stop: Arc<AtomicBool>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Sim {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
    mdns: Option<(mdns_sd::ServiceDaemon, Vec<String>)>,
}

impl Sim {
    pub fn start(cfg: Config) -> std::io::Result<Sim> {
        let listener = TcpListener::bind((cfg.ip, cfg.port))?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                cfg: cfg.clone(), jobs: vec![], paper: None, reasons: vec![], drop_after: None, die_on_drop: false,
                reject_formats: vec![], scans: HashMap::new(), scan_busy: 1,
            }),
            off: AtomicBool::new(false),
            stop: Arc::new(AtomicBool::new(false)),
        });
        let s = shared.clone();
        std::thread::spawn(move || {
            for c in listener.incoming() {
                if s.stop.load(Ordering::SeqCst) {
                    break;
                }
                let (Ok(c), s) = (c, s.clone()) else { continue };
                std::thread::spawn(move || {
                    let _ = serve(c, &s);
                });
            }
        });
        let mdns = if cfg.announce { Some(announce(&cfg, addr, &shared.stop)) } else { None };
        Ok(Sim { addr, shared, mdns })
    }

    /// Spenta: accetta la connessione TCP solo per chiuderla subito, senza rispondere.
    pub fn set_off(&self, off: bool) {
        self.shared.off.store(off, Ordering::SeqCst);
    }
    pub fn set_paper(&self, sheets: Option<u32>) {
        self.shared.lock().paper = sheets;
    }
    pub fn set_reasons(&self, r: &[&str]) {
        self.shared.lock().reasons = r.iter().map(|s| s.to_string()).collect();
    }
    pub fn drop_after(&self, bytes: u64, die: bool) {
        let mut s = self.shared.lock();
        s.drop_after = Some(bytes);
        s.die_on_drop = die;
    }
    pub fn reject_format(&self, f: &str) {
        self.shared.lock().reject_formats.push(f.into());
    }
    pub fn jobs(&self) -> Vec<SimJob> {
        self.shared.lock().jobs.clone()
    }
    /// Copia i lavori ricevuti e riparte su un altro indirizzo o porta, con la stessa identità.
    pub fn move_to(self, ip: IpAddr, port: u16) -> std::io::Result<Sim> {
        let mut cfg = self.shared.lock().cfg.clone();
        let jobs = self.jobs();
        drop(self);
        (cfg.ip, cfg.port) = (ip, port);
        let s = Sim::start(cfg)?;
        s.shared.lock().jobs = jobs;
        Ok(s)
    }
    pub fn wait(&self) {
        while !self.shared.stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some((d, names)) = self.mdns.take() {
            for n in names {
                if let Ok(r) = d.unregister(&n) {
                    let _ = r.recv_timeout(Duration::from_millis(500));
                }
            }
            let _ = d.shutdown();
        }
        let ip = if self.addr.ip().is_unspecified() { IpAddr::from([127, 0, 0, 1]) } else { self.addr.ip() };
        let _ = TcpStream::connect_timeout(&SocketAddr::new(ip, self.addr.port()), Duration::from_millis(300));
    }
}

fn announce(cfg: &Config, addr: SocketAddr, stop: &Arc<AtomicBool>) -> (mdns_sd::ServiceDaemon, Vec<String>) {
    let d = mdns_sd::ServiceDaemon::new().expect("mDNS");
    let host = format!("inko-sim-{}.local.", addr.port());
    let pdl = cfg.formats.join(",");
    let print = [
        ("txtvers", "1"), ("rp", "ipp/print"), ("ty", cfg.name.as_str()), ("UUID", cfg.uuid.as_str()), ("pdl", pdl.as_str()),
        ("Color", if cfg.color { "T" } else { "F" }), ("Duplex", "F"), ("note", ""), ("URF", "W8,SRGB24,RS300-600,CP1"),
    ];
    let scan = [("txtvers", "1"), ("rs", "eSCL"), ("ty", cfg.name.as_str()), ("UUID", cfg.uuid.as_str()), ("cs", "color,grayscale"), ("is", "platen")];
    let mut names = vec![];
    let mut kinds: Vec<(&str, &[(&str, &str)])> = vec![("_ipp._tcp.local.", &print)];
    if cfg.scanner && cfg.announce_scanner {
        kinds.push(("_uscan._tcp.local.", &scan));
    }
    let card = diretto::Card {
        name: cfg.name.clone(), host: host.trim_end_matches('.').into(), addr,
        entries: kinds.iter().map(|(k, p)| diretto::Entry {
            kind: k.trim_end_matches('.').into(), txt: p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }).collect(),
    };
    if let Err(e) = diretto::start(card, stop.clone()) {
        eprintln!("simulatore: risposte dirette non disponibili: {e}");
    }
    for (ty, props) in kinds {
        let mut info = if addr.ip().is_unspecified() {
            mdns_sd::ServiceInfo::new(ty, &cfg.name, &host, "", addr.port(), props).expect("servizio").enable_addr_auto()
        } else {
            mdns_sd::ServiceInfo::new(ty, &cfg.name, &host, addr.ip(), addr.port(), props).expect("servizio")
        };
        info.set_requires_probe(false);
        names.push(info.get_fullname().to_string());
        d.register(info).expect("registrazione mDNS");
    }
    (d, names)
}

/// Corpo HTTP come flusso, con Content-Length o a pezzi.
struct Body<R: BufRead> {
    r: R,
    left: u64,
    chunked: bool,
    done: bool,
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if self.done {
            return Ok(0);
        }
        if self.left == 0 {
            if !self.chunked {
                self.done = true;
                return Ok(0);
            }
            let mut l = String::new();
            while l.trim().is_empty() {
                l.clear();
                if self.r.read_line(&mut l)? == 0 {
                    return Err(std::io::ErrorKind::UnexpectedEof.into());
                }
            }
            self.left = u64::from_str_radix(l.trim(), 16).map_err(std::io::Error::other)?;
            if self.left == 0 {
                self.r.read_line(&mut l)?;
                self.done = true;
                return Ok(0);
            }
        }
        let n = b.len().min(self.left as usize);
        let n = self.r.read(&mut b[..n])?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

fn reply(c: &mut TcpStream, status: &str, ctype: &str, extra: &str, body: &[u8]) -> std::io::Result<()> {
    write!(c, "HTTP/1.1 {status}\r\nServer: inko-sim\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n", body.len())?;
    c.write_all(body)?;
    c.flush()
}

fn serve(mut c: TcpStream, s: &Arc<Shared>) -> std::io::Result<()> {
    if s.stop.load(Ordering::SeqCst) || s.off.load(Ordering::SeqCst) && !peek_control(&c) {
        return Ok(());
    }
    c.set_read_timeout(Some(Duration::from_secs(120)))?;
    // Come un dispositivo vero: poca memoria per i dati in arrivo.
    let mut r = BufReader::new(c.try_clone()?);
    let mut first = String::new();
    r.read_line(&mut first)?;
    let mut it = first.split_whitespace();
    let (method, path) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("/").to_string());
    let (mut len, mut chunked) = (0u64, false);
    loop {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 || l.trim().is_empty() {
            break;
        }
        let (k, v) = l.split_once(':').unwrap_or((&l, ""));
        match k.to_ascii_lowercase().as_str() {
            "content-length" => len = v.trim().parse().unwrap_or(0),
            "transfer-encoding" => chunked = v.contains("chunked"),
            "expect" => write!(c, "HTTP/1.1 100 Continue\r\n\r\n")?,
            _ => {}
        }
    }
    let mut body = Body { r, left: if chunked { 0 } else { len }, chunked, done: false };
    if path.starts_with("/sim/") {
        return control(&mut c, s, &path);
    }
    if path.starts_with("/eSCL") {
        return scan::serve(&mut c, s, &method, &path, &mut body);
    }
    if method != "POST" || !path.starts_with("/ipp/print") {
        return reply(&mut c, "404 Not Found", "text/plain", "", b"");
    }
    ipp(&mut c, s, &mut body)
}

/// I comandi di prova devono funzionare anche a stampante "spenta".
fn peek_control(c: &TcpStream) -> bool {
    let mut b = [0u8; 10];
    let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
    matches!(c.peek(&mut b), Ok(n) if String::from_utf8_lossy(&b[..n]).contains(" /sim"))
}

fn control(c: &mut TcpStream, s: &Arc<Shared>, path: &str) -> std::io::Result<()> {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let mut parts = p.trim_start_matches("/sim/").split('/');
    match parts.next().unwrap_or("") {
        "paper" => s.lock().paper = q.parse().ok(),
        "reasons" => s.lock().reasons = q.split(',').filter(|r| !r.is_empty()).map(String::from).collect(),
        "off" => s.off.store(true, Ordering::SeqCst),
        "on" => s.off.store(false, Ordering::SeqCst),
        "drop" => {
            let (n, die) = q.split_once(',').unwrap_or((q, ""));
            let mut st = s.lock();
            st.drop_after = n.parse().ok();
            st.die_on_drop = die == "die";
        }
        "speed" => s.lock().cfg.page_time = Duration::from_millis(q.parse().unwrap_or(30)),
        "stop" => s.stop.store(true, Ordering::SeqCst),
        "jobs" => {
            let st = s.lock();
            let v: Vec<String> = st.jobs.iter().map(|j| {
                format!("{{\"id\":{},\"state\":{},\"pages\":{},\"format\":\"{}\"}}", j.id, j.state, j.pages.len(), j.format)
            }).collect();
            let b = format!("[{}]", v.join(","));
            drop(st);
            return reply(c, "200 OK", "application/json", "", b.as_bytes());
        }
        "page" => {
            let j: i32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let n: usize = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let img = s.lock().jobs.iter().find(|x| x.id == j).and_then(|x| x.pages.get(n)).map(|p| p.image.clone());
            let Some(img) = img else { return reply(c, "404 Not Found", "text/plain", "", b"") };
            let mut o = std::io::Cursor::new(vec![]);
            img.write_to(&mut o, image::ImageFormat::Png).map_err(std::io::Error::other)?;
            return reply(c, "200 OK", "image/png", "", o.get_ref());
        }
        _ => return reply(c, "404 Not Found", "text/plain", "", b""),
    }
    reply(c, "200 OK", "text/plain", "", b"ok")
}

fn ipp(c: &mut TcpStream, s: &Arc<Shared>, body: &mut dyn Read) -> std::io::Result<()> {
    let (m, rest) = read_message(body)?;
    let mut out = Message { version: m.version, code: 0, request_id: m.request_id, groups: vec![] };
    let mut o = Attrs::default();
    o.set("attributes-charset", Value::Str(tag::CHARSET, "utf-8".into()))
        .set("attributes-natural-language", Value::Str(tag::LANGUAGE, "en".into()));
    out.groups.push((tag::OPERATION, o));
    let empty = Attrs::default();
    let oa = m.group(tag::OPERATION).unwrap_or(&empty).clone();
    let ja = m.group(tag::JOB).unwrap_or(&empty).clone();
    let job_id = oa.int("job-id").unwrap_or(0);
    let mut doc = std::io::Cursor::new(rest).chain(body);

    match m.code {
        op::GET_PRINTER_ATTRIBUTES => {
            let a = attributes(&s.lock());
            let want = oa.strs("requested-attributes");
            let all = want.is_empty() || want.iter().any(|w| w == "all" || w == "printer-description" || w == "job-template");
            let a = Attrs(a.0.into_iter().filter(|(k, _)| if k == "media-col-database" { want.contains(k) } else { all || want.contains(k) }).collect());
            out.groups.push((tag::PRINTER, a));
        }
        op::VALIDATE_JOB => {}
        op::CREATE_JOB if s.lock().cfg.create_job => {
            let id = new_job(s, &oa, ja);
            out.groups.push((tag::JOB, job_attrs(&s.lock(), id)));
        }
        op::PRINT_JOB | op::SEND_DOCUMENT => {
            let id = if m.code == op::PRINT_JOB { new_job(s, &oa, ja) } else { job_id };
            let format = oa.str("document-format").unwrap_or("").to_string();
            let refuse = {
                let st = s.lock();
                !st.cfg.formats.contains(&format.as_str()) || st.reject_formats.contains(&format)
            };
            if refuse {
                finish_job(s, id, 8, "document-format-error");
                out.code = 0x040A;
            } else {
                match receive(s, id, &format, &mut doc) {
                    Ok(true) => {}
                    Ok(false) => return Ok(()), // rete caduta: nessuna risposta
                    Err(e) => {
                        eprintln!("simulatore: documento non valido: {e}");
                        finish_job(s, id, 8, "document-format-error");
                        out.code = 0x0411;
                    }
                }
            }
            if out.code == 0 {
                out.groups.push((tag::JOB, job_attrs(&s.lock(), id)));
            }
        }
        op::CANCEL_JOB => {
            let mut st = s.lock();
            match st.jobs.iter_mut().find(|j| j.id == job_id) {
                Some(j) if j.state < 7 => {
                    j.state = 7;
                    j.reasons = vec!["job-canceled-by-user".into()];
                }
                Some(_) => out.code = 0x0404,
                None => out.code = 0x0406,
            }
        }
        op::GET_JOB_ATTRIBUTES => {
            let st = s.lock();
            if st.jobs.iter().any(|j| j.id == job_id) {
                out.groups.push((tag::JOB, job_attrs(&st, job_id)));
            } else {
                out.code = 0x0406;
            }
        }
        op::GET_JOBS => {
            let st = s.lock();
            let done = oa.str("which-jobs") == Some("completed");
            for j in st.jobs.iter().rev().filter(|j| (j.state >= 7) == done) {
                out.groups.push((tag::JOB, job_attrs(&st, j.id)));
            }
        }
        _ => out.code = 0x0501,
    }
    reply(c, "200 OK", "application/ipp", "", &out.encode())
}

fn read_message(body: &mut dyn Read) -> std::io::Result<(Message, Vec<u8>)> {
    let mut b = vec![];
    let mut buf = [0u8; 2048];
    loop {
        if let Ok((m, n)) = Message::decode(&b) {
            return Ok((m, b.split_off(n)));
        }
        let n = body.read(&mut buf)?;
        if n == 0 || b.len() > 1 << 20 {
            return Err(std::io::Error::other("messaggio IPP non valido"));
        }
        b.extend(&buf[..n]);
    }
}

fn new_job(s: &Shared, oa: &Attrs, attrs: Attrs) -> i32 {
    let mut st = s.lock();
    let id = st.jobs.last().map_or(1, |j| j.id + 1);
    st.jobs.push(SimJob { id, name: oa.str("job-name").unwrap_or("").into(), state: 3, reasons: vec![], format: String::new(), attrs, pages: vec![] });
    id
}

fn finish_job(s: &Shared, id: i32, state: i32, reason: &str) {
    if let Some(j) = s.lock().jobs.iter_mut().find(|j| j.id == id) {
        if j.state < 7 {
            j.state = state;
            j.reasons = vec![reason.into()];
        }
    }
}

/// Conta i byte ricevuti e stacca la linea quando richiesto.
struct Tap<'a> {
    r: &'a mut dyn Read,
    s: &'a Shared,
    seen: u64,
    dropped: bool,
}
impl Read for Tap<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let limit = self.s.lock().drop_after;
        if limit.is_some_and(|l| self.seen >= l) || self.s.off.load(Ordering::SeqCst) {
            self.dropped = true;
            return Err(std::io::ErrorKind::ConnectionAborted.into());
        }
        let n = self.r.read(b)?;
        self.seen += n as u64;
        Ok(n)
    }
}

/// Riceve e "stampa" il documento. Ok(false) = linea caduta.
fn receive(s: &Arc<Shared>, id: i32, format: &str, doc: &mut dyn Read) -> Result<bool, String> {
    if let Some(j) = s.lock().jobs.iter_mut().find(|j| j.id == id) {
        j.state = 5;
        j.format = format.into();
    }
    let mut tap = Tap { r: doc, s, seen: 0, dropped: false };
    let mut on_page = |p: Page| -> bool {
        let time = s.lock().cfg.page_time;
        std::thread::sleep(time);
        // Senza carta la stampante smette di leggere e aspetta.
        loop {
            {
                let mut st = s.lock();
                let Some(i) = st.jobs.iter().position(|j| j.id == id) else { return false };
                if st.jobs[i].state >= 7 || s.stop.load(Ordering::SeqCst) || s.off.load(Ordering::SeqCst) {
                    return false;
                }
                if st.paper != Some(0) {
                    if let Some(n) = &mut st.paper {
                        *n -= 1;
                    }
                    st.jobs[i].state = 5;
                    st.jobs[i].pages.push(p);
                    return true;
                }
                st.jobs[i].state = 6;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let r = decode::pages(format, &mut tap, &mut on_page);
    let dropped = tap.dropped;
    match r {
        Ok(true) => {
            finish_job(s, id, 9, "job-completed-successfully");
            Ok(true)
        }
        Ok(false) => Ok(true),
        Err(e) if dropped || e.contains("connessione") => {
            let mut st = s.lock();
            st.drop_after = None;
            if st.die_on_drop {
                s.off.store(true, Ordering::SeqCst);
            }
            drop(st);
            finish_job(s, id, 8, "aborted-by-system");
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

fn job_attrs(st: &State, id: i32) -> Attrs {
    let mut a = Attrs::default();
    if let Some(j) = st.jobs.iter().find(|j| j.id == id) {
        let reasons = if j.reasons.is_empty() { vec!["none".to_string()] } else { j.reasons.clone() };
        a.set("job-id", Value::Int(id))
            .set("job-uri", Value::Str(tag::URI, format!("ipp://localhost/ipp/print/{id}")))
            .set("job-name", Value::Str(tag::NAME, j.name.clone()))
            .set("job-state", Value::Enum(j.state))
            .set_all("job-state-reasons", reasons.iter().map(|r| Value::kw(r)).collect());
        if st.cfg.impressions {
            a.set("job-impressions-completed", Value::Int(j.pages.len() as i32));
        }
    }
    a
}

fn attributes(st: &State) -> Attrs {
    let cfg = &st.cfg;
    let kws = |v: &[&str]| v.iter().map(|k| Value::kw(k)).collect::<Vec<_>>();
    let size = |x: i32, y: i32| {
        let mut a = Attrs::default();
        a.set("x-dimension", Value::Int(x)).set("y-dimension", Value::Int(y));
        Value::Collection(a)
    };
    let col = |x: i32, y: i32, m: [i32; 4], ty: &str| {
        let mut a = Attrs::default();
        a.set("media-size", size(x, y));
        for (n, v) in ["top", "right", "bottom", "left"].iter().zip(m) {
            a.set(&format!("media-{n}-margin"), Value::Int(v));
        }
        a.set("media-type", Value::kw(ty));
        Value::Collection(a)
    };
    let std = [300, 340, 500, 340];
    let out_of_paper = st.paper == Some(0) && st.jobs.iter().any(|j| j.state == 6);
    let busy = st.jobs.iter().any(|j| j.state == 5);
    let mut reasons = st.reasons.clone();
    if out_of_paper {
        reasons.push("media-empty-error".into());
    }
    let state = if out_of_paper || reasons.iter().any(|r| r.ends_with("-error")) { 5 } else if busy { 4 } else { 3 };
    if reasons.is_empty() {
        reasons.push("none".into());
    }
    let ops = [op::PRINT_JOB, op::VALIDATE_JOB, op::CREATE_JOB, op::SEND_DOCUMENT, op::CANCEL_JOB, op::GET_JOB_ATTRIBUTES, op::GET_JOBS, op::GET_PRINTER_ATTRIBUTES];
    let mut a = Attrs::default();
    a.set("printer-name", Value::Str(tag::NAME, "simulatore".into()))
        .set("printer-info", Value::Str(tag::TEXT, cfg.name.clone()))
        .set("printer-make-and-model", Value::Str(tag::TEXT, cfg.name.clone()))
        .set("printer-location", Value::Str(tag::TEXT, "".into()))
        .set("printer-uuid", Value::Str(tag::URI, format!("urn:uuid:{}", cfg.uuid)))
        .set("printer-uri-supported", Value::Str(tag::URI, "ipp://localhost/ipp/print".into()))
        .set("printer-state", Value::Enum(state))
        .set_all("printer-state-reasons", reasons.iter().map(|r| Value::kw(r)).collect())
        .set("printer-is-accepting-jobs", Value::Bool(true))
        .set_all("ipp-versions-supported", kws(&["1.1", "2.0"]))
        .set("charset-configured", Value::Str(tag::CHARSET, "utf-8".into()))
        .set_all("operations-supported", ops.iter().filter(|&&o| cfg.create_job || o != op::CREATE_JOB && o != op::SEND_DOCUMENT).map(|&o| Value::Enum(o as i32)).collect())
        .set_all("document-format-supported", cfg.formats.iter().map(|f| Value::Str(tag::MIME, f.to_string())).collect())
        .set("color-supported", Value::Bool(cfg.color))
        .set("copies-supported", Value::Range(1, 99))
        .set_all("sides-supported", kws(&["one-sided"]))
        .set_all("print-color-mode-supported", kws(if cfg.color { &["auto", "color", "monochrome"] } else { &["monochrome"] }))
        .set_all("print-quality-supported", vec![Value::Enum(4), Value::Enum(5)])
        .set("printer-resolution-supported", Value::Resolution(600, 600, 3))
        .set_all("pwg-raster-document-resolution-supported", vec![Value::Resolution(300, 300, 3), Value::Resolution(600, 600, 3)])
        .set_all("pwg-raster-document-type-supported", kws(if cfg.color { &["sgray_8", "srgb_8"] } else { &["sgray_8"] }))
        .set("pwg-raster-document-sheet-back", Value::kw("rotated"))
        .set_all("urf-supported", kws(if cfg.color { &["CP1", "W8", "SRGB24", "RS300-600", "MT1-8", "V1.4"] } else { &["CP1", "W8", "RS300-600", "V1.4"] }))
        .set_all("media-supported", kws(&["na_letter_8.5x11in", "iso_a4_210x297mm", "iso_a5_148x210mm", "na_index-4x6_4x6in", "na_5x7_5x7in", "custom_min_89x127mm", "custom_max_216x676mm"]))
        .set("media-default", Value::kw("iso_a4_210x297mm"))
        .set_all("media-type-supported", kws(&["stationery", "photographic-glossy", "photographic"]))
        .set("media-col-default", col(21000, 29700, std, "stationery"))
        .set_all("media-col-database", vec![
            col(21590, 27940, std, "stationery"), col(21000, 29700, std, "stationery"), col(14800, 21000, std, "stationery"),
            col(10160, 15240, std, "photographic-glossy"), col(10160, 15240, [0; 4], "photographic-glossy"),
            col(12700, 17780, std, "photographic-glossy"), col(12700, 17780, [0; 4], "photographic-glossy"),
        ])
        .set_all("media-top-margin-supported", vec![Value::Int(0), Value::Int(300)])
        .set_all("media-bottom-margin-supported", vec![Value::Int(0), Value::Int(500)])
        .set_all("media-left-margin-supported", vec![Value::Int(0), Value::Int(340)])
        .set_all("media-right-margin-supported", vec![Value::Int(0), Value::Int(340)])
        .set_all("job-creation-attributes-supported", kws(&["copies", "media", "media-col", "print-quality", "print-color-mode", "sides"]))
        .set("output-bin-default", Value::kw("face-up"))
        .set_all("marker-names", ["Nero", "Colore"].map(|n| Value::Str(tag::NAME, n.into())).to_vec())
        .set_all("marker-colors", ["#000000", "#00FFFF#FF00FF#FFFF00"].map(|n| Value::Str(tag::NAME, n.into())).to_vec())
        .set_all("marker-types", kws(&["ink-cartridge", "ink-cartridge"]))
        // Come molte economiche: il livello esatto non è disponibile.
        .set_all("marker-levels", vec![Value::Int(-2), Value::Int(-2)]);
    a
}
