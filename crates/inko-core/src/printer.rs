//! Operazioni IPP verso una singola stampante.

use std::io::Read;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::http::{self, Endpoint, HttpError, Stall};
use crate::ipp::{op, tag, Attrs, Message, Value};

#[derive(Debug)]
pub enum IppError {
    Http(HttpError),
    /// Stato IPP di errore.
    Status(u16),
    Protocol(String),
}

impl From<HttpError> for IppError {
    fn from(e: HttpError) -> Self {
        IppError::Http(e)
    }
}

impl std::fmt::Display for IppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IppError::Http(e) => write!(f, "{e}"),
            IppError::Status(s) => write!(f, "stato IPP 0x{s:04x}"),
            IppError::Protocol(s) => write!(f, "risposta non valida: {s}"),
        }
    }
}

pub mod status {
    pub const NOT_FOUND: u16 = 0x0406;
    pub const GONE: u16 = 0x0407;
    pub const FORMAT: u16 = 0x040A;
    pub const ATTRIBUTES: u16 = 0x040B;
    pub const OP_UNSUPPORTED: u16 = 0x0501;
    pub const UNAVAILABLE: u16 = 0x0502;
    pub const VERSION: u16 = 0x0503;
    pub const NOT_ACCEPTING: u16 = 0x0506;
    pub const BUSY: u16 = 0x0507;
}

const QUICK: Duration = Duration::from_secs(8);

#[derive(Debug, Clone)]
pub struct JobState {
    /// 3 in attesa, 4 trattenuto, 5 in corso, 6 fermo, 7 annullato, 8 interrotto, 9 completato.
    pub state: i32,
    pub reasons: Vec<String>,
    /// Facciate completate, se la stampante le comunica.
    pub impressions: Option<i32>,
}

pub struct Client {
    pub ep: Endpoint,
    pub version: (u8, u8),
}

/// Invio di un documento: sorgente dei byte e controlli.
pub struct Doc<'a> {
    pub format: &'a str,
    pub body: &'a mut dyn Read,
    pub len: u64,
    pub cancelled: &'a dyn Fn() -> bool,
    pub progress: &'a mut dyn FnMut(u64),
    pub on_stall: &'a mut dyn FnMut(Duration) -> Stall,
}

impl Client {
    pub fn new(ep: Endpoint) -> Client {
        Client { ep, version: (2, 0) }
    }

    fn message(&self, code: u16) -> Message {
        static ID: AtomicU32 = AtomicU32::new(1);
        let mut o = Attrs::default();
        o.set("attributes-charset", Value::Str(tag::CHARSET, "utf-8".into()))
            .set("attributes-natural-language", Value::Str(tag::LANGUAGE, "it".into()))
            .set("printer-uri", Value::Str(tag::URI, self.ep.ipp_uri()));
        if code != op::GET_PRINTER_ATTRIBUTES {
            o.set("requesting-user-name", Value::Str(tag::NAME, "Inko".into()));
        }
        Message { version: self.version, code, request_id: ID.fetch_add(1, Ordering::Relaxed), groups: vec![(tag::OPERATION, o)] }
    }

    fn finish(r: http::Response) -> Result<Message, IppError> {
        if r.status != 200 {
            return Err(HttpError::Status(r.status).into());
        }
        let (m, _) = Message::decode(&r.body).map_err(IppError::Protocol)?;
        if m.ok() { Ok(m) } else { Err(IppError::Status(m.code)) }
    }

    fn call(&self, m: Message, timeout: Duration) -> Result<Message, IppError> {
        Self::finish(http::simple(&self.ep, "POST", &self.ep.path, "application/ipp", &m.encode(), timeout)?)
    }

    fn call_doc(&self, m: Message, d: Doc) -> Result<Message, IppError> {
        let head = m.encode();
        Self::finish(http::send(&self.ep, http::Request {
            method: "POST", path: &self.ep.path, content_type: "application/ipp", head: &head,
            body: Some((d.body, d.len)),
            // Alcune stampanti rispondono solo a stampa conclusa.
            timeout: Duration::from_secs(300),
            cancelled: d.cancelled, progress: d.progress, on_stall: d.on_stall,
        })?)
    }

