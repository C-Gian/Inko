//! Client HTTP/1.1 essenziale per parlare con stampanti e scanner.
//!
//! Scritto a mano per un motivo preciso: con la carta finita la stampante smette di leggere
//! e il socket resta fermo anche per minuti. Qui possiamo misurare i byte davvero accettati,
//! annullare in qualsiasi momento e distinguere "ferma" da "sparita".

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const TICK: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Endpoint {
    pub ip: IpAddr,
    pub port: u16,
    pub tls: bool,
    pub path: String,
}

impl Endpoint {
    fn host(&self) -> String {
        match self.ip {
            IpAddr::V4(a) => format!("{a}:{}", self.port),
            IpAddr::V6(a) => format!("[{a}]:{}", self.port),
        }
    }
    pub fn ipp_uri(&self) -> String {
        format!("{}://{}{}", if self.tls { "ipps" } else { "ipp" }, self.host(), self.path)
    }
}

#[derive(Debug)]
pub enum HttpError {
    /// Nessuna connessione: di certo non è partito nulla.
    Unreachable(String),
    /// Connessione caduta a scambio iniziato.
    Broken(String),
    Cancelled,
    /// La stampante ha risposto, ma con un errore HTTP.
    Status(u16),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::Unreachable(e) => write!(f, "irraggiungibile: {e}"),
            HttpError::Broken(e) => write!(f, "connessione interrotta: {e}"),
            HttpError::Cancelled => write!(f, "annullato"),
            HttpError::Status(s) => write!(f, "HTTP {s}"),
        }
    }
}

trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// Cosa fare mentre la stampante non accetta altri dati.
pub enum Stall {
    Wait,
    GiveUp,
}

pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub content_type: &'a str,
    /// Parte iniziale del corpo (messaggio IPP o XML).
    pub head: &'a [u8],
    /// Documento da inviare dopo la parte iniziale, con la sua lunghezza.
    pub body: Option<(&'a mut dyn Read, u64)>,
    /// Tempo massimo di attesa della risposta.
    pub timeout: Duration,
    pub cancelled: &'a dyn Fn() -> bool,
    /// Byte del documento accettati dalla stampante.
    pub progress: &'a mut dyn FnMut(u64),
    /// Chiamata quando l'invio è fermo da un po': decide se aspettare ancora.
    pub on_stall: &'a mut dyn FnMut(Duration) -> Stall,
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str())
    }
}

