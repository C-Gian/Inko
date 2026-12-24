//! Capacità e stato letti dalla stampante. Nessun valore è fissato per modello:
//! tutto arriva da Get-Printer-Attributes.

use crate::ipp::{Attrs, Value};
use serde::{Deserialize, Serialize};

/// Misure in centesimi di millimetro, come in IPP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Media {
    /// Nome PWG, per esempio `iso_a4_210x297mm`.
    pub key: String,
    pub label: String,
    pub width: i32,
    pub height: i32,
    /// Margini minimi: alto, destra, basso, sinistra.
    pub margins: [i32; 4],
    pub borderless: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RasterCaps {
    pub dpis: Vec<u32>,
    pub color: bool,
    pub gray: bool,
    /// Come va girata la facciata posteriore nel fronte/retro automatico.
    pub back: SheetBack,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub enum SheetBack {
    #[default]
    Normal,
    Flipped,
    Rotated,
    ManualTumble,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Caps {
    pub model: String,
    pub name: String,
    pub location: String,
    pub uuid: String,
    pub color: bool,
    pub duplex: bool,
    pub media: Vec<Media>,
    pub media_default: String,
    pub media_types: Vec<String>,
    pub media_type_default: String,
    pub qualities: Vec<i32>,
    pub copies_max: i32,
    pub pwg: Option<RasterCaps>,
    pub urf: Option<RasterCaps>,
    pub pdf: bool,
    pub jpeg: bool,
    #[serde(skip)]
    pub job_attrs: Vec<String>,
    #[serde(skip)]
    pub ops: Vec<i32>,
    /// La carta esce con la facciata stampata verso il basso.
    pub face_down: Option<bool>,
}

/// Dimensioni da un nome PWG autodescrittivo.
pub fn parse_media_name(name: &str) -> Option<(i32, i32)> {
    // Dopo l'unità può esserci un suffisso del produttore (es. ".Borderless").
    let dims = name.rsplit('_').next()?;
    let (dims, k) = if let Some(i) = dims.find("mm") {
        (&dims[..i], 100.0)
    } else if let Some(i) = dims.find("in") {
        (&dims[..i], 2540.0)
    } else {
        return None;
    };
    let (w, h) = dims.split_once('x')?;
    let f = |s: &str| s.parse::<f64>().ok().map(|v| (v * k).round() as i32);
    Some((f(w)?, f(h)?)).filter(|&(w, h)| w > 0 && h > 0)
}

pub fn media_label(key: &str, w: i32, h: i32) -> String {
    let near = |a: i32, b: i32| (w - a).abs() <= 60 && (h - b).abs() <= 60;
    let known = [
        (21000, 29700, "A4"), (14800, 21000, "A5"), (10500, 14800, "A6"), (29700, 42000, "A3"),
        (18200, 25700, "B5 JIS"), (17600, 25000, "B5"), (21590, 27940, "Letter"), (21590, 35560, "Legal"),
        (10160, 15240, "Foto 10 × 15"), (12700, 17780, "Foto 13 × 18"), (20320, 25400, "Foto 20 × 25"),
        (8890, 12700, "Foto 9 × 13"), (12700, 12700, "Foto 13 × 13"), (10160, 10160, "Foto 10 × 10"),
        (11000, 22000, "Busta DL"), (16200, 22900, "Busta C5"), (11400, 16200, "Busta C6"), (10477, 24130, "Busta n. 10"),
        (9842, 19050, "Busta Monarch"), (10000, 14800, "Cartolina"),
    ];
    for (a, b, l) in known {
        if near(a, b) {
            return l.into();
        }
    }
    if key.contains("card") || (w < 6000 && h < 10000) {
        return format!("Tessera {} × {} mm", (w + 50) / 100, (h + 50) / 100);
    }
    format!("{} × {} mm", (w + 50) / 100, (h + 50) / 100)
}

impl Caps {
    pub fn from_attrs(a: &Attrs) -> Caps {
        let s = |k: &str| a.str(k).unwrap_or("").trim().to_string();
        let formats = a.strs("document-format-supported");
        let has = |f: &str| formats.iter().any(|x| x.eq_ignore_ascii_case(f));
        let colors = a.strs("print-color-mode-supported");
        let color = a.bool("color-supported").unwrap_or(colors.iter().any(|c| c == "color"));

        let pwg = has("image/pwg-raster").then(|| {
            let types = a.strs("pwg-raster-document-type-supported");
            RasterCaps {
                dpis: dpis(a.get("pwg-raster-document-resolution-supported"), a.get("printer-resolution-supported")),
                color: types.is_empty() && color || types.iter().any(|t| t == "srgb_8"),
                gray: types.is_empty() || types.iter().any(|t| t == "sgray_8"),
                back: match a.str("pwg-raster-document-sheet-back") {
                    Some("flipped") => SheetBack::Flipped,
                    Some("rotated") => SheetBack::Rotated,
                    Some("manual-tumble") => SheetBack::ManualTumble,
                    _ => SheetBack::Normal,
                },
            }
        });
        let urf = has("image/urf").then(|| {
            let u = a.strs("urf-supported");
            let mut d: Vec<u32> = u.iter().filter_map(|k| k.strip_prefix("RS"))
                .flat_map(|r| r.split('-').filter_map(|v| v.parse().ok()).collect::<Vec<u32>>())
                .collect();
            if d.is_empty() {
                d = dpis(&[], a.get("printer-resolution-supported"));
            }
            d.sort();
            d.dedup();
            let on = |k: &str| u.iter().any(|x| x == k);
            RasterCaps {
                dpis: d,
                color: on("SRGB24") || u.is_empty() && color,
                gray: on("W8") || u.is_empty(),
                back: if on("DM4") { SheetBack::ManualTumble } else if on("DM3") { SheetBack::Rotated } else if on("DM2") { SheetBack::Flipped } else { SheetBack::Normal },
            }
        });

        let mut media_types = a.strs("media-type-supported");
        media_types.retain(|t| !t.is_empty());
        let default_col = match a.get("media-col-default").first() {
            Some(Value::Collection(c)) => Some(c),
            _ => None,
        };
        let copies_max = match a.get("copies-supported").first() {
            Some(Value::Range(_, m)) => *m,
            Some(Value::Int(m)) => *m,
            _ => 1,
        };
        let face_down = a.get("printer-output-tray").iter().find_map(|v| {
            let t = match v {
                Value::Octets(_, d) => String::from_utf8_lossy(d).to_lowercase(),
                Value::Str(_, s) => s.to_lowercase(),
                _ => return None,
            };
            if t.contains("facedown") { Some(true) } else if t.contains("faceup") { Some(false) } else { None }
        }).or(match a.str("output-bin-default") {
            Some("face-down") => Some(true),
            Some("face-up") => Some(false),
            _ => None,
        });

        Caps {
            model: [s("printer-make-and-model"), s("printer-name")].into_iter().find(|v| !v.is_empty()).unwrap_or_default(),
            name: s("printer-info"),
            location: s("printer-location"),
            uuid: normalize_uuid(&s("printer-uuid")),
            color,
            duplex: a.strs("sides-supported").iter().any(|s| s == "two-sided-long-edge"),
            media: media_list(a),
            media_default: s("media-default"),
            media_type_default: default_col.and_then(|c| c.str("media-type")).unwrap_or("").to_string(),
            media_types,
            qualities: a.ints("print-quality-supported"),
            copies_max,
            pwg: pwg.filter(|p| p.color || p.gray),
            urf: urf.filter(|p| p.color || p.gray),
            pdf: has("application/pdf"),
            jpeg: has("image/jpeg"),
            job_attrs: a.strs("job-creation-attributes-supported"),
            ops: a.ints("operations-supported"),
            face_down,
        }
    }

    pub fn can_print(&self) -> bool {
        self.pwg.is_some() || self.urf.is_some() || self.pdf || self.jpeg
    }

    pub fn media(&self, key: &str) -> Option<&Media> {
        self.media.iter().find(|m| m.key == key)
    }

    /// Il formato predefinito della stampante, poi A4, poi il primo disponibile.
    pub fn default_media(&self) -> Option<&Media> {
        self.media(&self.media_default)
            .or_else(|| parse_media_name(&self.media_default).and_then(|(w, h)| self.media.iter().find(|m| m.width == w && m.height == h)))
            .or_else(|| self.media.iter().find(|m| m.label == "A4"))
            .or_else(|| self.media.first())
    }

    pub fn supports(&self, attr: &str) -> bool {
        self.job_attrs.iter().any(|a| a == attr)
    }
}

pub fn normalize_uuid(u: &str) -> String {
    let u = u.trim().to_lowercase();
    u.strip_prefix("urn:uuid:").unwrap_or(&u).to_string()
}

fn dpis(a: &[Value], fallback: &[Value]) -> Vec<u32> {
    let get = |v: &[Value]| -> Vec<u32> {
        // Solo risoluzioni quadrate: con pixel rettangolari le proporzioni sarebbero a rischio.
        v.iter().filter_map(Value::as_dpi).filter(|(x, y)| x == y).map(|r| r.0).collect()
    };
    let mut d = get(a);
    if d.is_empty() {
        d = get(fallback);
    }
    if d.is_empty() {
        d = vec![300];
    }
    d.sort();
    d.dedup();
    d
}

fn media_list(a: &Attrs) -> Vec<Media> {
    let side = |n: &str| a.ints(&format!("media-{n}-margin-supported"));
    let sides = ["top", "right", "bottom", "left"].map(side);
    // Margine normale: il più piccolo diverso da zero. Se la stampante non lo dichiara, 1/6 di pollice.
    let std = [0, 1, 2, 3].map(|i| sides[i].iter().copied().filter(|&m| m > 0).min().unwrap_or(if sides[i].contains(&0) { 0 } else { 423 }));
    let global_zero = sides.iter().all(|s| s.contains(&0));

    // media-col-database dà margini precisi per ogni formato, quando c'è.
    let mut db: Vec<(i32, i32, [i32; 4])> = vec![];
    for v in a.get("media-col-database").iter().chain(a.get("media-col-ready")) {
        let Value::Collection(c) = v else { continue };
        let Some(Value::Collection(size)) = c.get("media-size").first() else { continue };
        let (Some(w), Some(h)) = (size.int("x-dimension"), size.int("y-dimension")) else { continue };
        let m = ["top", "right", "bottom", "left"].map(|n| c.int(&format!("media-{n}-margin")).unwrap_or(-1));
        if m.iter().all(|&m| m >= 0) {
            db.push((w, h, m));
        }
    }

    let mut out: Vec<Media> = vec![];
    for key in a.strs("media-supported") {
        if key.starts_with("custom_") || key.starts_with("roll_") {
            continue;
        }
        let Some((w, h)) = parse_media_name(&key) else { continue };
        let own: Vec<_> = db.iter().filter(|d| (d.0 - w).abs() <= 10 && (d.1 - h).abs() <= 10).map(|d| d.2).collect();
        let zero = own.iter().any(|m| m.iter().all(|&v| v == 0));
        let margins = own.iter().filter(|m| m.iter().any(|&v| v > 0)).min_by_key(|m| m.iter().sum::<i32>()).copied()
            .unwrap_or(if zero && !own.is_empty() { [0; 4] } else { std });
        let borderless = if own.is_empty() { global_zero } else { zero } && margins != [0; 4];
        if let Some(e) = out.iter_mut().find(|m| m.width == w && m.height == h) {
            e.borderless |= borderless;
            continue;
        }
        out.push(Media { label: media_label(&key, w, h), key, width: w, height: h, margins, borderless });
    }
    // I formati di casa per primi, il resto nell'ordine della stampante.
    let rank = |m: &Media| match m.label.as_str() {
        "A4" => 0, "A5" => 1, "Foto 10 × 15" => 2, "Foto 13 × 18" => 3, "Letter" => 4, _ => 9,
    };
    out.sort_by_key(rank);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StatusKind {
    Searching,
    Ready,
    Printing,
    Attention,
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Supply {
    pub name: String,
    /// Colore dichiarato (#RRGGBB) se presente.
    pub color: String,
    /// Percentuale, solo se la stampante la comunica davvero.
    pub level: Option<u8>,
    pub low: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub kind: StatusKind,
    /// Cause che bloccano la stampa.
    pub reasons: Vec<String>,
    /// Avvisi che non la bloccano.
    pub notices: Vec<String>,
    pub supplies: Vec<Supply>,
}

impl Status {
    pub fn of(kind: StatusKind) -> Status {
        Status { kind, reasons: vec![], notices: vec![], supplies: vec![] }
    }

    pub fn from_attrs(a: &Attrs) -> Status {
        let state = a.int("printer-state").unwrap_or(3);
        let (mut reasons, mut notices) = (vec![], vec![]);
        for r in a.strs("printer-state-reasons") {
            let (base, sev) = ["-error", "-warning", "-report"].iter()
                .find_map(|s| r.strip_suffix(s).map(|b| (b.to_string(), *s)))
                .unwrap_or((r.clone(), ""));
            let Some(code) = reason_code(&base) else { continue };
            // Esaurimenti "in arrivo" sono avvisi; il resto blocca se è un errore o se la stampante è ferma.
            let soft = code.ends_with("-low") || sev == "-report" || sev == "-warning" && state != 5;
            let list = if soft { &mut notices } else { &mut reasons };
            if !list.contains(&code.to_string()) {
                list.push(code.to_string());
            }
        }
        if state == 5 && reasons.is_empty() {
            reasons.append(&mut notices);
            if reasons.is_empty() {
                reasons.push("stopped".into());
            }
        }
        if a.bool("printer-is-accepting-jobs") == Some(false) && reasons.is_empty() {
            reasons.push("not-accepting".into());
        }
        let kind = if !reasons.is_empty() { StatusKind::Attention } else if state == 4 { StatusKind::Printing } else { StatusKind::Ready };
        Status { kind, reasons, notices, supplies: supplies(a) }
    }
}

fn reason_code(r: &str) -> Option<&'static str> {
    Some(match r {
        "none" | "" => return None,
        "media-empty" | "media-needed" | "input-media-supply-empty" => "media-empty",
        "media-low" => "media-low",
        "media-jam" => "media-jam",
        "cover-open" | "door-open" | "interlock-open" => "cover-open",
        "marker-supply-empty" | "toner-empty" | "marker-supply-missing" => "ink-empty",
        "marker-supply-low" | "toner-low" | "marker-ink-almost-empty" => "ink-low",
        "marker-waste-full" | "marker-waste-receptacle-full" => "waste-full",
        "marker-waste-almost-full" => "waste-low",
        "input-tray-missing" => "tray-missing",
        "output-area-full" | "output-tray-missing" => "output-full",
        "paused" | "moving-to-paused" => "paused",
        "shutdown" | "connecting-to-device" | "timed-out" | "offline" => "offline",
        "spool-area-full" => "busy",
        // Motivi informativi, comuni e innocui.
        x if x.starts_with("cups-") || x.contains("sleep") || x.contains("standby") || x.contains("identify") => return None,
        _ => "other",
    })
}

fn supplies(a: &Attrs) -> Vec<Supply> {
    let names = a.strs("marker-names");
    let levels = a.ints("marker-levels");
    let colors = a.strs("marker-colors");
    let types = a.strs("marker-types");
    let lows = a.ints("marker-low-levels");
    let mut out = vec![];
    for (i, name) in names.iter().enumerate() {
        if types.get(i).is_some_and(|t| t.contains("waste")) {
            continue;
        }
        let raw = levels.get(i).copied().unwrap_or(-1);
        out.push(Supply {
            name: name.clone(),
            color: colors.get(i).cloned().unwrap_or_default(),
            level: (0..=100).contains(&raw).then_some(raw as u8),
            low: raw >= 0 && raw <= lows.get(i).copied().unwrap_or(5),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipp::tag;

    #[test]
    fn nomi_dei_formati() {
        assert_eq!(parse_media_name("iso_a4_210x297mm"), Some((21000, 29700)));
        assert_eq!(parse_media_name("na_letter_8.5x11in"), Some((21590, 27940)));
        assert_eq!(parse_media_name("na_index-4x6_4x6in.Borderless"), Some((10160, 15240)));
        assert_eq!(parse_media_name("auto"), None);
        assert_eq!(media_label("na_index-4x6_4x6in", 10160, 15240), "Foto 10 × 15");
    }

    fn state(state: i32, reasons: &[&str]) -> Status {
        let mut a = Attrs::default();
        a.set("printer-state", Value::Enum(state));
        a.set_all("printer-state-reasons", reasons.iter().map(|r| Value::kw(r)).collect());
        Status::from_attrs(&a)
    }

    #[test]
    fn stati() {
        assert_eq!(state(3, &["none"]).kind, StatusKind::Ready);
        assert_eq!(state(4, &["none"]).kind, StatusKind::Printing);
        let s = state(5, &["media-empty-warning"]);
        assert_eq!((s.kind, s.reasons), (StatusKind::Attention, vec!["media-empty".to_string()]));
        let s = state(3, &["marker-supply-low-warning"]);
        assert_eq!((s.kind, s.notices), (StatusKind::Ready, vec!["ink-low".to_string()]));
        assert_eq!(state(4, &["media-jam"]).kind, StatusKind::Attention);
        assert_eq!(state(5, &[]).reasons, vec!["stopped"]);
    }

    #[test]
    fn livelli_sconosciuti_non_inventati() {
        let mut a = Attrs::default();
        a.set_all("marker-names", ["Nero", "Colore", "Vasca"].map(|n| Value::Str(tag::NAME, n.into())).to_vec())
            .set_all("marker-levels", vec![Value::Int(-2), Value::Int(4), Value::Int(80)])
            .set_all("marker-types", ["ink-cartridge", "ink-cartridge", "waste-ink"].map(Value::kw).to_vec());
        let s = Status::from_attrs(&a).supplies;
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].level, s[0].low), (None, false));
        assert_eq!((s[1].level, s[1].low), (Some(4), true));
    }
}
