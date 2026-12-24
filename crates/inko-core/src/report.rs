//! Rapporto di diagnostica da copiare e incollare. Niente nomi di file, contenuti, indirizzi,
//! nomi di rete o numeri di serie.

use crate::engine::Engine;
use crate::ipp::{Attrs, Value};
use crate::log::{self, redact};

/// Attributi che identificano la stampante o chi la usa.
fn private(name: &str) -> bool {
    ["uuid", "uri", "serial", "-info", "location", "organization", "dns-sd", "ssid", "wifi", "contact", "owner", "icons", "printer-name", "charge", "message", "date", "up-time", "current-time"]
        .iter().any(|k| name.contains(k)) && name != "marker-names"
}

fn clean(name: &str, v: &Value) -> String {
    if name == "printer-device-id" {
        // Chiavi tipo SN:...; contengono il numero di serie.
        let s = v.to_string();
        return s.split(';').filter(|p| {
            let k = p.split(':').next().unwrap_or("").trim().to_uppercase();
            !k.is_empty() && !["SN", "SERN", "SERIALNUMBER", "SER"].contains(&k.as_str())
        }).collect::<Vec<_>>().join(";");
    }
    redact(&v.to_string())
}

pub fn attributes(a: &Attrs) -> String {
    let mut o = String::new();
    for (k, v) in &a.0 {
        if private(k) {
            continue;
        }
        let shown: Vec<_> = v.iter().take(60).map(|x| clean(k, x)).collect();
        o += &format!("  {k} = {}{}\n", shown.join(", "), if v.len() > 60 { format!(" … (+{})", v.len() - 60) } else { String::new() });
    }
    o
}

pub fn build(e: &Engine) -> String {
    let mut o = format!("Inko {} · {} {}\n", crate::VERSION, os(), std::env::consts::ARCH);
    let (sel, list) = {
        let s = e.0.lock();
        let list: Vec<String> = s.devices.iter().map(|d| {
            format!(
                "- {}{} · {:?} {} · rete {} (cifrata {}) · sistema {} · in uso {} · scanner rete {} · WIA {} · formati rifiutati {:?}",
                redact(&d.known.name), if s.selected.as_ref() == Some(&d.known.id) { " [scelta]" } else { "" }, d.status.kind,
                d.status.reasons.iter().chain(&d.status.notices).cloned().collect::<Vec<_>>().join(","),
                d.known.endpoint.is_some(), d.known.endpoint.as_ref().is_some_and(|e| e.tls), d.known.system.is_some(),
                if d.via_system { "sistema" } else { "rete" }, d.known.scanner.is_some(), d.known.wia.is_some(), d.bad_formats
            )
        }).collect();
        let sel = s.selected.as_ref().and_then(|id| s.device(id)).map(|d| (d.client(), d.known.scanner.clone(), d.caps.clone()));
        (sel, list)
    };
    o += &format!("\nStampanti ({})\n{}\n", list.len(), list.join("\n"));
    if let Some((client, scanner, caps)) = sel {
        if let Some(c) = &caps {
            o += &format!(
                "\nLetto da Inko\n  colore {} · fronte/retro automatico {} · copie max {} · qualità {:?}\n  pwg {:?}\n  urf {:?}\n  pdf {} · jpeg {}\n  carta predefinita {} · uscita a faccia in giù {:?}\n",
                c.color, c.duplex, c.copies_max, c.qualities, c.pwg, c.urf, c.pdf, c.jpeg, c.media_default, c.face_down
            );
            for m in &c.media {
                o += &format!("  {} margini {:?}{}\n", m.key, m.margins, if m.borderless { " anche senza bordi" } else { "" });
            }
        }
        if let Some(mut c) = client {
            o += "\nDichiarato dalla stampante\n";
            match c.attributes(&[]) {
                Ok(a) => o += &attributes(&a),
                Err(e) => o += &format!("  {}\n", redact(&e.to_string())),
            }
        }
        if let Some(s) = scanner {
            o += &format!("\nScanner\n  {:?}\n", crate::escl::caps(&s));
        }
    }
    o += &format!("\nRegistro\n{}\n", log::lines().join("\n"));
    o
}

fn os() -> String {
    #[cfg(windows)]
    {
        // `ver` è il modo più semplice per avere il numero di build senza chiavi di registro.
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "ver"]);
        if let Ok(v) = crate::doc::office::run_hidden(&mut c, std::time::Duration::from_secs(5)) {
            return v.trim().to_string();
        }
    }
    std::env::consts::OS.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipp::tag;

    #[test]
    fn niente_dati_privati() {
        let mut a = Attrs::default();
        a.set("printer-uuid", Value::Str(tag::URI, "urn:uuid:1".into()))
            .set("printer-wifi-ssid", Value::Str(tag::NAME, "CasaRossi".into()))
            .set("printer-device-id", Value::Str(tag::TEXT, "MFG:Canon;MDL:TS3700;SN:AB1234;".into()))
            .set("sides-supported", Value::kw("one-sided"));
        assert_eq!(attributes(&a), "  printer-device-id = MFG:Canon;MDL:TS3700\n  sides-supported = one-sided\n");
    }
}
