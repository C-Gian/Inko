//! Lavori di stampa: dalla coda alla carta.
//!
//! Regola d'oro: mai stampare due volte da soli. Si ritenta solo quando è certo che nessun
//! byte del documento è arrivato; se l'esito è dubbio il lavoro diventa "incerto" e decide l'utente.

use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::caps::StatusKind;
use crate::doc::{parse_pages, Document};
use crate::engine::{read_json, write_json, Engine, Inner};
use crate::http::{HttpError, Stall};
use crate::ipp::op;
use crate::log;
use crate::printer::{status, Client, Doc, IppError};
use crate::spool::{self, Options, Part, Side, Spool, SpoolError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    Queued,
    Preparing,
    Printing,
    Paused,
    /// Fronte/retro manuale: si aspetta che i fogli vengano girati.
    Flip,
    Canceling,
    Done,
    Canceled,
    Failed,
    Uncertain,
}

impl Phase {
    pub fn active(self) -> bool {
        !matches!(self, Phase::Done | Phase::Canceled | Phase::Failed | Phase::Uncertain)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: u32,
    pub title: String,
    pub device: String,
    pub phase: Phase,
    /// Facciate totali e completate, secondo la stampante.
    pub total: u32,
    pub done: u32,
    /// Avanzamento complessivo, da 0 a 1.
    pub progress: f32,
    /// Motivo della pausa o dell'errore, come codice.
    pub reasons: Vec<String>,
    /// La stampante conta le facciate: `done` è affidabile.
    pub counted: bool,
    /// Si può ristampare (il documento è ancora aperto).
    pub can_reprint: bool,
    pub manual_duplex: bool,
    /// Facciate saltate perché già uscite in una stampa precedente.
    pub first: u32,
    #[serde(skip)]
    last_move: Option<Instant>,
}

impl Job {
    pub fn new(id: u32, title: &str, spec: &Spec) -> Job {
        Job {
            id, title: title.into(), device: spec.device.clone(), phase: Phase::Queued, total: 0, done: 0, progress: 0.0, reasons: vec![],
            counted: false, can_reprint: true, manual_duplex: spec.options.sides == spool::Sides::Manual,
            first: spec.skip as u32, last_move: None,
        }
    }
    /// Sta trasferendo dati in questo momento.
    pub fn moving(&self) -> bool {
        self.phase.active() && self.last_move.is_some_and(|t| t.elapsed() < Duration::from_secs(20))
    }
}

#[derive(Clone)]
pub struct Spec {
    pub doc: Arc<Document>,
    pub options: Options,
    pub device: String,
    /// Facciate da saltare, per riprendere una stampa interrotta.
    pub skip: usize,
}

#[derive(Default)]
pub struct Control {
    pub cancel: AtomicBool,
    pub go: AtomicBool,
    pub spec: Mutex<Option<Spec>>,
}

/// Lavori in volo, scritti su disco: se l'app si chiude di colpo, al riavvio sappiamo che c'è un dubbio.
/// Contiene solo dati tecnici, mai il nome o il contenuto del documento.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    id: u32,
    device: String,
    /// Nome con cui la stampante conosce il lavoro.
    name: String,
    total: u32,
}

pub struct Journal(PathBuf);

impl Journal {
    pub fn new(p: PathBuf) -> Journal {
        Journal(p)
    }
    fn read(&self) -> Vec<Entry> {
        read_json(&self.0)
    }
    fn put(&self, e: Entry) {
        let mut v = self.read();
        v.retain(|x| x.id != e.id);
        v.push(e);
        write_json(&self.0, &v);
    }
    pub fn remove(&self, id: u32) {
        let mut v = self.read();
        let n = v.len();
        v.retain(|x| x.id != id);
        if v.len() != n {
            write_json(&self.0, &v);
        }
    }
}