    /// Tutti gli attributi, oppure solo quelli indicati.
    pub fn attributes(&mut self, only: &[&str]) -> Result<Attrs, IppError> {
        let build = |c: &Client, names: &[&str]| {
            let mut m = c.message(op::GET_PRINTER_ATTRIBUTES);
            m.groups[0].1.set_all("requested-attributes", names.iter().map(|n| Value::kw(n)).collect());
            m
        };
        let names: &[&str] = if only.is_empty() { &["all", "media-col-database"] } else { only };
        let timeout = if only.is_empty() { Duration::from_secs(15) } else { QUICK };
        let r = match self.call(build(self, names), timeout) {
            Err(IppError::Status(status::VERSION)) if self.version != (1, 1) => {
                self.version = (1, 1);
                self.call(build(self, names), timeout)
            }
            Err(IppError::Status(s)) if only.is_empty() && s < 0x0500 => self.call(build(self, &["all"]), timeout),
            r => r,
        }?;
        r.group(tag::PRINTER).cloned().ok_or(IppError::Protocol("nessun attributo".into()))
    }

    fn job_message(&self, code: u16, job: i32) -> Message {
        let mut m = self.message(code);
        m.groups[0].1.set("job-id", Value::Int(job));
        m
    }

    fn job_id(m: &Message) -> Result<i32, IppError> {
        m.group(tag::JOB).and_then(|j| j.int("job-id")).ok_or(IppError::Protocol("manca job-id".into()))
    }

    pub fn create_job(&self, name: &str, attrs: Attrs) -> Result<i32, IppError> {
        let mut m = self.message(op::CREATE_JOB);
        m.groups[0].1.set("job-name", Value::Str(tag::NAME, name.into())).set("ipp-attribute-fidelity", Value::Bool(false));
        m.groups.push((tag::JOB, attrs));
        Self::job_id(&self.call(m, Duration::from_secs(20))?)
    }

    pub fn send_document(&self, job: i32, d: Doc) -> Result<(), IppError> {
        let mut m = self.job_message(op::SEND_DOCUMENT, job);
        m.groups[0].1.set("document-format", Value::Str(tag::MIME, d.format.into())).set("last-document", Value::Bool(true));
        self.call_doc(m, d).map(|_| ())
    }

    /// Per le stampanti che non hanno Create-Job.
    pub fn print_job(&self, name: &str, attrs: Attrs, d: Doc) -> Result<i32, IppError> {
        let mut m = self.message(op::PRINT_JOB);
        m.groups[0].1
            .set("job-name", Value::Str(tag::NAME, name.into()))
            .set("ipp-attribute-fidelity", Value::Bool(false))
            .set("document-format", Value::Str(tag::MIME, d.format.into()));
        m.groups.push((tag::JOB, attrs));
        Self::job_id(&self.call_doc(m, d)?)
    }

    pub fn cancel_job(&self, job: i32) -> Result<(), IppError> {
        self.call(self.job_message(op::CANCEL_JOB, job), QUICK).map(|_| ())
    }

    pub fn job(&self, job: i32) -> Result<JobState, IppError> {
        let mut m = self.job_message(op::GET_JOB_ATTRIBUTES, job);
        m.groups[0].1.set_all(
            "requested-attributes",
            ["job-id", "job-state", "job-state-reasons", "job-impressions-completed"].map(Value::kw).to_vec(),
        );
        let r = self.call(m, QUICK)?;
        r.group(tag::JOB).map(job_state).ok_or(IppError::Protocol("nessun lavoro".into()))
    }

    /// Cerca un lavoro per nome, anche tra quelli finiti.
    pub fn find_job(&self, name: &str) -> Result<Option<(i32, JobState)>, IppError> {
        for which in ["not-completed", "completed"] {
            let mut m = self.message(op::GET_JOBS);
            m.groups[0].1.set("which-jobs", Value::kw(which)).set("limit", Value::Int(20)).set_all(
                "requested-attributes",
                ["job-id", "job-name", "job-state", "job-state-reasons", "job-impressions-completed"].map(Value::kw).to_vec(),
            );
            let r = match self.call(m, QUICK) {
                Err(IppError::Status(_)) => continue,
                r => r?,
            };
            let found = r.all(tag::JOB).find(|j| j.str("job-name") == Some(name)).cloned();
            if let Some(j) = found {
                return Ok(j.int("job-id").map(|id| (id, job_state(&j))));
            }
        }
        Ok(None)
    }
}

fn job_state(j: &Attrs) -> JobState {
    JobState { state: j.int("job-state").unwrap_or(5), reasons: j.strs("job-state-reasons"), impressions: j.int("job-impressions-completed") }
}
