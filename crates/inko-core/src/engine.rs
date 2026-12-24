//! Cuore dell'app: tiene l'elenco delle stampanti, ne segue lo stato, cerca in rete e
//! consegna i lavori. La UI legge un'istantanea serializzabile e manda comandi.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::caps::{normalize_uuid, Caps, Media, Status, StatusKind};
use crate::doc::{parse_pages, Document};
use crate::http::Endpoint;
use crate::jobs::{self, Control, Job, Journal, Phase, Spec};
use crate::printer::{Client, IppError};
use crate::raster::Format;
use crate::spool::{self, Options, Side};
use crate::{log, mdns};

/// Quello che si ricorda di una stampante tra un avvio e l'altro.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    pub id: String,
    pub uuid: String,
    pub name: String,
    pub location: String,
    pub endpoint: Option<Endpoint>,
    /// Nome della stampante in Windows, usata come riserva.
    pub system: Option<String>,
    pub scanner: Option<Endpoint>,
    /// Identificativo WIA dello scanner.
    pub wia: Option<String>,
    pub manual: bool,
}

pub struct Device {
    pub known: Known,
    pub caps: Option<Arc<Caps>>,
    pub status: Status,
    /// Formati dichiarati ma rifiutati alla prova dei fatti.
    pub bad_formats: Vec<Format>,
    /// La strada in uso è quella di Windows.
    pub via_system: bool,
    version: (u8, u8),
    fails: u32,
    /// Quante volte si è chiesto direttamente alla stampante se ha uno scanner.
    scan_asked: u8,
    polling: bool,
    pub(crate) last_poll: Option<Instant>,
    seen: Instant,
}

impl Device {
    fn new(known: Known) -> Device {
        Device {
            via_system: known.endpoint.is_none() && known.system.is_some(),
            known, caps: None, status: Status::of(StatusKind::Searching), bad_formats: vec![], version: (2, 0), fails: 0, scan_asked: 0,
            polling: false, last_poll: None, seen: Instant::now(),
        }
    }
    pub fn client(&self) -> Option<Client> {
        self.known.endpoint.clone().map(|ep| Client { ep, version: self.version })
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    devices: Vec<Known>,
    selected: Option<String>,
}

#[derive(Default)]
pub struct State {
    pub devices: Vec<Device>,
    pub selected: Option<String>,
    pub jobs: Vec<Job>,
    pub controls: HashMap<u32, Arc<Control>>,
    /// La prima ricerca è ancora in corso.
    searching: bool,
    searches: u32,
    next_job: u32,
}

impl State {
    pub fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.known.id == id)
    }
    pub fn device_mut(&mut self, id: &str) -> Option<&mut Device> {
        self.devices.iter_mut().find(|d| d.known.id == id)
    }
    pub fn set_next_job(&mut self, n: u32) {
        self.next_job = self.next_job.max(n);
    }
    pub fn job_mut(&mut self, id: u32) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }
}

pub struct Config {
    pub dir: PathBuf,
    /// Avvisa che lo stato è cambiato.
    pub notify: Box<dyn Fn() + Send + Sync>,
    /// Ricerca in rete attiva. Nei test si spegne.
    pub discover: bool,
}

pub struct Inner {
    pub state: Mutex<State>,
    pub changed: Condvar,
    cfg: Config,
    stop: AtomicBool,
    search_now: AtomicBool,
}

