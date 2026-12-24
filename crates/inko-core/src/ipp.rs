//! Codifica e decodifica dei messaggi IPP (RFC 8010). Solo dati: niente rete.

use std::collections::BTreeMap;

pub mod op {
    pub const PRINT_JOB: u16 = 0x0002;
    pub const VALIDATE_JOB: u16 = 0x0004;
    pub const CREATE_JOB: u16 = 0x0005;
    pub const SEND_DOCUMENT: u16 = 0x0006;
    pub const CANCEL_JOB: u16 = 0x0008;
    pub const GET_JOB_ATTRIBUTES: u16 = 0x0009;
    pub const GET_JOBS: u16 = 0x000A;
    pub const GET_PRINTER_ATTRIBUTES: u16 = 0x000B;
}

pub mod tag {
    pub const OPERATION: u8 = 0x01;
    pub const JOB: u8 = 0x02;
    pub const END: u8 = 0x03;
    pub const PRINTER: u8 = 0x04;
    pub const UNSUPPORTED: u8 = 0x05;
    pub const NO_VALUE: u8 = 0x13;
    pub const INTEGER: u8 = 0x21;
    pub const BOOLEAN: u8 = 0x22;
    pub const ENUM: u8 = 0x23;
    pub const OCTETS: u8 = 0x30;
    pub const DATETIME: u8 = 0x31;
    pub const RESOLUTION: u8 = 0x32;
    pub const RANGE: u8 = 0x33;
    pub const BEGIN_COLLECTION: u8 = 0x34;
    pub const TEXT_LANG: u8 = 0x35;
    pub const NAME_LANG: u8 = 0x36;
    pub const END_COLLECTION: u8 = 0x37;
    pub const TEXT: u8 = 0x41;
    pub const NAME: u8 = 0x42;
    pub const KEYWORD: u8 = 0x44;
    pub const URI: u8 = 0x45;
    pub const CHARSET: u8 = 0x47;
    pub const LANGUAGE: u8 = 0x48;
    pub const MIME: u8 = 0x49;
    pub const MEMBER_NAME: u8 = 0x4A;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i32),
    Enum(i32),
    Bool(bool),
    /// Qualsiasi valore testuale, con il suo tag (keyword, uri, name, text...).
    Str(u8, String),
    Range(i32, i32),
    /// Risoluzione orizzontale, verticale, unità (3 = dpi, 4 = dpcm).
    Resolution(i32, i32, u8),
    Collection(Attrs),
    Octets(u8, Vec<u8>),
    /// Valori fuori banda: unknown, no-value, unsupported...
    None(u8),
}

impl Value {
    pub fn kw(s: &str) -> Value {
        Value::Str(tag::KEYWORD, s.into())
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(_, s) => Some(s),
            _ => None,
        }
    }
    pub fn as_int(&self) -> Option<i32> {
        match self {
            Value::Int(v) | Value::Enum(v) => Some(*v),
            _ => None,
        }
    }
    /// Risoluzione sempre in punti per pollice.
    pub fn as_dpi(&self) -> Option<(u32, u32)> {
        match *self {
            Value::Resolution(x, y, u) if x > 0 && y > 0 => {
                let k = |v: i32| if u == 4 { (v as f64 * 2.54).round() as u32 } else { v as u32 };
                Some((k(x), k(y)))
            }
            _ => None,
        }
    }
}

/// Attributi in ordine alfabetico: l'ordine non conta per IPP e rende i confronti stabili.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attrs(pub BTreeMap<String, Vec<Value>>);