/// Dopo una chiusura improvvisa: chiede alla stampante com'è finita, altrimenti all'utente.
pub fn recover(e: &Engine) {
    let left = e.0.journal().read();
    if left.is_empty() {
        return;
    }
    {
        let mut s = e.0.lock();
        // I numeri ripartono dopo quelli in sospeso, per non confonderli.
        let max = left.iter().map(|l| l.id).max().unwrap_or(0);
        s.set_next_job(max + 1);
    }
    for l in left {
        let e = e.clone();
        std::thread::spawn(move || {
            let mut finished = false;
            for _ in 0..4 {
                let client = e.0.lock().device(&l.device).and_then(|d| d.client());
                if let Some(Ok(Some((_, j)))) = client.map(|c| c.find_job(&l.name)) {
                    if j.state == 9 {
                        finished = true;
                        break;
                    }
                    if j.state >= 7 {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_secs(3));
            }
            if finished {
                e.0.journal().remove(l.id);
                return;
            }
            log::warn("una stampa era in corso alla chiusura precedente: esito incerto");
            e.0.update(|s| {
                s.jobs.push(Job {
                    id: l.id, title: String::new(), device: l.device, phase: Phase::Uncertain, total: l.total, done: 0, progress: 0.0,
                    reasons: vec!["app-closed".into()], counted: false, can_reprint: false, manual_duplex: false, first: 0, last_move: None,
                })
            });
        });
    }
}

pub enum End {
    Done,
    Canceled,
    Failed(&'static str),
    Uncertain(&'static str),
    /// Formato rifiutato prima di stampare: si può provare il prossimo.
    BadFormat,
}

pub struct Ctx {
    pub i: Arc<Inner>,
    pub id: u32,
    pub device: String,
    pub control: Arc<Control>,
}

impl Ctx {
    pub fn cancelled(&self) -> bool {
        self.control.cancel.load(Ordering::SeqCst)
    }

    /// Aggiorna il lavoro; la fase "annullo" non viene mai scavalcata.
    pub fn set(&self, phase: Phase, f: impl FnOnce(&mut Job)) {
        let cancelled = self.cancelled();
        let mut s = self.i.lock();
        let Some(j) = s.job_mut(self.id) else { return };
        let before = (j.phase, j.done, (j.progress * 200.0) as i32, j.reasons.clone(), j.total);
        j.phase = if cancelled && phase.active() { Phase::Canceling } else { phase };
        f(j);
        let changed = before != (j.phase, j.done, (j.progress * 200.0) as i32, j.reasons.clone(), j.total);
        drop(s);
        if changed {
            self.i.update(|_| ());
        }
    }

    /// Aspetta controllando spesso l'annullamento.
    pub fn sleep(&self, d: Duration) {
        let end = Instant::now() + d;
        while Instant::now() < end && !self.cancelled() {
            std::thread::sleep(Duration::from_millis(50).min(d));
        }
    }

    fn client(&self) -> Option<Client> {
        self.i.lock().device(&self.device).and_then(|d| d.client())
    }

    fn reasons(&self) -> (StatusKind, Vec<String>) {
        self.i.lock().device(&self.device).map_or((StatusKind::Unreachable, vec![]), |d| (d.status.kind, d.status.reasons.clone()))
    }
}

pub fn run(e: Engine, id: u32, spec: Spec, control: Arc<Control>) {
    let c = Ctx { i: e.0.clone(), id, device: spec.device.clone(), control };
    // Una stampa per volta su ogni stampante, nell'ordine di arrivo.
    loop {
        if c.cancelled() {
            break;
        }
        let s = c.i.lock();
        if !s.jobs.iter().any(|j| j.id < id && j.device == c.device && j.phase.active()) {
            break;
        }
        drop(c.i.changed.wait_timeout(s, Duration::from_millis(500)));
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&c, &spec))).unwrap_or(End::Uncertain("internal"));
    // Annullato mentre finiva: conta com'è andata davvero.
    let (phase, reason) = match r {
        End::Done => (Phase::Done, None),
        End::Canceled => (Phase::Canceled, None),
        End::Failed(r) => (Phase::Failed, Some(r)),
        End::BadFormat => (Phase::Failed, Some("format")),
        End::Uncertain(r) => (Phase::Uncertain, Some(r)),
    };
    log::info(&format!("lavoro {id}: {phase:?} {}", reason.unwrap_or("")));
    if phase != Phase::Uncertain {
        c.i.journal().remove(id);
    }
    c.i.update(|s| {
        // Lo stato va riletto subito: finito il lavoro, "In stampa" non è più vero.
        if let Some(d) = s.device_mut(&c.device) {
            d.last_poll = None;
        }
        if let Some(j) = s.job_mut(id) {
            j.phase = phase;
            j.reasons = reason.map(String::from).into_iter().collect();
            if phase == Phase::Done {
                (j.done, j.progress) = (j.total, 1.0);
            }
        }
    });
}

fn work(c: &Ctx, spec: &Spec) -> End {
    if c.cancelled() {
        return End::Canceled;
    }
    // Le capacità possono non essere ancora arrivate, se si stampa appena aperta l'app.
    let start = Instant::now();
    let (caps, via_system, system) = loop {
        let got = c.i.lock().device(&c.device).map(|d| (d.caps.clone(), d.via_system, d.known.system.clone()));
        match got {
            None => return End::Failed("unreachable"),
            Some((Some(caps), v, s)) => break (caps, v, s),
            Some(_) if c.cancelled() => return End::Canceled,
            Some(_) if start.elapsed() > Duration::from_secs(25) => return End::Failed("unreachable"),
            Some(_) => c.sleep(Duration::from_millis(200)),
        }
    };
    let Some(pages) = parse_pages(&spec.options.pages, spec.doc.page_count()) else { return End::Failed("pages") };
    let Some(media) = caps.media(&spec.options.media).or_else(|| caps.default_media()).cloned() else { return End::Failed("media") };
    let mut passes = spool::plan(&pages, &spec.options, caps.face_down.unwrap_or(false));
    if passes.len() == 1 {
        let n = spec.skip.min(passes[0].len().saturating_sub(1));
        passes[0].drain(..n);
    }
    let total: usize = passes.iter().map(Vec::len).sum();
    c.set(Phase::Preparing, |j| j.total = total as u32);

    let mut before = 0;
    for (n, sides) in passes.iter().enumerate() {
        if n > 0 {
            c.control.go.store(false, Ordering::SeqCst);
            c.set(Phase::Flip, |j| j.reasons.clear());
            while !c.control.go.load(Ordering::SeqCst) {
                if c.cancelled() {
                    return End::Canceled;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        }
        let job = spool::Job { doc: &spec.doc, caps: &caps, media: &media, options: &spec.options, sides };
        let r = if via_system {
            let Some(name) = &system else { return End::Failed("unreachable") };
            crate::system::print(c, name, &job, before, total)
        } else {
            over_ipp(c, &job, before, total)
        };
        if !matches!(r, End::Done) {
            return r;
        }
        before += sides.len();
    }
    End::Done
}

fn over_ipp(c: &Ctx, job: &spool::Job, before: usize, total: usize) -> End {
    let mut formats = spool::formats(job.caps);
    if let Some(d) = c.i.lock().device(&c.device) {
        // I formati già rifiutati si provano per ultimi.
        formats.sort_by_key(|f| d.bad_formats.contains(f));
    }
    for f in formats {
        // Una sola facciata: le copie le fa la stampante, se sa farle.
        let n = job.options.copies.max(1);
        let same: Vec<Side>;
        let mut job = spool::Job { ..*job };
        let mut copies = 1;
        if n > 1 && n as i32 <= job.caps.copies_max && job.caps.supports("copies") && job.sides.len() == n as usize && job.sides.iter().all(|s| *s == job.sides[0]) {
            same = vec![job.sides[0]];
            job.sides = &same;
            copies = n;
        }
        let dir = match crate::temp::Dir::new() {
            Ok(d) => d,
            Err(_) => return End::Failed("disk"),
        };
        let t = Instant::now();
        let spool = match job.build(f, dir.path(), &|| c.cancelled(), &mut |_| {}) {
            Ok(s) => s,
            Err(SpoolError::Cancelled) => return End::Canceled,
            Err(SpoolError::Io(e)) => {
                log::warn(&format!("preparazione: {}", e.kind()));
                return End::Failed("disk");
            }
            Err(SpoolError::Doc(e)) => {
                log::warn(&format!("preparazione: {e:?}"));
                return End::Failed("document");
            }
        };
        log::info(&format!(
            "lavoro {}: {} facciate in {} a {} dpi, {} kB in {} ms", c.id, job.sides.len(), f.mime(), spool.dpi,
            spool.parts.iter().map(|p| p.bytes).sum::<u64>() / 1024, t.elapsed().as_millis()
        ));
        let mut done = before;
        let mut end = End::Done;
        for part in &spool.parts {
            end = send_part(c, &job, &spool, part, copies, done, total);
            if !matches!(end, End::Done) {
                break;
            }
            done += part.sides as usize * copies as usize;
        }
        match end {
            End::BadFormat if done == before => {
                log::warn(&format!("{} rifiutato, provo un altro formato", f.mime()));
                if let Some(d) = c.i.lock().device_mut(&c.device) {
                    if !d.bad_formats.contains(&f) {
                        d.bad_formats.push(f);
                    }
                }
            }
            e => return e,
        }
    }
    End::BadFormat
}

fn unique_name() -> String {
    use std::hash::{BuildHasher, Hasher};
    let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("Inko {:08X}", n as u32)
}

/// Quanto aspettare una stampante che non risponde prima di dichiarare l'esito incerto.
fn patience() -> Duration {
    static P: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *P.get_or_init(|| Duration::from_secs(std::env::var("INKO_ATTESA").ok().and_then(|v| v.parse().ok()).unwrap_or(45)))
}

struct Sending {
    sent: AtomicU64,
    finished: AtomicBool,
    result: Mutex<Option<Result<Option<i32>, IppError>>>,
    /// Ultima volta che la stampante ha dato segni di vita.
    contact: Mutex<Instant>,
    abandon: AtomicBool,
}

fn send_part(c: &Ctx, job: &spool::Job, spool: &Spool, part: &Part, copies: u32, before: usize, total: usize) -> End {
    let name = unique_name();
    let attrs = job.attributes(spool.format, spool.dpi, copies);
    let two_steps = job.caps.ops.contains(&(op::CREATE_JOB as i32)) && job.caps.ops.contains(&(op::SEND_DOCUMENT as i32));

    // Fino a quando il documento non parte, riprovare è sicuro.
    let mut remote = None;
    if two_steps {
        let start = Instant::now();
        loop {
            if c.cancelled() {
                return End::Canceled;
            }
            let Some(client) = c.client() else { return End::Failed("unreachable") };
            match client.create_job(&name, attrs.clone()) {
                Ok(id) => {
                    remote = Some(id);
                    break;
                }
                Err(IppError::Http(e)) => {
                    log::warn(&format!("lavoro {}: {e}", c.id));
                    c.set(Phase::Paused, |j| j.reasons = vec!["offline".into()]);
                    if start.elapsed() > patience() {
                        return End::Failed("unreachable");
                    }
                }
                Err(IppError::Status(status::BUSY | status::NOT_ACCEPTING | status::UNAVAILABLE)) => {
                    let (_, mut r) = c.reasons();
                    if r.is_empty() {
                        r.push("busy".into());
                    }
                    c.set(Phase::Paused, |j| j.reasons = r);
                    if start.elapsed() > Duration::from_secs(600) {
                        return End::Failed("busy");
                    }
                }
                Err(IppError::Status(status::FORMAT)) => return End::BadFormat,
                Err(e) => {
                    log::warn(&format!("lavoro {}: {e}", c.id));
                    return End::Failed("rejected");
                }
            }
            c.sleep(Duration::from_secs(2));
        }
    }

    c.i.journal().put(Entry { id: c.id, device: c.device.clone(), name: name.clone(), total: total as u32 });
    c.set(Phase::Printing, |j| {
        j.reasons.clear();
        j.last_move = Some(Instant::now());
    });
    let s = Sending {
        sent: 0.into(), finished: false.into(), result: Mutex::new(None), contact: Mutex::new(Instant::now()), abandon: false.into(),
    };
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let r = send(c, &s, &name, &attrs, spool, part, remote);
            *s.result.lock().unwrap() = Some(r);
            s.finished.store(true, Ordering::SeqCst);
        });
        let end = watch(c, &s, &name, part, copies, remote, before, total);
        s.abandon.store(true, Ordering::SeqCst);
        end
    })
}

