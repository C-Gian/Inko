//! Conversione dei documenti Office in PDF con ciò che è già installato sul PC.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::DocError;

pub const EXTENSIONS: [&str; 13] =
    ["doc", "docx", "docm", "rtf", "odt", "xls", "xlsx", "xlsm", "ods", "ppt", "pptx", "ppsx", "odp"];

/// Esegue un programma senza finestra, con un limite di tempo.
pub fn run_hidden(cmd: &mut Command, limit: Duration) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    fn read(r: &mut dyn std::io::Read) -> String {
        let mut b = vec![];
        let _ = r.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    }
    let (o, e) = (std::thread::spawn(move || read(&mut out)), std::thread::spawn(move || read(&mut err)));
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if start.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("tempo scaduto".into());
            }
            None => std::thread::sleep(Duration::from_millis(60)),
        }
    };
    let (o, e) = (o.join().unwrap_or_default(), e.join().unwrap_or_default());
    if status.success() { Ok(o) } else { Err(if e.trim().is_empty() { o } else { e }) }
}

#[cfg(windows)]
pub fn powershell(script: &str, env: &[(&str, &str)], limit: Duration) -> Result<String, String> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut c = Command::new(format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"));
    // I valori passano dalle variabili d'ambiente: nessun problema con virgolette e caratteri speciali.
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    for (k, v) in env {
        c.env(k, v);
    }
    run_hidden(&mut c, limit)
}

fn libreoffice() -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for k in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "LOCALAPPDATA"] {
            if let Ok(p) = std::env::var(k) {
                v.push(Path::new(&p).join(r"LibreOffice\program\soffice.exe"));
                v.push(Path::new(&p).join(r"Programs\LibreOffice\program\soffice.exe"));
            }
        }
    } else {
        v.extend(["/usr/bin/soffice", "/usr/local/bin/soffice", "/snap/bin/libreoffice", "/Applications/LibreOffice.app/Contents/MacOS/soffice"].map(PathBuf::from));
    }
    v.into_iter().find(|p| p.is_file())
}

#[cfg(windows)]
fn office(src: &Path, dst: &Path, ext: &str) -> Result<(), String> {
    // Aperture in sola lettura, senza avvisi e senza macro.
    let script = if ["doc", "docx", "docm", "rtf", "odt"].contains(&ext) {
        r#"$ErrorActionPreference='Stop'; $a=New-Object -ComObject Word.Application; try { $a.Visible=$false; $a.DisplayAlerts=0; $a.AutomationSecurity=3; $d=$a.Documents.Open($env:INKO_SRC,$false,$true,$false); $d.ExportAsFixedFormat($env:INKO_DST,17); $d.Close(0) } finally { $a.Quit(0) }"#
    } else if ["xls", "xlsx", "xlsm", "ods"].contains(&ext) {
        r#"$ErrorActionPreference='Stop'; $a=New-Object -ComObject Excel.Application; try { $a.Visible=$false; $a.DisplayAlerts=$false; $a.AutomationSecurity=3; $d=$a.Workbooks.Open($env:INKO_SRC,0,$true); $d.ExportAsFixedFormat(0,$env:INKO_DST); $d.Close($false) } finally { $a.Quit() }"#
    } else {
        r#"$ErrorActionPreference='Stop'; $a=New-Object -ComObject PowerPoint.Application; try { $a.AutomationSecurity=3; $d=$a.Presentations.Open($env:INKO_SRC,-1,0,0); $d.SaveAs($env:INKO_DST,32); $d.Close() } finally { $a.Quit() }"#
    };
    let (s, d) = (src.to_string_lossy(), dst.to_string_lossy());
    powershell(script, &[("INKO_SRC", &s), ("INKO_DST", &d)], Duration::from_secs(120)).map(|_| ())
}

/// Converte in un PDF e ne restituisce il contenuto.
pub fn to_pdf(src: &Path) -> Result<Vec<u8>, DocError> {
    let dir = crate::temp::Dir::new().map_err(|e| DocError::Engine(e.to_string()))?;
    #[cfg(windows)]
    {
        let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let dst = dir.path().join("documento.pdf");
        match office(src, &dst, &ext) {
            Ok(()) => {
                if let Ok(b) = std::fs::read(&dst) {
                    return Ok(b);
                }
            }
            Err(e) => crate::log::info(&format!("Office non disponibile o conversione fallita: {}", e.lines().next().unwrap_or(""))),
        }
    }
    let Some(exe) = libreoffice() else { return Err(DocError::NeedsOffice) };
    // Copia con un nome neutro: evita sorprese con i caratteri e con i file già aperti.
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("docx");
    let input = dir.path().join(format!("documento.{ext}"));
    std::fs::copy(src, &input).map_err(|_| DocError::Unreadable)?;
    // Profilo separato: funziona anche se LibreOffice è già aperto.
    let p = dir.path().join("profilo").to_string_lossy().replace('\\', "/");
    let profile = format!("-env:UserInstallation=file://{}{p}", if p.starts_with('/') { "" } else { "/" }).replace(' ', "%20");
    let mut c = Command::new(exe);
    c.args([&profile, "--headless", "--norestore", "--convert-to", "pdf", "--outdir"]).arg(dir.path()).arg(&input);
    run_hidden(&mut c, Duration::from_secs(150)).map_err(|e| {
        crate::log::warn(&format!("LibreOffice: {e}"));
        DocError::Conversion
    })?;
    std::fs::read(dir.path().join("documento.pdf")).map_err(|_| DocError::Conversion)
}
