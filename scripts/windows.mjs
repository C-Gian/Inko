// Attrezzi comuni alle prove sull'app installata in Windows: si guida la finestra vera, non una copia.
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdirSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright-core'

export const HOME = join(process.env.LOCALAPPDATA, 'Inko')
export const EXE = join(HOME, 'Inko.exe')
const PORT = 9222
export const OUT = join(import.meta.dirname, '..', 'esiti')
mkdirSync(OUT, { recursive: true })

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
export const ps = (s) => execFileSync('powershell', ['-NoProfile', '-Command', s], { encoding: 'utf8' }).trim()
export function check(ok, what) {
  console.log(`${ok ? 'ok ' : 'NO '} ${what}`)
  if (!ok) throw new Error(what)
}
export async function until(what, secs, f) {
  const t = Date.now()
  while (Date.now() - t < secs * 1000) {
    try {
      const v = await f()
      if (v) return v
    } catch {}
    await sleep(100)
  }
  throw new Error(`Tempo scaduto: ${what}`)
}

export async function install(setup) {
  // Permette alla prova di guidare la finestra. È un criterio di sistema, solo su questa macchina:
  // la variabile d'ambiente equivalente è ignorata per i processi avviati da amministratore, come nella CI.
  ps(`$k='HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments'; New-Item $k -Force | Out-Null; Set-ItemProperty $k -Name 'Inko.exe' -Value '--remote-debugging-port=${PORT}'`)
  execFileSync(setup, ['/S'], { timeout: 240000 })
  await until('app installata', 20, () => existsSync(EXE))
}
export const running = () => ps(`(Get-Process Inko -ErrorAction SilentlyContinue | Measure-Object).Count`) !== '0'
export const installed = () => ps(`(Get-Item '${EXE}').VersionInfo.ProductVersion`)

/** Avvia l'app e si collega alla sua finestra. `ms` va dall'avvio alla prima schermata visibile. */
export async function launch(...args) {
  const t = performance.now()
  spawn(EXE, args, { detached: true, stdio: 'ignore' }).unref()
  const browser = await until('finestra raggiungibile', 60, () => chromium.connectOverCDP(`http://127.0.0.1:${PORT}`))
  const page = await until('pagina', 30, () => browser.contexts()[0]?.pages()[0])
  await page.locator('h1').waitFor({ timeout: 30000 })
  const ms = Math.round(performance.now() - t)
  // Primo contenuto disegnato, misurato dalla finestra stessa a partire dalla nascita del processo.
  const paint = await page.evaluate(() => performance.timeOrigin + (performance.getEntriesByName('first-contentful-paint')[0]?.startTime ?? 0))
  const born = Number(ps(`[int64](((Get-Process Inko | Sort-Object StartTime | Select-Object -First 1).StartTime.ToUniversalTime()) - [datetime]'1970-01-01').TotalMilliseconds`))
  const call = (cmd, a = {}) => page.evaluate(([cmd, args]) => window.__TAURI_INTERNALS__.invoke('inko', { cmd, args }), [cmd, a])
  const state = () => call('state')
  return { browser, page, ms, paint: Math.round(paint - born), call, state }
}

export async function close(app) {
  await app.browser.close().catch(() => {})
  // Come la X della finestra: niente chiusura forzata.
  try {
    execFileSync('taskkill', ['/im', 'Inko.exe'])
  } catch {}
  await until('app chiusa', 20, () => !running())
}

/** Le schermate finiscono anche nel registro della CI, ridotte: così si guardano senza scaricare nulla. */
export function toLog() {
  if (!process.env.CI) return
  for (const f of readdirSync(OUT).filter((f) => f.endsWith('.png'))) {
    const b = ps(`Add-Type -AssemblyName System.Drawing; $i=[System.Drawing.Image]::FromFile('${join(OUT, f)}'); $c=[System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders()|?{$_.MimeType -eq 'image/jpeg'}; $p=New-Object System.Drawing.Imaging.EncoderParameters 1; $p.Param[0]=New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality),([long]62); $k=[math]::Min(1,900/$i.Width); $r=New-Object System.Drawing.Bitmap ([int]($i.Width*$k)),([int]($i.Height*$k)); $g=[System.Drawing.Graphics]::FromImage($r); $g.InterpolationMode='HighQualityBicubic'; $g.DrawImage($i,0,0,$r.Width,$r.Height); $m=New-Object System.IO.MemoryStream; $r.Save($m,$c,$p); [Convert]::ToBase64String($m.ToArray())`)
    console.log(`::group::${f}`)
    for (let i = 0; i < b.length; i += 4000) console.log(`IMG ${f} ${b.slice(i, i + 4000)}`)
    console.log('::endgroup::')
  }
}

export function diagnose() {
  const s = (c) => {
    try {
      console.log(ps(c))
    } catch (e) {
      console.log(String(e).slice(0, 500))
    }
  }
  s(`Get-CimInstance Win32_Process | ?{$_.Name -match 'inko|webview2'} | %{ $_.Name + ' ' + $_.ProcessId + ' ' + $_.CommandLine }`)
  s(`Get-ChildItem "$env:APPDATA\\it.inko.app","$env:LOCALAPPDATA\\it.inko.app" -Depth 1 | %{$_.FullName}`)
  s(`Get-Content "$env:APPDATA\\it.inko.app\\registro.txt" -Encoding UTF8 -Tail 60`)
  s(`Get-WinEvent -FilterHashtable @{LogName='Application';Level=1,2} -MaxEvents 5 | %{$_.TimeCreated.ToString() + ' ' + $_.Message}`)
  try {
    desktop('errore-desktop.png')
  } catch {}
}

export function desktop(name) {
  ps(`Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; [System.Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save('${join(OUT, name)}')`)
}
