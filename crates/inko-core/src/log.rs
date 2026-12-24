//! Registro breve per la schermata Diagnostica. Resta su disco, così si vede anche cosa è successo
//! prima di una chiusura improvvisa.
//! Non deve mai contenere nomi di file, contenuti o indirizzi: chi scrive usa messaggi tecnici,
//! e comunque ogni riga passa da `redact`.

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static FILE: Mutex<Option<File>> = Mutex::new(None);
const MAX: usize = 400;

fn add(level: &str, msg: &str) {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let line = format!("{:02}:{:02}:{:02}Z {level} {}", t / 3600 % 24, t / 60 % 60, t % 60, redact(msg));
    #[cfg(debug_assertions)]
    eprintln!("{line}");
    if let Some(f) = &mut *FILE.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = writeln!(f, "{line}");
    }
    let mut l = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if l.len() >= MAX {
        l.pop_front();
    }
    l.push_back(line);
}

/// Riprende le ultime righe della volta scorsa e da qui in poi scrive anche su disco.
pub fn persist(path: &Path) {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = old.lines().collect();
    let keep: VecDeque<String> = all[all.len().saturating_sub(MAX / 2)..].iter().map(|s| s.to_string()).collect();
    if let Ok(mut f) = File::create(path) {
        for l in &keep {
            let _ = writeln!(f, "{l}");
        }
        *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
        *LOG.lock().unwrap_or_else(|e| e.into_inner()) = keep;
    }
    std::panic::set_hook(Box::new(|p| {
        let at = p.location().map(|l| format!("{}:{}", l.file().rsplit(['/', '\\']).next().unwrap_or(""), l.line())).unwrap_or_default();
        warn(&format!("errore interno in {at}"));
    }));
}

/// Data di oggi, UTC, dal numero di giorni dal 1970.
pub fn today() -> String {
    let z = (SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) / 86400) as i64 + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{}-{m:02}-{:02}", yoe + era * 400 + i64::from(m <= 2), doy - (153 * mp + 2) / 5 + 1)
}

pub fn info(m: &str) {
    add(" ", m)
}
pub fn warn(m: &str) {
    add("!", m)
}
pub fn lines() -> Vec<String> {
    LOG.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
}

/// Nasconde indirizzi IP, UUID, numeri MAC e percorsi personali.
pub fn redact(s: &str) -> String {
    s.split_inclusive(|c: char| c.is_whitespace() || "()\"'=,;<>{}".contains(c)).map(|w| {
        let end = w.trim_end_matches(|c: char| c.is_whitespace() || "()\"'=,;<>{}".contains(c)).len();
        let (core, tail) = w.split_at(end);
        format!("{}{tail}", redact_word(core))
    }).collect()
}

fn redact_word(w: &str) -> String {
    let hexish = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit());
    if let Some((scheme, rest)) = w.split_once("://") {
        let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let port = host.rsplit_once(':').map(|p| p.1).filter(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty());
        return format!("{scheme}://<indirizzo>{}{path}", port.map(|p| format!(":{p}")).unwrap_or_default());
    }
    let bare = w.trim_matches(['[', ']', '.', ':']);
    let (h, port) = match bare.rsplit_once(':') {
        Some((h, p)) if h.parse::<std::net::Ipv4Addr>().is_ok() => (h, format!(":{p}")),
        _ => (bare, String::new()),
    };
    if h.parse::<std::net::IpAddr>().is_ok() {
        return format!("<indirizzo>{port}");
    }
    let u = w.strip_prefix("urn:uuid:").unwrap_or(w);
    let parts: Vec<&str> = u.split('-').collect();
    if parts.len() == 5 && parts.iter().all(|p| hexish(p)) {
        return "<identificativo>".into();
    }
    let mac: Vec<&str> = w.split([':', '-']).collect();
    if mac.len() == 6 && mac.iter().all(|p| p.len() == 2 && hexish(p)) || w.len() == 12 && hexish(w) && w.chars().any(|c| c.is_ascii_digit()) {
        return "<identificativo>".into();
    }
    if w.contains(r"\") || w.starts_with("/home/") || w.starts_with("/Users/") || w.contains(".local") {
        return "<nascosto>".into();
    }
    w.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_di_oggi() {
        let t = today();
        assert!(t.len() == 10 && t.starts_with("20"), "{t}");
    }

    #[test]
    fn nasconde_i_dati_personali() {
        assert_eq!(redact("errore verso 192.168.1.23:631 (timeout)"), "errore verso <indirizzo>:631 (timeout)");
        assert_eq!(redact("ipp://192.168.1.23:631/ipp/print"), "ipp://<indirizzo>:631/ipp/print");
        assert_eq!(redact("uuid=00000000-0000-1000-8000-f8a26d000001 ok"), "uuid=<identificativo> ok");
        assert_eq!(redact(r"C:\Users\Mario\x.pdf"), "<nascosto>");
        assert_eq!(redact("Canon TS3700 series 300x300dpi"), "Canon TS3700 series 300x300dpi");
        assert_eq!(redact("fe80::1 e F8:A2:6D:00:00:01"), "<indirizzo> e <identificativo>");
    }
}
