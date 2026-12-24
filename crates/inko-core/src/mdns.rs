//! Ricerca in rete locale (mDNS / DNS-SD).
//!
//! La domanda parte da una porta effimera: le stampanti rispondono direttamente al mittente
//! (RFC 6762 §6.7), quindi non serve occupare la porta 5353 né aprire il firewall.
//! Su Windows si affianca il servizio DNS di sistema, già autorizzato nel firewall.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

pub const SERVICES: [&str; 4] = ["_ipp._tcp.local", "_ipps._tcp.local", "_uscan._tcp.local", "_uscans._tcp.local"];

#[derive(Debug, Clone, PartialEq)]
pub struct Service {
    pub kind: String,
    pub instance: String,
    pub host: String,
    pub port: u16,
    pub ips: Vec<IpAddr>,
    pub txt: HashMap<String, String>,
}

const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const A: u16 = 1;
const AAAA: u16 = 28;

#[derive(Default)]
struct Records {
    ptr: Vec<(String, String)>,
    srv: HashMap<String, (String, u16)>,
    txt: HashMap<String, HashMap<String, String>>,
    ip: HashMap<String, Vec<IpAddr>>,
}

pub fn query(names: &[(String, u16)]) -> Vec<u8> {
    let mut q = vec![0, 0, 0, 0];
    q.extend((names.len() as u16).to_be_bytes());
    q.extend([0; 6]);
    for (n, t) in names {
        for l in labels(n) {
            let b = l.as_bytes();
            q.push(b.len().min(63) as u8);
            q.extend(&b[..b.len().min(63)]);
        }
        q.push(0);
        q.extend(t.to_be_bytes());
        // Bit alto: risposta diretta al mittente.
        q.extend(0x8001u16.to_be_bytes());
    }
    q
}

/// I nomi di istanza contengono punti e spazi: il tipo di servizio inizia dal primo "._".
fn labels(n: &str) -> Vec<String> {
    match n.find("._") {
        Some(i) => std::iter::once(n[..i].to_string()).chain(n[i + 1..].split('.').map(String::from)).collect(),
        None => n.split('.').map(String::from).collect(),
    }
}

fn name(b: &[u8], mut p: usize) -> Option<(String, usize)> {
    let (mut out, mut end, mut hops) = (String::new(), None, 0);
    loop {
        let n = *b.get(p)? as usize;
        if n == 0 {
            return Some((out, end.unwrap_or(p + 1)));
        }
        if n & 0xC0 == 0xC0 {
            end.get_or_insert(p + 2);
            p = (n & 0x3F) << 8 | *b.get(p + 1)? as usize;
            hops += 1;
            if hops > 32 {
                return None;
            }
            continue;
        }
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(&String::from_utf8_lossy(b.get(p + 1..p + 1 + n)?));
        p += 1 + n;
    }
}

fn parse(b: &[u8], r: &mut Records) -> Option<()> {
    let u16_ = |p: usize| Some(u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?));
    if b.get(2)? & 0x80 == 0 {
        return None; // è una domanda di qualcun altro
    }
    let mut p = 12;
    for _ in 0..u16_(4)? {
        p = name(b, p)?.1 + 4;
    }
    for _ in 0..u16_(6)? as u32 + u16_(8)? as u32 + u16_(10)? as u32 {
        let (n, q) = name(b, p)?;
        let (t, len) = (u16_(q)?, u16_(q + 8)? as usize);
        let d = q + 10;
        let data = b.get(d..d + len)?;
        let key = n.to_lowercase();
        match t {
            PTR => {
                let v = (key, name(b, d)?.0);
                if !r.ptr.contains(&v) {
                    r.ptr.push(v);
                }
            }
            SRV => {
                r.srv.insert(key, (name(b, d + 6)?.0, u16_(d + 4)?));
            }
            TXT => {
                r.txt.insert(key, parse_txt(data));
            }
            A if len == 4 => add_ip(r, key, IpAddr::from(<[u8; 4]>::try_from(data).ok()?)),
            AAAA if len == 16 => add_ip(r, key, IpAddr::from(<[u8; 16]>::try_from(data).ok()?)),
            _ => {}
        }
        p = d + len;
    }
    Some(())
}

