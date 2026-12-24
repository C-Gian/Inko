//! Risposte dirette alle ricerche in rete, come fanno le stampanti vere (RFC 6762 §6.7):
//! chi chiede da una porta qualsiasi riceve la risposta al proprio indirizzo.
//! `mdns-sd` risponde solo a tutti insieme, e su Windows quella via passa dal servizio di sistema.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const PORT: u16 = 5353;
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

pub struct Entry {
    /// Per esempio `_ipp._tcp.local`.
    pub kind: String,
    pub txt: Vec<(String, String)>,
}

pub struct Card {
    pub name: String,
    pub host: String,
    pub addr: SocketAddr,
    pub entries: Vec<Entry>,
}

fn encode(labels: &[&str]) -> Vec<u8> {
    let mut v = vec![];
    for l in labels {
        v.push(l.len() as u8);
        v.extend(l.as_bytes());
    }
    v.push(0);
    v
}

fn record(out: &mut Vec<u8>, name: &[u8], kind: u16, data: &[u8]) {
    out.extend(name);
    out.extend(kind.to_be_bytes());
    out.extend([0, 1, 0, 0, 0, 10]); // classe IN, dieci secondi come chiede la norma
    out.extend((data.len() as u16).to_be_bytes());
    out.extend(data);
}

/// Nomi chiesti, in minuscolo e senza compressione (chi chiede per primo non la usa).
fn asked(b: &[u8]) -> Option<Vec<String>> {
    if b.len() < 12 || b[2] & 0x80 != 0 {
        return None;
    }
    let (mut p, mut names) = (12, vec![]);
    for _ in 0..u16::from_be_bytes([b[4], b[5]]) {
        let mut n = vec![];
        loop {
            let l = *b.get(p)? as usize;
            p += 1;
            if l == 0 {
                break;
            }
            if l > 63 {
                return None;
            }
            n.push(String::from_utf8_lossy(b.get(p..p + l)?).to_lowercase());
            p += l;
        }
        p += 4;
        names.push(n.join("."));
    }
    Some(names)
}

fn answer(card: &Card, query: &[u8], ip: Ipv4Addr) -> Option<Vec<u8>> {
    let names = asked(query)?;
    let host: Vec<&str> = card.host.split('.').collect();
    let (mut body, mut count) = (vec![], 0u16);
    for e in &card.entries {
        let kind: Vec<&str> = e.kind.split('.').collect();
        let inst: Vec<&str> = std::iter::once(card.name.as_str()).chain(kind.iter().copied()).collect();
        let full = inst.join(".").to_lowercase();
        if !names.iter().any(|n| *n == e.kind || *n == full || *n == card.host) {
            continue;
        }
        let inst = encode(&inst);
        record(&mut body, &encode(&kind), 12, &inst);
        let mut srv = vec![0, 0, 0, 0];
        srv.extend(card.addr.port().to_be_bytes());
        srv.extend(encode(&host));
        record(&mut body, &inst, 33, &srv);
        let mut txt = vec![];
        for (k, v) in &e.txt {
            let s = format!("{k}={v}");
            txt.push(s.len() as u8);
            txt.extend(s.as_bytes());
        }
        record(&mut body, &inst, 16, &txt);
        record(&mut body, &encode(&host), 1, &ip.octets());
        count += 4;
    }
    if count == 0 {
        return None;
    }
    let mut out = vec![query[0], query[1], 0x84, 0, 0, 0];
    out.extend(count.to_be_bytes());
    out.extend([0, 0, 0, 0]);
    out.extend(body);
    Some(out)
}

pub fn start(card: Card, stop: Arc<AtomicBool>) -> io::Result<()> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(unix)]
    s.set_reuse_port(true)?;
    s.bind(&SocketAddr::from(([0, 0, 0, 0], PORT)).into())?;
    s.set_read_timeout(Some(Duration::from_millis(250)))?;
    for ip in inko_core::mdns::local_ipv4() {
        let _ = s.join_multicast_v4(&GROUP, &ip);
    }
    let s: UdpSocket = s.into();
    std::thread::spawn(move || {
        let mut buf = [0u8; 9000];
        while !stop.load(Ordering::SeqCst) {
            let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
            if from.port() == PORT {
                continue; // a queste risponde già l'annuncio normale
            }
            let ip = match card.addr.ip() {
                IpAddr::V4(a) if !a.is_unspecified() => a,
                _ => match from.ip() {
                    IpAddr::V4(a) => a, // le prove girano sulla stessa macchina
                    _ => continue,
                },
            };
            if let Some(a) = answer(&card, &buf[..n], ip) {
                let _ = s.send_to(&a, from);
            }
        }
    });
    Ok(())
}