impl Attrs {
    pub fn set(&mut self, name: &str, v: Value) -> &mut Self {
        self.0.insert(name.into(), vec![v]);
        self
    }
    pub fn set_all(&mut self, name: &str, v: Vec<Value>) -> &mut Self {
        self.0.insert(name.into(), v);
        self
    }
    pub fn get(&self, name: &str) -> &[Value] {
        self.0.get(name).map(Vec::as_slice).unwrap_or(&[])
    }
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
    pub fn str(&self, name: &str) -> Option<&str> {
        self.get(name).first().and_then(Value::as_str)
    }
    pub fn int(&self, name: &str) -> Option<i32> {
        self.get(name).first().and_then(Value::as_int)
    }
    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name).first() {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }
    pub fn strs(&self, name: &str) -> Vec<String> {
        self.get(name).iter().filter_map(Value::as_str).map(String::from).collect()
    }
    pub fn ints(&self, name: &str) -> Vec<i32> {
        self.get(name).iter().filter_map(Value::as_int).collect()
    }
    pub fn contains(&self, name: &str, kw: &str) -> bool {
        self.get(name).iter().any(|v| v.as_str() == Some(kw))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Message {
    pub version: (u8, u8),
    /// Codice dell'operazione nelle richieste, stato nelle risposte.
    pub code: u16,
    pub request_id: u32,
    pub groups: Vec<(u8, Attrs)>,
}

impl Message {
    pub fn group(&self, tag: u8) -> Option<&Attrs> {
        self.groups.iter().find(|g| g.0 == tag).map(|g| &g.1)
    }
    pub fn all(&self, tag: u8) -> impl Iterator<Item = &Attrs> {
        self.groups.iter().filter(move |g| g.0 == tag).map(|g| &g.1)
    }
    pub fn ok(&self) -> bool {
        self.code < 0x0100
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut o = vec![self.version.0, self.version.1];
        o.extend(self.code.to_be_bytes());
        o.extend(self.request_id.to_be_bytes());
        for (t, attrs) in &self.groups {
            o.push(*t);
            // Nel gruppo operazione charset e lingua devono venire per primi, poi la destinazione.
            const FIRST: [&str; 4] =
                ["attributes-charset", "attributes-natural-language", "printer-uri", "job-id"];
            for n in FIRST {
                if let Some(v) = attrs.0.get(n) {
                    put_attr(&mut o, n, v);
                }
            }
            for (n, v) in attrs.0.iter().filter(|(n, _)| !FIRST.contains(&n.as_str())) {
                put_attr(&mut o, n, v);
            }
        }
        o.push(tag::END);
        o
    }

    /// Decodifica un messaggio e restituisce anche quanti byte occupava.
    pub fn decode(b: &[u8]) -> Result<(Message, usize), String> {
        let mut r = Reader::new(b);
        let mut m = Message { version: (r.u8()?, r.u8()?), code: r.u16()?, request_id: r.u32()?, groups: vec![] };
        let mut last = String::new();
        loop {
            let t = r.u8()?;
            if t == tag::END {
                return Ok((m, r.p));
            }
            if t < 0x10 {
                m.groups.push((t, Attrs::default()));
                continue;
            }
            let name = r.string()?;
            let value = r.value(t, 0)?;
            let attrs = &mut m.groups.last_mut().ok_or("attributo fuori da un gruppo")?.1 .0;
            if name.is_empty() {
                // Nome vuoto: è un altro valore dell'ultimo attributo letto.
                attrs.get_mut(&last).ok_or("valore senza attributo")?.push(value);
            } else {
                last = name.clone();
                attrs.insert(name, vec![value]);
            }
        }
    }
}

fn put_str(o: &mut Vec<u8>, s: &[u8]) {
    let n = s.len().min(u16::MAX as usize);
    o.extend((n as u16).to_be_bytes());
    o.extend(&s[..n]);
}

fn put_attr(o: &mut Vec<u8>, name: &str, values: &[Value]) {
    for (i, v) in values.iter().enumerate() {
        put_value(o, if i == 0 { name } else { "" }, v);
    }
}

fn put_value(o: &mut Vec<u8>, name: &str, v: &Value) {
    let (t, data): (u8, Vec<u8>) = match v {
        Value::Int(i) => (tag::INTEGER, i.to_be_bytes().into()),
        Value::Enum(i) => (tag::ENUM, i.to_be_bytes().into()),
        Value::Bool(b) => (tag::BOOLEAN, vec![*b as u8]),
        Value::Str(t, s) => (*t, s.as_bytes().into()),
        Value::Range(a, b) => (tag::RANGE, [a.to_be_bytes(), b.to_be_bytes()].concat()),
        Value::Resolution(x, y, u) => {
            (tag::RESOLUTION, [&x.to_be_bytes()[..], &y.to_be_bytes()[..], &[*u]].concat())
        }
        Value::Octets(t, d) => (*t, d.clone()),
        Value::None(t) => (*t, vec![]),
        Value::Collection(_) => (tag::BEGIN_COLLECTION, vec![]),
    };
    o.push(t);
    put_str(o, name.as_bytes());
    put_str(o, &data);
    if let Value::Collection(c) = v {
        for (member, vals) in &c.0 {
            o.push(tag::MEMBER_NAME);
            put_str(o, b"");
            put_str(o, member.as_bytes());
            for v in vals {
                put_value(o, "", v);
            }
        }
        o.push(tag::END_COLLECTION);
        put_str(o, b"");
        put_str(o, b"");
    }
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Reader { b, p: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.p..self.p + n).ok_or("messaggio IPP troncato")?;
        self.p += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let n = self.u16()? as usize;
        self.take(n)
    }
    fn string(&mut self) -> Result<String, String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }

    fn value(&mut self, t: u8, depth: u8) -> Result<Value, String> {
        let d = self.bytes()?;
        let i = |o: usize| d.get(o..o + 4).map(|b| i32::from_be_bytes(b.try_into().unwrap()));
        Ok(match t {
            tag::INTEGER => Value::Int(i(0).ok_or("intero non valido")?),
            tag::ENUM => Value::Enum(i(0).ok_or("enum non valido")?),
            tag::BOOLEAN => Value::Bool(d.first() == Some(&1)),
            tag::RANGE => Value::Range(i(0).ok_or("intervallo non valido")?, i(4).ok_or("intervallo non valido")?),
            tag::RESOLUTION => Value::Resolution(
                i(0).ok_or("risoluzione non valida")?,
                i(4).ok_or("risoluzione non valida")?,
                *d.get(8).ok_or("risoluzione non valida")?,
            ),
            tag::TEXT_LANG | tag::NAME_LANG => {
                // lingua + testo, ognuno preceduto dalla sua lunghezza
                let mut r = Reader::new(d);
                r.bytes()?;
                Value::Str(if t == tag::TEXT_LANG { tag::TEXT } else { tag::NAME }, r.string()?)
            }
            tag::BEGIN_COLLECTION => {
                if depth > 8 {
                    return Err("collezione troppo annidata".into());
                }
                let mut c = Attrs::default();
                let mut member = String::new();
                loop {
                    let t = self.u8()?;
                    self.bytes()?; // nome, sempre vuoto
                    match t {
                        tag::END_COLLECTION => {
                            self.bytes()?;
                            return Ok(Value::Collection(c));
                        }
                        tag::MEMBER_NAME => {
                            member = self.string()?;
                            c.0.insert(member.clone(), vec![]);
                        }
                        t => {
                            let v = self.value(t, depth + 1)?;
                            c.0.get_mut(&member).ok_or("membro senza nome")?.push(v);
                        }
                    }
                }
            }
            0x10..=0x1F => Value::None(t),
            0x40..=0x5F => Value::Str(t, String::from_utf8_lossy(d).into_owned()),
            _ => Value::Octets(t, d.to_vec()),
        })
    }
}