fn add_ip(r: &mut Records, host: String, ip: IpAddr) {
    let v = r.ip.entry(host).or_default();
    if !v.contains(&ip) {
        v.push(ip);
    }
}

fn parse_txt(mut d: &[u8]) -> HashMap<String, String> {
    let mut m = HashMap::new();
    while let Some((&n, rest)) = d.split_first() {
        let n = (n as usize).min(rest.len());
        let s = String::from_utf8_lossy(&rest[..n]).into_owned();
        if let Some((k, v)) = s.split_once('=') {
            m.entry(k.to_lowercase()).or_insert_with(|| v.trim().to_string());
        }
        d = &rest[n..];
    }
    m
}

pub fn local_ipv4() -> Vec<Ipv4Addr> {
    let mut v: Vec<Ipv4Addr> = if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter_map(|i| match i.ip() {
        IpAddr::V4(a) if !a.is_loopback() => Some(a),
        _ => None,
    }).collect();
    v.dedup();
    v
}

/// Interroga la rete per `time` e restituisce i servizi trovati.
pub fn browse(time: Duration) -> Vec<Service> {
    let dest = SocketAddr::from(([224, 0, 0, 251], 5353));
    let mut socks = vec![];
    for ip in local_ipv4() {
        if let Ok(s) = UdpSocket::bind((ip, 0)) {
            let _ = s.set_nonblocking(true);
            let _ = s.set_multicast_ttl_v4(255);
            // Senza questo, con una VPN o una macchina virtuale la domanda può uscire dalla scheda sbagliata.
            let _ = socket2::SockRef::from(&s).set_multicast_if_v4(&ip);
            socks.push(s);
        }
    }
    // Chi risponde solo in multicast si sente sulla porta standard, condivisa con gli altri.
    #[cfg(not(windows))]
    if let Ok(s) = shared_socket() {
        socks.push(s);
    }
    let first = query(&SERVICES.map(|s| (s.to_string(), PTR)));
    let mut rec = Records::default();
    let start = Instant::now();
    let mut sent = 0;
    let mut buf = vec![0u8; 9000];
    while start.elapsed() < time {
        // Più invii: il Wi-Fi perde facilmente i pacchetti multicast.
        if start.elapsed() >= Duration::from_millis([0, 350, 1000, 2000].get(sent).copied().unwrap_or(u64::MAX)) {
            sent += 1;
            let mut msgs = vec![first.clone()];
            let missing = missing(&rec);
            if !missing.is_empty() {
                msgs.extend(missing.chunks(8).map(query));
            }
            for s in &socks {
                for m in &msgs {
                    let _ = s.send_to(m, dest);
                }
            }
        }
        let mut any = false;
        for s in &socks {
            while let Ok((n, _)) = s.recv_from(&mut buf) {
                any = true;
                let _ = parse(&buf[..n], &mut rec);
            }
        }
        if !any {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    services(&rec)
}

#[cfg(not(windows))]
fn shared_socket() -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    s.set_reuse_port(true)?;
    s.set_nonblocking(true)?;
    s.bind(&SocketAddr::from(([0, 0, 0, 0], 5353)).into())?;
    for ip in local_ipv4() {
        let _ = s.join_multicast_v4(&Ipv4Addr::new(224, 0, 0, 251), &ip);
    }
    Ok(s.into())
}

/// Domande di completamento per le istanze di cui manca ancora qualcosa.
fn missing(r: &Records) -> Vec<(String, u16)> {
    let mut q = vec![];
    for (_, inst) in &r.ptr {
        let k = inst.to_lowercase();
        match r.srv.get(&k) {
            None => q.push((inst.clone(), SRV)),
            Some((h, _)) if !r.ip.contains_key(&h.to_lowercase()) => q.push((h.clone(), A)),
            _ => {}
        }
        if !r.txt.contains_key(&k) {
            q.push((inst.clone(), TXT));
        }
    }
    q
}

fn services(r: &Records) -> Vec<Service> {
    r.ptr.iter().filter_map(|(kind, inst)| {
        let kind = kind.strip_suffix(".local").unwrap_or(kind).to_string();
        SERVICES.iter().find(|s| s.starts_with(&kind))?;
        let k = inst.to_lowercase();
        let (host, port) = r.srv.get(&k)?.clone();
        let mut ips = r.ip.get(&host.to_lowercase())?.clone();
        // IPv4 prima: gli indirizzi IPv6 locali richiedono l'interfaccia e spesso non bastano.
        ips.retain(|i| !matches!(i, IpAddr::V6(a) if a.segments()[0] & 0xFFC0 == 0xFE80));
        ips.sort_by_key(|i| i.is_ipv6());
        if ips.is_empty() || port == 0 {
            return None;
        }
        let instance = inst.split("._").next().unwrap_or(inst).to_string();
        Some(Service { kind, instance, host, port, ips, txt: r.txt.get(&k).cloned().unwrap_or_default() })
    }).collect()
}

/// Ricerca tramite il servizio DNS di Windows.
#[cfg(windows)]
pub mod system {
    use super::*;
    use std::ffi::c_void;
    use std::sync::{Arc, Mutex};
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::NetworkManagement::Dns::*;

    type Found = Arc<Mutex<(Vec<String>, Vec<Service>)>>;

    struct Ctx {
        found: Found,
        kind: String,
    }

    unsafe extern "system" fn on_browse(_status: u32, ctx: *const c_void, rec: *const DNS_RECORDW) {
        let ctx = &*(ctx as *const Ctx);
        let mut r = rec;
        while !r.is_null() {
            if (*r).wType == DNS_TYPE_PTR.0 {
                let n = (*r).Data.PTR.pNameHost;
                if !n.is_null() {
                    let n = n.to_string().unwrap_or_default();
                    let mut f = ctx.found.lock().unwrap_or_else(|e| e.into_inner());
                    if !n.is_empty() && !f.0.contains(&n) {
                        f.0.push(n);
                    }
                }
            }
            r = (*r).pNext;
        }
        if !rec.is_null() {
            DnsFree(Some(rec as *const c_void), DnsFreeRecordList);
        }
    }

    unsafe extern "system" fn on_resolve(status: u32, ctx: *const c_void, inst: *const DNS_SERVICE_INSTANCE) {
        if status != 0 || inst.is_null() {
            return;
        }
        let ctx = &*(ctx as *const Ctx);
        let i = &*inst;
        let s = |p: PWSTR| if p.is_null() { String::new() } else { p.to_string().unwrap_or_default() };
        let mut ips = vec![];
        if !i.ip4Address.is_null() {
            // L'indirizzo arriva già in ordine di rete.
            ips.push(IpAddr::from((*i.ip4Address).to_ne_bytes()));
        }
        let mut txt = HashMap::new();
        for k in 0..i.dwPropertyCount as usize {
            let (key, val) = (*i.keys.add(k), *i.values.add(k));
            txt.insert(s(key).to_lowercase(), s(val).trim().to_string());
        }
        let full = s(i.pszInstanceName);
        let svc = Service {
            kind: ctx.kind.clone(),
            instance: full.split("._").next().unwrap_or("").to_string(),
            host: s(i.pszHostName),
            port: i.wPort,
            ips,
            txt,
        };
        if svc.port != 0 {
            ctx.found.lock().unwrap_or_else(|e| e.into_inner()).1.push(svc);
        }
        DnsServiceFreeInstance(inst);
    }

    /// I contesti restano allocati: Windows può richiamarci anche dopo l'annullamento.
    /// Sono poche decine di byte e la ricerca di sistema si fa una volta ogni tanto.
    fn ctx(found: &Found, kind: &str) -> *mut c_void {
        Box::into_raw(Box::new(Ctx { found: found.clone(), kind: kind.into() })) as *mut c_void
    }

    pub fn browse(time: Duration) -> Vec<Service> {
        let mut all = vec![];
        let mut running = vec![];
        for s in SERVICES {
            let kind = s.strip_suffix(".local").unwrap();
            let found: Found = Default::default();
            let q = HSTRING::from(s);
            let req = DNS_SERVICE_BROWSE_REQUEST {
                Version: DNS_QUERY_REQUEST_VERSION1.0,
                InterfaceIndex: 0,
                QueryName: PCWSTR(q.as_ptr()),
                Anonymous: DNS_SERVICE_BROWSE_REQUEST_0 { pBrowseCallback: Some(on_browse) },
                pQueryContext: ctx(&found, kind),
            };
            let cancel = Box::into_raw(Box::new(DNS_SERVICE_CANCEL::default()));
            unsafe {
                let r = DnsServiceBrowse(&req, cancel);
                if r != 9506 {
                    crate::log::warn(&format!("ricerca di sistema non disponibile ({r})"));
                    continue;
                }
            }
            running.push((kind, found, cancel, 0usize));
        }
        let start = Instant::now();
        while start.elapsed() < time {
            std::thread::sleep(Duration::from_millis(100));
            for (kind, found, _, done) in &mut running {
                let names = found.lock().unwrap_or_else(|e| e.into_inner()).0.clone();
                for n in &names[*done..] {
                    let q = HSTRING::from(n.as_str());
                    let req = DNS_SERVICE_RESOLVE_REQUEST {
                        Version: DNS_QUERY_REQUEST_VERSION1.0,
                        InterfaceIndex: 0,
                        QueryName: PWSTR(q.as_ptr() as *mut u16),
                        pResolveCompletionCallback: Some(on_resolve),
                        pQueryContext: ctx(found, kind),
                    };
                    let cancel = Box::into_raw(Box::new(DNS_SERVICE_CANCEL::default()));
                    unsafe {
                        DnsServiceResolve(&req, cancel);
                    }
                    std::mem::forget(q);
                }
                *done = names.len();
            }
        }
        for (_, found, cancel, _) in running {
            unsafe {
                let _ = DnsServiceBrowseCancel(cancel);
            }
            all.append(&mut found.lock().unwrap_or_else(|e| e.into_inner()).1);
        }
        // A volte Windows trova il servizio ma non dà l'indirizzo: lo si chiede con il nome.
        all.retain_mut(|s| {
            if s.ips.is_empty() {
                use std::net::ToSocketAddrs;
                s.ips = (s.host.trim_end_matches('.'), s.port).to_socket_addrs().map(|a| a.map(|a| a.ip()).filter(|i| i.is_ipv4()).collect()).unwrap_or_default();
            }
            !s.ips.is_empty()
        });
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legge_una_risposta_con_nomi_compressi() {
        let mut b = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
        let ty = b.len();
        for l in ["_ipp", "_tcp", "local"] {
            b.push(l.len() as u8);
            b.extend(l.as_bytes());
        }
        b.push(0);
        let rr = |b: &mut Vec<u8>, t: u16, d: &[u8]| {
            b.extend(t.to_be_bytes());
            b.extend([0, 1, 0, 0, 0, 120]);
            b.extend((d.len() as u16).to_be_bytes());
            b.extend(d);
        };
        let inst_name = "Canon St. 2";
        let inst = [&[inst_name.len() as u8], inst_name.as_bytes(), &[0xC0, ty as u8]].concat();
        let at = b.len() + 10;
        rr(&mut b, PTR, &inst);
        let ptr = [0xC0, at as u8];
        let host = [&[5u8], &b"canon"[..], &[0xC0, ty as u8 + 10]].concat();
        b.extend(ptr);
        rr(&mut b, SRV, &[&[0, 0, 0, 0, 0x02, 0x77], &host[..]].concat());
        b.extend(ptr);
        rr(&mut b, TXT, b"\x0crp=ipp/print\x09UUID=abcd");
        b.extend(&host);
        rr(&mut b, A, &[10, 0, 0, 9]);
        let mut r = Records::default();
        parse(&b, &mut r).unwrap();
        let s = services(&r);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].instance.as_str(), s[0].port, s[0].host.as_str()), (inst_name, 631, "canon.local"));
        assert_eq!(s[0].txt["rp"], "ipp/print");
        assert_eq!(s[0].txt["uuid"], "abcd");
        assert_eq!(s[0].ips, vec![IpAddr::from([10, 0, 0, 9])]);
        for n in 0..b.len() {
            let _ = parse(&b[..n], &mut Records::default());
        }
    }
}