#[derive(Clone)]
pub struct Engine(pub Arc<Inner>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    id: String,
    name: String,
    location: String,
    status: Status,
    caps: Option<Arc<Caps>>,
    can_scan: bool,
    network: bool,
    manual: bool,
    /// Raggiungibile e in grado di stampare senza aiuto.
    printable: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    devices: Vec<DeviceView>,
    selected: Option<String>,
    jobs: Vec<Job>,
    searching: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AddError {
    BadAddress,
    Unreachable,
    NotAPrinter,
    CannotPrint,
}

impl Inner {
    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Modifica lo stato e avvisa tutti.
    pub fn update<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let r = f(&mut self.lock());
        self.changed.notify_all();
        (self.cfg.notify)();
        r
    }

    fn save(&self) {
        // Uno alla volta: scelta dell'utente e ricerca in rete possono salvare nello stesso istante.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let s = self.lock();
        let keep = |d: &&Device| d.known.manual || Some(&d.known.id) == s.selected.as_ref();
        let v = Saved { devices: s.devices.iter().filter(keep).map(|d| d.known.clone()).collect(), selected: s.selected.clone() };
        drop(s);
        write_json(&self.cfg.dir.join("stampanti.json"), &v);
    }

    pub fn journal(&self) -> Journal {
        Journal::new(self.cfg.dir.join("lavori.json"))
    }
}

/// Scrittura atomica: un'interruzione a metà non deve far perdere le impostazioni.
pub fn write_json<T: Serialize>(path: &std::path::Path, v: &T) {
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let tmp = path.with_extension("tmp");
    let r = serde_json::to_vec_pretty(v).map_err(std::io::Error::other).and_then(|b| std::fs::write(&tmp, b)).and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = r {
        log::warn(&format!("salvataggio non riuscito: {}", e.kind()));
    }
}