/// Rappresentazione leggibile, usata nel rapporto di diagnostica.
impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Int(v) | Value::Enum(v) => write!(f, "{v}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Str(_, s) => write!(f, "{s}"),
            Value::Range(a, b) => write!(f, "{a}-{b}"),
            Value::Resolution(x, y, u) => write!(f, "{x}x{y}{}", if *u == 4 { "dpcm" } else { "dpi" }),
            Value::Collection(c) => {
                write!(f, "{{")?;
                for (i, (k, v)) in c.0.iter().enumerate() {
                    let v: Vec<_> = v.iter().map(|v| v.to_string()).collect();
                    write!(f, "{}{k}={}", if i > 0 { " " } else { "" }, v.join(","))?;
                }
                write!(f, "}}")
            }
            Value::Octets(_, d) => write!(f, "<{} byte>", d.len()),
            Value::None(_) => write!(f, "-"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn andata_e_ritorno() {
        let mut size = Attrs::default();
        size.set("x-dimension", Value::Int(21000)).set("y-dimension", Value::Int(29700));
        let mut col = Attrs::default();
        col.set("media-size", Value::Collection(size)).set("media-type", Value::kw("stationery"));
        let mut a = Attrs::default();
        a.set("attributes-charset", Value::Str(tag::CHARSET, "utf-8".into()))
            .set_all("sides", vec![Value::kw("one-sided"), Value::kw("two-sided-long-edge")])
            .set("media-col", Value::Collection(col))
            .set("copies-supported", Value::Range(1, 99))
            .set("res", Value::Resolution(600, 600, 3))
            .set("ok", Value::Bool(true));
        let m = Message { version: (2, 0), code: 0x0B, request_id: 7, groups: vec![(tag::OPERATION, a)] };
        let mut b = m.encode();
        let n = b.len();
        b.extend(b"documento");
        let (d, used) = Message::decode(&b).unwrap();
        assert_eq!(used, n);
        assert_eq!(d.groups, m.groups);
    }

    #[test]
    fn dati_rotti_non_mandano_in_crash() {
        let mut a = Attrs::default();
        a.set("x", Value::Collection(Attrs::default())).set("y", Value::Resolution(1, 1, 3));
        let b = Message { version: (1, 1), code: 0, request_id: 1, groups: vec![(tag::PRINTER, a)] }.encode();
        for n in 0..b.len() {
            assert!(Message::decode(&b[..n]).is_err());
            let mut c = b.clone();
            c[n] ^= 0xFF;
            let _ = Message::decode(&c);
        }
    }
}