fn is_timeout(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

/// Scambio semplice, senza documento allegato.
pub fn simple(ep: &Endpoint, method: &str, path: &str, ctype: &str, body: &[u8], timeout: Duration) -> Result<Response, HttpError> {
    send(ep, Request {
        method, path, content_type: ctype, head: body, body: None, timeout,
        cancelled: &|| false, progress: &mut |_| {}, on_stall: &mut |_| Stall::GiveUp,
    })
}

pub fn send(ep: &Endpoint, req: Request) -> Result<Response, HttpError> {
    let tcp = TcpStream::connect_timeout(&SocketAddr::new(ep.ip, ep.port), CONNECT_TIMEOUT.min(req.timeout))
        .map_err(|e| HttpError::Unreachable(e.to_string()))?;
    let _ = tcp.set_nodelay(true);
    // Tempi brevi: servono per accorgersi presto di annullamenti e blocchi.
    let _ = tcp.set_read_timeout(Some(if ep.tls { Duration::from_secs(8) } else { TICK }));
    let _ = tcp.set_write_timeout(Some(if ep.tls { Duration::from_secs(8) } else { TICK }));
    let mut s: Box<dyn Stream> = if ep.tls {
        // Le stampanti usano certificati autofirmati: in casa non c'è un'autorità che li garantisca.
        // AirPrint e Mopria fanno lo stesso. Non si inviano mai credenziali su questo canale.
        let c = native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
            .build()
            .map_err(|e| HttpError::Unreachable(e.to_string()))?;
        let keep = tcp.try_clone().ok();
        let t = c.connect(&ep.ip.to_string(), tcp).map_err(|e| HttpError::Unreachable(e.to_string()))?;
        if let Some(k) = keep {
            let _ = k.set_read_timeout(Some(TICK));
            let _ = k.set_write_timeout(Some(TICK));
        }
        Box::new(t)
    } else {
        Box::new(tcp)
    };

    let extra = req.body.as_ref().map_or(0, |b| b.1);
    let mut head = format!("{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Inko\r\nConnection: close\r\n", req.method, req.path, ep.host());
    if !req.content_type.is_empty() {
        head += &format!("Content-Type: {}\r\n", req.content_type);
    }
    if req.method != "GET" {
        head += &format!("Content-Length: {}\r\n", req.head.len() as u64 + extra);
    }
    head += "\r\n";
    let mut first = head.into_bytes();
    first.extend(req.head);

    // Se la scrittura fallisce la stampante potrebbe aver già risposto (es. rifiuto immediato):
    // prima di dichiarare la linea caduta si prova a leggere.
    let written = write_all(&mut s, &first, req.cancelled, req.on_stall).and_then(|_| {
        let Some((body, total)) = req.body else { return Ok(()) };
        let mut buf = vec![0u8; 16 * 1024];
        let mut sent = 0u64;
        while sent < total {
            let n = body.read(&mut buf).map_err(|e| HttpError::Broken(format!("lettura locale: {e}")))?;
            if n == 0 {
                return Err(HttpError::Broken("documento più corto del previsto".into()));
            }
            write_all(&mut s, &buf[..n], req.cancelled, req.on_stall)?;
            sent += n as u64;
            (req.progress)(sent);
        }
        Ok(())
    });
    match written {
        Ok(()) => read_response(s, req.timeout, req.cancelled, req.method == "HEAD"),
        Err(HttpError::Broken(e)) => {
            match read_response(s, Duration::from_secs(1), req.cancelled, false) {
                // Una risposta positiva a metà invio non prova nulla: resta una linea caduta.
                Ok(r) if r.status >= 400 => Ok(r),
                _ => Err(HttpError::Broken(e)),
            }
        }
        Err(e) => Err(e),
    }
}

fn write_all(s: &mut Box<dyn Stream>, mut b: &[u8], cancelled: &dyn Fn() -> bool, on_stall: &mut dyn FnMut(Duration) -> Stall) -> Result<(), HttpError> {
    let mut since = Instant::now();
    while !b.is_empty() {
        if cancelled() {
            return Err(HttpError::Cancelled);
        }
        match s.write(b) {
            Ok(0) => return Err(HttpError::Broken("connessione chiusa".into())),
            Ok(n) => {
                b = &b[n..];
                since = Instant::now();
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if is_timeout(&e) => {
                if let Stall::GiveUp = on_stall(since.elapsed()) {
                    return Err(HttpError::Broken("la stampante non accetta più dati".into()));
                }
            }
            Err(e) => return Err(HttpError::Broken(e.to_string())),
        }
    }
    loop {
        match s.flush() {
            Err(e) if is_timeout(&e) && !cancelled() => {}
            Err(e) if is_timeout(&e) => return Err(HttpError::Cancelled),
            Err(e) => return Err(HttpError::Broken(e.to_string())),
            Ok(()) => return Ok(()),
        }
    }
}

/// Lettura che ritenta sui timeout brevi fino alla scadenza complessiva o all'annullamento.
struct Patient<'a> {
    s: Box<dyn Stream>,
    limit: Duration,
    last: Instant,
    cancelled: &'a dyn Fn() -> bool,
}

impl Read for Patient<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.s.read(buf) {
                Ok(n) => {
                    self.last = Instant::now();
                    return Ok(n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if is_timeout(&e) => {
                    if (self.cancelled)() {
                        return Err(io::Error::other("annullato"));
                    }
                    if self.last.elapsed() > self.limit {
                        return Err(io::Error::other("nessuna risposta in tempo"));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

const MAX_BODY: u64 = 512 * 1024 * 1024;

fn read_response(s: Box<dyn Stream>, limit: Duration, cancelled: &dyn Fn() -> bool, no_body: bool) -> Result<Response, HttpError> {
    let mut r = BufReader::new(Patient { s, limit, last: Instant::now(), cancelled });
    parse_response(&mut r, no_body).map_err(|e| if cancelled() { HttpError::Cancelled } else { HttpError::Broken(e.to_string()) })
}

fn line(r: &mut impl BufRead) -> io::Result<String> {
    let mut b = vec![];
    r.by_ref().take(16 * 1024).read_until(b'\n', &mut b)?;
    if b.is_empty() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(String::from_utf8_lossy(&b).trim_end().to_string())
}

fn parse_response(r: &mut impl BufRead, no_body: bool) -> io::Result<Response> {
    loop {
        let first = line(r)?;
        let status: u16 = first.split_whitespace().nth(1).and_then(|s| s.parse().ok())
            .ok_or_else(|| io::Error::other("risposta HTTP non valida"))?;
        let mut headers = vec![];
        loop {
            let l = line(r)?;
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        if (100..200).contains(&status) {
            continue; // 100 Continue: la risposta vera arriva dopo
        }
        let mut resp = Response { status, headers, body: vec![] };
        if no_body || status == 204 || status == 304 {
            return Ok(resp);
        }
        let chunked = resp.header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
        let len = resp.header("content-length").and_then(|v| v.parse::<u64>().ok());
        let mut body = vec![];
        if chunked {
            loop {
                let l = line(r)?;
                let n = u64::from_str_radix(l.split(';').next().unwrap_or("").trim(), 16).map_err(io::Error::other)?;
                if n == 0 {
                    break;
                }
                if body.len() as u64 + n > MAX_BODY {
                    return Err(io::Error::other("risposta troppo grande"));
                }
                if r.by_ref().take(n).read_to_end(&mut body)? as u64 != n {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                line(r).or_else(|e| if e.kind() == io::ErrorKind::UnexpectedEof { Ok(String::new()) } else { Err(e) })?;
            }
        } else if let Some(n) = len {
            if n > MAX_BODY {
                return Err(io::Error::other("risposta troppo grande"));
            }
            if r.by_ref().take(n).read_to_end(&mut body)? as u64 != n {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        } else {
            r.by_ref().take(MAX_BODY).read_to_end(&mut body)?;
        }
        resp.body = body;
        return Ok(resp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legge_risposte_a_pezzi_e_dopo_un_100() {
        let raw = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nciao\r\n5;x=1\r\n Inko\r\n0\r\n\r\n";
        let r = parse_response(&mut &raw[..], false).unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, &b"ciao Inko"[..]));
    }

    #[test]
    fn corpo_troncato_e_un_errore() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nciao";
        assert!(parse_response(&mut &raw[..], false).is_err());
    }
}