/// Invia il documento. Ritenta solo se la connessione non si è mai aperta.
fn send(c: &Ctx, s: &Sending, name: &str, attrs: &crate::ipp::Attrs, spool: &Spool, part: &Part, remote: Option<i32>) -> Result<Option<i32>, IppError> {
    let start = Instant::now();
    loop {
        let client = c.client().ok_or(IppError::Http(HttpError::Unreachable("stampante rimossa".into())))?;
        let mut file = File::open(&part.path).map_err(|e| IppError::Protocol(e.to_string()))?;
        let stop = || c.cancelled() || s.abandon.load(Ordering::SeqCst);
        let doc = Doc {
            format: spool.format.mime(),
            body: &mut file,
            len: part.bytes,
            cancelled: &stop,
            progress: &mut |n| {
                s.sent.store(n, Ordering::SeqCst);
                *s.contact.lock().unwrap() = Instant::now();
            },
            // Ferma ma viva (carta finita): si aspetta quanto serve. Sparita: si lascia perdere.
            on_stall: &mut |_| if s.contact.lock().unwrap().elapsed() > patience() { Stall::GiveUp } else { Stall::Wait },
        };
        let r = match remote {
            Some(id) => client.send_document(id, doc).map(|_| Some(id)),
            None => client.print_job(name, attrs.clone(), doc).map(Some),
        };
        match r {
            Err(IppError::Http(HttpError::Unreachable(e))) if start.elapsed() < patience() && !stop() => {
                log::warn(&format!("lavoro {}: {e}", c.id));
                std::thread::sleep(Duration::from_secs(1));
            }
            // Occupata prima di leggere qualsiasi cosa: anche qui è sicuro riprovare.
            Err(IppError::Status(status::BUSY | status::NOT_ACCEPTING)) if start.elapsed() < Duration::from_secs(600) && !stop() => {
                s.sent.store(0, Ordering::SeqCst);
                std::thread::sleep(Duration::from_secs(3));
            }
            r => return r,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn watch(c: &Ctx, s: &Sending, name: &str, part: &Part, copies: u32, mut remote: Option<i32>, before: usize, total: usize) -> End {
    let mut ended: Option<(Instant, Result<(), IppError>)> = None;
    let mut cancel_at: Option<Instant> = None;
    let mut idle_since: Option<Instant> = None;
    let mut last_query: Option<Instant> = None;
    let mut last_sent = 0;
    let mut vague: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if ended.is_none() && s.finished.load(Ordering::SeqCst) {
            let r = s.result.lock().unwrap().take().unwrap();
            if let Ok(Some(id)) = r {
                remote = Some(id);
            }
            if let Err(e) = &r {
                log::warn(&format!("lavoro {}: invio terminato con {e}", c.id));
            }
            ended = Some((Instant::now(), r.map(|_| ())));
            last_query = None;
        }
        if c.cancelled() && cancel_at.is_none() {
            cancel_at = Some(Instant::now());
            last_query = None;
            if remote.is_none() {
                remote = c.client().and_then(|p| p.find_job(name).ok().flatten()).map(|j| j.0);
            }
            if let (Some(p), Some(id)) = (c.client(), remote) {
                if let Err(e) = p.cancel_job(id) {
                    log::warn(&format!("annullamento: {e}"));
                }
            }
        }

        // Nessun documento partito: esito certo.
        if let Some((_, Err(IppError::Http(HttpError::Unreachable(_))))) = &ended {
            if let (Some(p), Some(id)) = (c.client(), remote) {
                let _ = p.cancel_job(id);
            }
            return if c.cancelled() { End::Canceled } else { End::Failed("unreachable") };
        }

        let sent = s.sent.load(Ordering::SeqCst);
        let moved = sent != last_sent;
        last_sent = sent;
        if last_query.is_some_and(|t| t.elapsed() < Duration::from_millis(900)) {
            if moved {
                if let Some(j) = c.i.lock().job_mut(c.id) {
                    j.last_move = Some(Instant::now());
                }
                progress(c, None, sent, part, copies, before, total);
            }
            continue;
        }
        last_query = Some(Instant::now());

        let Some(client) = c.client() else { return End::Uncertain("lost") };
        let state = match remote {
            Some(id) => client.job(id),
            None => client.find_job(name).and_then(|j| j.map(|j| {
                remote = Some(j.0);
                j.1
            }).ok_or(IppError::Status(status::NOT_FOUND))),
        };
        if state.is_ok() || matches!(state, Err(IppError::Status(_))) {
            *s.contact.lock().unwrap() = Instant::now();
        }
        let silent = s.contact.lock().unwrap().elapsed();
        let sent_ok = matches!(ended, Some((_, Ok(()))));
        let (kind, reasons) = c.reasons();

        if let Ok(j) = &state {
            progress(c, j.impressions, sent, part, copies, before, total);
            let printed = j.impressions.unwrap_or(0);
            match j.state {
                7 => return if c.cancelled() { End::Canceled } else { End::Failed("canceled-on-printer") },
                8 => {
                    if c.cancelled() {
                        return End::Canceled;
                    }
                    let format = j.reasons.iter().any(|r| r.contains("document-format") || r.contains("unsupported-document"))
                        || matches!(ended, Some((_, Err(IppError::Status(status::FORMAT)))));
                    if format && printed == 0 {
                        return End::BadFormat;
                    }
                    return End::Failed("interrupted");
                }
                9 => return End::Done,
                _ => {}
            }
        }

        match &ended {
            Some((_, Err(IppError::Status(status::FORMAT)))) => return End::BadFormat,
            Some((_, Err(IppError::Status(_) | IppError::Protocol(_)))) if state.is_err() => return End::Failed("rejected"),
            // Linea caduta a metà: si dà tempo alla stampante di dire com'è andata, poi si chiede.
            Some((t, Err(_))) if cancel_at.is_none() && t.elapsed() > patience() => return End::Uncertain("connection"),
            Some((t, Ok(()))) => match &state {
                // Alcune stampanti cancellano subito i lavori conclusi.
                Err(IppError::Status(status::NOT_FOUND | status::GONE)) => return End::Done,
                Err(IppError::Status(_)) if kind == StatusKind::Ready && t.elapsed() > Duration::from_secs(8) => return End::Done,
                // Lavoro "in corso" con la stampante ferma e pronta da un minuto: è finito.
                Ok(j) if j.state == 5 && kind == StatusKind::Ready => {
                    if idle_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(60) {
                        return End::Done;
                    }
                }
                _ => idle_since = None,
            },
            _ => {}
        }
        if let Some(t) = cancel_at {
            if t.elapsed() > Duration::from_secs(20) {
                // L'invio è fermo e la stampante è stata avvisata: di più non possiamo sapere.
                return if state.is_ok() || sent == 0 { End::Canceled } else { End::Uncertain("cancel") };
            }
            continue;
        }
        if silent > patience() * if sent_ok { 3 } else { 1 } && ended.is_some() {
            return End::Uncertain("connection");
        }

        if silent > Duration::from_secs(8) {
            c.set(Phase::Paused, |j| j.reasons = vec!["offline".into()]);
        } else if kind == StatusKind::Attention || matches!(&state, Ok(j) if j.state == 6) {
            // Ferma senza un motivo: lo si chiede subito, e si aspetta un momento prima di dirlo all'utente.
            if reasons.is_empty() && vague.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(2) {
                if let Some(d) = c.i.lock().device_mut(&c.device) {
                    d.last_poll = None;
                }
                continue;
            }
            c.set(Phase::Paused, |j| if !reasons.is_empty() { j.reasons = reasons });
        } else {
            vague = None;
            c.set(Phase::Printing, |j| j.reasons.clear());
        }
    }
}

/// Avanzamento: facciate contate dalla stampante, affinate con i dati che ha accettato.
fn progress(c: &Ctx, impressions: Option<i32>, sent: u64, part: &Part, copies: u32, before: usize, total: usize) {
    let sides = (part.sides * copies) as f32;
    let ratio = sent as f32 / part.bytes.max(1) as f32;
    let mut s = c.i.lock();
    let Some(j) = s.job_mut(c.id) else { return };
    if let Some(n) = impressions {
        j.counted |= n > 0;
        let n = (n.max(0) as f32).min(sides);
        j.done = j.done.max(before as u32 + n as u32);
    }
    let printed = (j.done as f32 - before as f32).max(0.0);
    let part_progress = if j.counted || impressions.is_some() { printed.max((ratio * sides).min(printed + 0.9)) } else { (ratio * sides).min(sides - 0.1) };
    let p = ((before as f32 + part_progress) / total.max(1) as f32).clamp(0.0, 0.995);
    let changed = (p - j.progress).abs() > 0.002;
    j.progress = j.progress.max(p);
    drop(s);
    if changed {
        c.i.update(|_| ());
    }
}