pub fn read_json<T: serde::de::DeserializeOwned + Default>(path: &std::path::Path) -> T {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

impl Engine {
    pub fn start(cfg: Config) -> Engine {
        let saved: Saved = read_json(&cfg.dir.join("stampanti.json"));
        let discover = cfg.discover;
        let st = State {
            devices: saved.devices.into_iter().map(Device::new).collect(),
            selected: saved.selected,
            searching: discover,
            next_job: 1,
            ..Default::default()
        };
        let e = Engine(Arc::new(Inner { state: Mutex::new(st), changed: Condvar::new(), cfg, stop: false.into(), search_now: false.into() }));
        jobs::recover(&e);
        let i = e.0.clone();
        std::thread::spawn(move || monitor(i));
        if discover {
            let i = e.0.clone();
            std::thread::spawn(move || discovery(i));
        }
        e
    }

    pub fn snapshot(&self) -> Snapshot {
        let s = self.0.lock();
        Snapshot {
            devices: s.devices.iter().map(|d| DeviceView {
                id: d.known.id.clone(),
                name: d.known.name.clone(),
                location: d.known.location.clone(),
                status: d.status.clone(),
                printable: d.caps.as_ref().is_none_or(|c| c.can_print()) || d.known.system.is_some(),
                caps: d.caps.clone(),
                can_scan: d.known.scanner.is_some() || d.known.wia.is_some(),
                network: d.known.endpoint.is_some(),
                manual: d.known.manual,
            }).collect(),
            selected: s.selected.clone(),
            jobs: s.jobs.clone(),
            searching: s.searching,
        }
    }

    pub fn select(&self, id: &str) {
        self.0.update(|s| {
            if let Some(d) = s.device_mut(id) {
                d.last_poll = None;
                s.selected = Some(id.into());
            }
        });
        self.0.save();
    }

    pub fn forget(&self, id: &str) {
        self.0.update(|s| {
            s.devices.retain(|d| d.known.id != id);
            if s.selected.as_deref() == Some(id) {
                s.selected = None;
            }
        });
        self.0.save();
    }

    /// Ricontrolla subito la stampante scelta e rilancia la ricerca.
    pub fn retry(&self) {
        self.0.search_now.store(true, Ordering::SeqCst);
        self.0.update(|s| {
            if let Some(id) = s.selected.clone() {
                if let Some(d) = s.device_mut(&id) {
                    d.last_poll = None;
                    if d.status.kind == StatusKind::Unreachable {
                        d.status = Status::of(StatusKind::Searching);
                        d.fails = 0;
                    }
                }
            } else {
                s.searching = true;
            }
        });
    }

    /// Aggiunta manuale: basta l'indirizzo, il resto si scopre da solo.
    pub fn add_by_address(&self, address: &str) -> Result<String, AddError> {
        let a = address.trim().trim_start_matches("ipp://").trim_start_matches("ipps://").trim_start_matches("http://").trim_start_matches("https://");
        let a = a.split('/').next().unwrap_or("");
        let (host, port) = match a.parse::<std::net::Ipv6Addr>() {
            Ok(_) => (a.to_string(), None),
            Err(_) => match a.rsplit_once(':') {
                Some((h, p)) => (h.trim_matches(['[', ']']).to_string(), Some(p.parse::<u16>().map_err(|_| AddError::BadAddress)?)),
                None => (a.to_string(), None),
            },
        };
        if host.is_empty() {
            return Err(AddError::BadAddress);
        }
        use std::net::ToSocketAddrs;
        let ip: IpAddr = match host.parse() {
            Ok(ip) => ip,
            Err(_) => (host.as_str(), 631).to_socket_addrs().ok().and_then(|mut i| i.next()).ok_or(AddError::BadAddress)?.ip(),
        };
        let (ep, caps, attrs_status, version) = probe(ip, port).ok_or(AddError::Unreachable)?.map_err(|_| AddError::NotAPrinter)?;
        if !caps.can_print() {
            return Err(AddError::CannotPrint);
        }
        let scanner = crate::escl::probe(ip, ep.port);
        let id = device_id(&caps.uuid, &ep);
        self.0.update(|s| {
            let k = Known {
                id: id.clone(), uuid: caps.uuid.clone(), name: display_name(&caps), location: caps.location.clone(),
                endpoint: Some(ep), scanner, manual: true, ..Default::default()
            };
            match s.device_mut(&id) {
                Some(d) => {
                    d.known.endpoint = k.endpoint;
                    d.known.scanner = k.scanner.or(d.known.scanner.take());
                    d.known.manual = true;
                }
                None => s.devices.push(Device::new(k)),
            }
            let d = s.device_mut(&id).unwrap();
            (d.caps, d.status, d.version, d.fails) = (Some(Arc::new(caps)), attrs_status, version, 0);
            s.selected = Some(id.clone());
        });
        self.0.save();
        Ok(id)
    }

    pub fn print(&self, doc: Arc<Document>, title: &str, options: Options) -> Option<u32> {
        let device = self.0.lock().selected.clone()?;
        Some(self.submit(Spec { doc, options, device, skip: 0 }, title))
    }

    fn submit(&self, spec: Spec, title: &str) -> u32 {
        let control = Arc::new(Control::default());
        let id = self.0.update(|s| {
            let id = s.next_job;
            s.next_job += 1;
            s.jobs.push(Job::new(id, title, &spec));
            s.controls.insert(id, control.clone());
            id
        });
        *control.spec.lock().unwrap() = Some(spec.clone());
        let e = self.clone();
        std::thread::spawn(move || jobs::run(e, id, spec, control));
        id
    }

    pub fn cancel(&self, job: u32) {
        let c = self.0.lock().controls.get(&job).cloned();
        if let Some(c) = c {
            c.cancel.store(true, Ordering::SeqCst);
            self.0.update(|s| {
                if let Some(j) = s.job_mut(job) {
                    if j.phase.active() {
                        j.phase = Phase::Canceling;
                    }
                }
            });
        }
    }

    /// I fogli sono stati girati: avanti con i retri.
    pub fn continue_job(&self, job: u32) {
        let c = self.0.lock().controls.get(&job).cloned();
        if let Some(c) = c {
            c.go.store(true, Ordering::SeqCst);
            self.0.update(|_| ());
        }
    }

    /// Toglie dalla lista un lavoro concluso.
    pub fn dismiss(&self, job: u32) {
        self.0.update(|s| {
            if s.jobs.iter().any(|j| j.id == job && !j.phase.active()) {
                s.jobs.retain(|j| j.id != job);
                s.controls.remove(&job);
            }
        });
        self.0.journal().remove(job);
    }

    /// Documento, opzioni e contenuto della facciata `n` di un lavoro, per mostrarne l'anteprima.
    pub fn job_side(&self, job: u32, n: usize) -> Option<(Spec, Option<Media>, Side)> {
        let s = self.0.lock();
        let spec = s.controls.get(&job)?.spec.lock().unwrap().clone()?;
        let caps = s.device(&spec.device).and_then(|d| d.caps.clone());
        drop(s);
        let pages = parse_pages(&spec.options.pages, spec.doc.page_count())?;
        let sides: Vec<Side> = spool::plan(&pages, &spec.options, caps.as_ref().and_then(|c| c.face_down).unwrap_or(false)).concat();
        let side = *sides.get(spec.skip + n).or(sides.last())?;
        let media = caps.and_then(|c| c.media(&spec.options.media).or(c.default_media()).cloned());
        Some((spec, media, side))
    }

    /// Ristampa decisa dall'utente, dall'inizio (0) o dopo le prime `from` facciate di quel lavoro.
    pub fn reprint(&self, job: u32, from: u32) -> Option<u32> {
        let (spec, title) = {
            let s = self.0.lock();
            let j = s.jobs.iter().find(|j| j.id == job && !j.phase.active())?;
            let spec = s.controls.get(&job)?.spec.lock().unwrap().clone()?;
            (spec, j.title.clone())
        };
        self.dismiss(job);
        let skip = if from == 0 { 0 } else { spec.skip + from as usize };
        Some(self.submit(Spec { skip, ..spec }, &title))
    }

    pub fn busy(&self) -> bool {
        self.0.lock().jobs.iter().any(|j| j.phase.active())
    }

    pub fn stop(&self) {
        self.0.stop.store(true, Ordering::SeqCst);
        self.0.changed.notify_all();
    }
}

fn device_id(uuid: &str, ep: &Endpoint) -> String {
    if uuid.is_empty() { format!("{}:{}{}", ep.ip, ep.port, ep.path) } else { uuid.to_string() }
}

fn display_name(c: &Caps) -> String {
    let n = if c.model.is_empty() { &c.name } else { &c.model };
    if n.is_empty() { "Stampante".into() } else { n.clone() }
}

type Probe = (Endpoint, Caps, Status, (u8, u8));

/// Prova i percorsi IPP più comuni. `None` = nessuno risponde a quell'indirizzo.
fn probe(ip: IpAddr, port: Option<u16>) -> Option<Result<Probe, ()>> {
    let mut answered = false;
    for (port, tls) in port.map_or(vec![(631, false), (631, true), (443, true), (80, false)], |p| vec![(p, false), (p, true)]) {
        for path in ["/ipp/print", "/ipp/printer", "/ipp", "/"] {
            let mut c = Client::new(Endpoint { ip, port, tls, path: path.into() });
            match c.attributes(&[]) {
                Ok(a) => return Some(Ok((c.ep, Caps::from_attrs(&a), Status::from_attrs(&a), c.version))),
                Err(IppError::Http(crate::http::HttpError::Unreachable(_))) => break,
                Err(_) => answered = true,
            }
        }
    }
    answered.then_some(Err(()))
}

const STATUS_ATTRS: [&str; 11] = [
    "printer-state", "printer-state-reasons", "printer-is-accepting-jobs", "printer-uuid", "marker-names", "marker-levels",
    "marker-colors", "marker-types", "marker-low-levels", "marker-high-levels", "queued-job-count",
];

fn monitor(i: Arc<Inner>) {
    while !i.stop.load(Ordering::SeqCst) {
        let mut due = vec![];
        {
            let mut s = i.lock();
            let active: Vec<String> = s.jobs.iter().filter(|j| j.phase.active()).map(|j| j.device.clone()).collect();
            let selected = s.selected.clone();
            for d in &mut s.devices {
                let busy = active.contains(&d.known.id);
                if !busy && selected.as_ref() != Some(&d.known.id) || d.polling {
                    continue;
                }
                let every = if busy { 2 } else if d.status.kind == StatusKind::Unreachable { 4 } else { 6 };
                if d.last_poll.is_none_or(|t| t.elapsed() >= Duration::from_secs(every)) {
                    d.polling = true;
                    d.last_poll = Some(Instant::now());
                    due.push(d.known.id.clone());
                }
            }
        }
        for id in due {
            let i = i.clone();
            std::thread::spawn(move || {
                poll(&i, &id);
                if let Some(d) = i.lock().device_mut(&id) {
                    d.polling = false;
                }
            });
        }
        let s = i.lock();
        let _ = i.changed.wait_timeout(s, Duration::from_millis(500));
    }
}

/// Aggiorna stato e capacità di una stampante.
fn poll(i: &Inner, id: &str) {
    let Some((client, full, system)) = i.lock().device(id).map(|d| {
        (d.client(), d.caps.is_none() || d.via_system || d.status.kind == StatusKind::Unreachable, d.known.system.clone())
    }) else { return };

    
    if let Some(mut c) = client {
        match c.attributes(if full { &[] } else { &STATUS_ATTRS }) {
            Ok(a) => {
                let uuid = normalize_uuid(a.str("printer-uuid").unwrap_or(""));
                let status = Status::from_attrs(&a);
                let caps = full.then(|| Caps::from_attrs(&a));
                let done = i.update(|s| {
                    let Some(d) = s.device_mut(id) else { return true };
                    // A quell'indirizzo ora c'è un'altra stampante: la nostra va ricercata.
                    if !uuid.is_empty() && !d.known.uuid.is_empty() && uuid != d.known.uuid {
                        return false;
                    }
                    if let Some(caps) = caps {
                        if d.caps.is_none() {
                            log::info(&format!(
                                "capacità lette: {} · pwg {} · urf {} · pdf {} · jpeg {} · {} formati carta",
                                caps.model, caps.pwg.is_some(), caps.urf.is_some(), caps.pdf, caps.jpeg, caps.media.len()
                            ));
                        }
                        if d.known.uuid.is_empty() {
                            d.known.uuid = uuid;
                        }
                        // Senza un formato utilizzabile resta la strada di Windows, se c'è.
                        d.via_system = !caps.can_print() && d.known.system.is_some();
                        if !d.via_system {
                            d.caps = Some(Arc::new(caps));
                        }
                    }
                    d.version = c.version;
                    d.fails = 0;
                    d.seen = Instant::now();
                    if !d.via_system {
                        if d.status.kind != status.kind || d.status.reasons != status.reasons {
                            log::info(&format!("stato: {:?} {}", status.kind, status.reasons.join(",")));
                        }
                        d.status = status;
                    }
                    !d.via_system
                });
                if done {
                    return;
                }

            }
            Err(e) => {
                let quiet = {
                    let mut s = i.lock();
                    // Durante l'invio molte stampanti accettano una sola connessione: non è un guasto.
                    let sending = s.jobs.iter().any(|j| j.device == id && j.moving());
                    let Some(d) = s.device_mut(id) else { return };
                    if sending {
                        return;
                    }
                    d.fails += 1;
                    d.fails < 2 && d.status.kind != StatusKind::Unreachable
                };
                if quiet {
                    // Un solo pacchetto perso non basta per dare l'allarme: si riprova subito.
                    if let Some(d) = i.lock().device_mut(id) {
                        d.last_poll = None;
                    }
                    return;
                }
                log::warn(&format!("stampante: {e}"));
            }
        }
    }

    if let Some(name) = system {
        if let Some((caps, status)) = crate::system::query(&name) {
            i.update(|s| {
                if let Some(d) = s.device_mut(id) {
                    if !d.via_system {
                        log::info("uso la stampante installata nel sistema");
                    }
                    d.via_system = true;
                    d.caps = Some(Arc::new(caps));
                    d.status = status;
                    d.fails = 0;
                }
            });
            return;
        }
    }
    i.update(|s| {
        if let Some(d) = s.device_mut(id) {
            if d.status.kind != StatusKind::Unreachable {
                log::warn("stato: non raggiungibile, la cerco in rete");
            }
            d.status = Status::of(StatusKind::Unreachable);
        }
    });
}

fn discovery(i: Arc<Inner>) {
    let mut last_scan: Option<Instant> = None;
    let mut last_system: Option<Instant> = None;
    let mut heard = (usize::MAX, usize::MAX);
    while !i.stop.load(Ordering::SeqCst) {
        let asked = i.search_now.swap(false, Ordering::SeqCst);
        let round = i.lock().searches;
        let time = Duration::from_millis(if round == 0 { 1200 } else { 3000 });
        if asked || last_system.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            last_system = Some(Instant::now());
            merge_system(&i);
        }
        #[cfg(windows)]
        let native = std::thread::spawn(move || mdns::system::browse(time));
        #[allow(unused_mut)]
        let mut found = mdns::browse(time);
        let direct = found.len();
        #[cfg(windows)]
        found.extend(native.join().unwrap_or_default());
        if heard != (direct, found.len() - direct) {
            heard = (direct, found.len() - direct);
            log::info(&format!("annunci in rete: {} diretti, {} dal sistema", heard.0, heard.1));
        }
        merge_services(&i, &found);
        // Subito: la scansione degli indirizzi qui sotto dura secondi, e l'app può chiudersi nel frattempo.
        i.save();

        find_scanners(&i);

        // Rete che blocca gli annunci, o indirizzo cambiato: si prova porta per porta.
        let lost = {
            let s = i.lock();
            match &s.selected {
                Some(id) => s.device(id).is_some_and(|d| d.status.kind == StatusKind::Unreachable && d.known.endpoint.is_some()),
                None => !s.devices.iter().any(|d| d.known.endpoint.is_some()),
            }
        };
        if lost && round >= 1 && (asked || last_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(45))) {
            last_scan = Some(Instant::now());
            scan_subnet(&i);
        }

        i.update(|s| {
            s.searches += 1;
            if s.searches >= 2 {
                s.searching = false;
            }
            choose_default(s);
            // Fuori dall'elenco chi non si fa più vivo, tranne le stampanti conosciute.
            let selected = s.selected.clone();
            let active: Vec<String> = s.jobs.iter().map(|j| j.device.clone()).collect();
            s.devices.retain(|d| {
                d.known.manual || d.known.system.is_some() || selected.as_ref() == Some(&d.known.id) || active.contains(&d.known.id)
                    || d.seen.elapsed() < Duration::from_secs(180)
            });
        });
        i.save();
        let pause = if round < 2 { 1 } else if lost { 5 } else { 30 };
        let until = Instant::now() + Duration::from_secs(pause);
        while Instant::now() < until && !i.stop.load(Ordering::SeqCst) && !i.search_now.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// Prima volta: se la scelta è ovvia la fa Inko, altrimenti decide l'utente.
fn choose_default(s: &mut State) {
    if s.selected.is_some() || s.searches < 1 {
        return;
    }
    let net: Vec<_> = s.devices.iter().filter(|d| d.known.endpoint.is_some()).map(|d| d.known.id.clone()).collect();
    if net.len() == 1 {
        s.selected = net.into_iter().next();
    } else if net.is_empty() && s.devices.len() == 1 && !s.searching {
        s.selected = Some(s.devices[0].known.id.clone());
    }
}

fn merge_services(i: &Inner, found: &[mdns::Service]) {
    if found.is_empty() {
        return;
    }
    i.update(|s| {
        for f in found.iter().filter(|f| f.kind.starts_with("_ipp")) {
            let tls = f.kind == "_ipps._tcp";
            let rp = f.txt.get("rp").map(|r| r.trim_matches('/')).unwrap_or("ipp/print");
            let uuid = normalize_uuid(f.txt.get("uuid").map(String::as_str).unwrap_or(""));
            let ep = Endpoint { ip: f.ips[0], port: f.port, tls, path: format!("/{rp}") };
            let id = if uuid.is_empty() { format!("{}/{rp}", f.host.trim_end_matches('.').to_lowercase()) } else { uuid.clone() };
            let name = f.txt.get("ty").filter(|t| !t.is_empty()).unwrap_or(&f.instance).clone();
            let location = f.txt.get("note").cloned().unwrap_or_default();
            let same = |d: &Device| d.known.id == id || !uuid.is_empty() && d.known.uuid == uuid
                || d.known.uuid.is_empty() && d.known.endpoint.as_ref().is_some_and(|e| f.ips.contains(&e.ip) && e.path == ep.path);
            if let Some(d) = s.devices.iter_mut().find(|d| same(d)) {
                d.seen = Instant::now();
                d.known.location = location;
                let cur = d.known.endpoint.clone();
                let still = cur.as_ref().is_some_and(|c| f.ips.contains(&c.ip) && (c.port == f.port || c.tls != tls));
                let healthy = !matches!(d.status.kind, StatusKind::Unreachable | StatusKind::Searching);
                // Si preferisce la connessione semplice; si cambia indirizzo solo se quello attuale non va.
                if cur.is_none() || !still && !healthy || still && !tls && cur.as_ref().is_some_and(|c| c.tls) {
                    if cur.is_some() {
                        log::info("indirizzo della stampante aggiornato");
                    }
                    d.known.endpoint = Some(ep);
                    d.via_system = false;
                    d.last_poll = None;
                }
            } else {
                log::info(&format!("trovata in rete: {name}"));
                s.devices.push(Device::new(Known { id, uuid, name, location, endpoint: Some(ep), ..Default::default() }));
            }
        }
        for f in found.iter().filter(|f| f.kind.starts_with("_uscan")) {
            let tls = f.kind == "_uscans._tcp";
            let uuid = normalize_uuid(f.txt.get("uuid").map(String::as_str).unwrap_or(""));
            let rs = f.txt.get("rs").map(|r| r.trim_matches('/')).filter(|r| !r.is_empty()).unwrap_or("eSCL");
            let ep = Endpoint { ip: f.ips[0], port: f.port, tls, path: format!("/{rs}") };
            let m = s.devices.iter_mut().find(|d| !uuid.is_empty() && d.known.uuid == uuid || d.known.endpoint.as_ref().is_some_and(|e| f.ips.contains(&e.ip)));
            if let Some(d) = m {
                if d.known.scanner.as_ref().is_none_or(|c| c.tls && !tls || !f.ips.contains(&c.ip) || c.tls == tls && c.port != f.port) {
                    d.known.scanner = Some(ep);
                }
            }
        }
    });
}

/// Non tutte annunciano lo scanner, o l'annuncio si perde: alle stampanti trovate lo si chiede direttamente.
fn find_scanners(i: &Inner) {
    let ask: Vec<(String, Endpoint)> = i.lock().devices.iter_mut().filter(|d| d.known.scanner.is_none() && d.caps.is_some() && d.scan_asked < 3).filter_map(|d| {
        let ep = d.known.endpoint.clone()?;
        d.scan_asked += 1;
        Some((d.known.id.clone(), ep))
    }).collect();
    for (id, ep) in ask {
        let Some(sc) = crate::escl::probe(ep.ip, ep.port) else { continue };
        i.update(|s| {
            if let Some(d) = s.device_mut(&id).filter(|d| d.known.scanner.is_none() && d.known.endpoint.as_ref().is_some_and(|e| e.ip == ep.ip)) {
                log::info("scanner trovato chiedendolo alla stampante");
                d.known.scanner = Some(sc);
            }
        });
    }
}

fn norm(s: &str) -> String {
    s.to_lowercase().replace("series", "").chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Unisce le stampanti installate nel sistema a quelle di rete dello stesso modello.
fn merge_system(i: &Inner) {
    let list = crate::system::list();
    let wia = crate::wia::list();
    if list.is_empty() && wia.is_empty() {
        return;
    }
    i.update(|s| {
        for p in list {
            if let Some(d) = s.devices.iter_mut().find(|d| d.known.system.as_deref() == Some(&p.name)) {
                d.seen = Instant::now();
                continue;
            }
            let (a, b) = (norm(&p.name), norm(&p.driver));
            let same: Vec<usize> = s.devices.iter().enumerate().filter(|(_, d)| {
                let m = norm(&d.known.name);
                let ip = d.known.endpoint.as_ref().is_some_and(|e| p.port.contains(&e.ip.to_string()));
                d.known.system.is_none() && d.known.endpoint.is_some() && (ip || m.len() > 4 && (a.contains(&m) || b.contains(&m)))
            }).map(|(n, _)| n).collect();
            if let [one] = same[..] {
                s.devices[one].known.system = Some(p.name);
            } else {
                s.devices.push(Device::new(Known { id: format!("sistema:{}", p.name), name: p.name.clone(), location: p.location, system: Some(p.name), ..Default::default() }));
            }
        }
        for (id, name) in wia {
            let n = norm(&name);
            let hit = s.devices.iter_mut().find(|d| {
                let m = norm(&d.known.name);
                m.len() > 4 && n.len() > 4 && (n.contains(&m) || m.contains(&n))
            });
            if let Some(d) = hit {
                d.known.wia = Some(id);
            }
        }
    });
}

/// Cerca la porta di stampa su tutti gli indirizzi della rete di casa.
fn scan_subnet(i: &Inner) {
    let nets: Vec<_> = mdns::local_ipv4().into_iter().filter(|a| a.is_private()).collect();
    if nets.is_empty() {
        return;
    }
    log::info("ricerca indirizzo per indirizzo nella rete locale");
    let hosts: Vec<IpAddr> = nets.iter().flat_map(|a| {
        let o = a.octets();
        (1..255u8).map(move |n| IpAddr::from([o[0], o[1], o[2], n]))
    }).filter(|h| !nets.iter().any(|n| IpAddr::from(*n) == *h)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let open = Mutex::new(vec![]);
    std::thread::scope(|sc| {
        for _ in 0..64 {
            sc.spawn(|| while let Some(ip) = hosts.get(next.fetch_add(1, Ordering::Relaxed)) {
                if std::net::TcpStream::connect_timeout(&(*ip, 631).into(), Duration::from_millis(500)).is_ok() {
                    open.lock().unwrap().push(*ip);
                }
            });
        }
    });
    for ip in open.into_inner().unwrap() {
        let Some(Ok((ep, caps, status, version))) = probe(ip, Some(631)) else { continue };
        let scanner = crate::escl::probe(ip, ep.port);
        i.update(|s| {
            let id = device_id(&caps.uuid, &ep);
            let hit = s.devices.iter().position(|d| d.known.id == id || !caps.uuid.is_empty() && d.known.uuid == caps.uuid);
            let n = hit.unwrap_or_else(|| {
                s.devices.push(Device::new(Known { id, uuid: caps.uuid.clone(), name: display_name(&caps), location: caps.location.clone(), ..Default::default() }));
                s.devices.len() - 1
            });
            let d = &mut s.devices[n];
            d.known.endpoint = Some(ep);
            if scanner.is_some() {
                d.known.scanner = scanner;
            }
            (d.caps, d.status, d.version, d.fails, d.seen, d.via_system) = (Some(Arc::new(caps)), status, version, 0, Instant::now(), false);
        });
    }
}
