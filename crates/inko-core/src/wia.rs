//! Riserva per la scansione su Windows: gli scanner installati, tramite WIA.

use crate::escl::ScanError;

#[cfg(windows)]
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Coppie (identificativo, nome).
#[cfg(windows)]
pub fn list() -> Vec<(String, String)> {
    let script = r#"$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; $m=New-Object -ComObject WIA.DeviceManager; foreach($d in $m.DeviceInfos){ if($d.Type -eq 1){ $n=($d.Properties | Where-Object { $_.PropertyID -eq 7 }).Value; "$($d.DeviceID)`t$n" } }"#;
    match crate::doc::office::powershell(script, &[], TIMEOUT) {
        Ok(o) => o.lines().filter_map(|l| l.trim().split_once('\t')).map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        Err(_) => vec![],
    }
}

/// Scansiona l'intero piano. Restituisce un'immagine in un formato qualsiasi tra quelli noti.
#[cfg(windows)]
pub fn scan(id: &str, dpi: u32, color: bool, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, ScanError> {
    let dir = crate::temp::Dir::new().map_err(|_| ScanError::Failed)?;
    let out = dir.path().join("scansione.bmp");
    // 6146 = tipo di immagine, 6147/6148 = risoluzione, 6149-6152 = area.
    let script = r#"$ErrorActionPreference='Stop'; $m=New-Object -ComObject WIA.DeviceManager; $d=($m.DeviceInfos | Where-Object { $_.DeviceID -eq $env:INKO_WIA } | Select-Object -First 1).Connect(); $i=$d.Items(1); function S($id,$v){ foreach($p in $i.Properties){ if($p.PropertyID -eq $id){ try { $p.Value=$v } catch {} } } }; S 6146 ([int]$env:INKO_MODO); S 6147 ([int]$env:INKO_DPI); S 6148 ([int]$env:INKO_DPI); S 6149 0; S 6150 0; foreach($p in $i.Properties){ if($p.PropertyID -eq 6151 -or $p.PropertyID -eq 6152){ try { $p.Value=$p.SubTypeMax } catch {} } }; $f=$i.Transfer('{B96B3CAB-0728-11D3-9D7B-0000F81EF32E}'); $f.SaveFile($env:INKO_DST)"#;
    let dst = out.to_string_lossy().to_string();
    let (dpi, mode) = (dpi.to_string(), if color { "1" } else { "2" });
    let env = [("INKO_WIA", id), ("INKO_DPI", dpi.as_str()), ("INKO_MODO", mode), ("INKO_DST", dst.as_str())];
    let r = crate::doc::office::powershell(script, &env, std::time::Duration::from_secs(180));
    if cancelled() {
        return Err(ScanError::Cancelled);
    }
    if let Err(e) = r {
        crate::log::warn(&format!("WIA: {}", e.lines().next().unwrap_or("")));
        // 80210006 = occupato, 80210005 = spento o scollegato
        return Err(if e.contains("80210006") { ScanError::Busy } else if e.contains("80210005") { ScanError::Unreachable } else { ScanError::Failed });
    }
    std::fs::read(&out).map_err(|_| ScanError::Failed)
}

#[cfg(not(windows))]
pub fn list() -> Vec<(String, String)> {
    vec![]
}
#[cfg(not(windows))]
pub fn scan(_id: &str, _dpi: u32, _color: bool, _cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, ScanError> {
    Err(ScanError::Unsupported)
}
