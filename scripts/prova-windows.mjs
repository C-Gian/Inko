// Prova completa dell'installer su Windows: installa in silenzio, usa l'app vera con una stampante SIMULATA,
// misura avvio e memoria, disinstalla. Uso: node scripts/prova-windows.mjs <installer> <inko-sim.exe>
import { spawn } from 'node:child_process'
import { copyFileSync, existsSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { check, close, desktop, diagnose, EXE, HOME, install, launch, OUT, ps, sleep, toLog, until } from './windows.mjs'
import { execFileSync } from 'node:child_process'

const [setup, simExe] = process.argv.slice(2)
const sample = join(import.meta.dirname, '..', 'prove', 'Torta di mele.pdf')
const PORT = 8631
const sim = spawn(simExe, [String(PORT), '--annuncia'], { stdio: 'ignore' })
const ctl = (c) => fetch(`http://127.0.0.1:${PORT}/sim/${c}`)
const report = {}
let app
try {
  let t = Date.now()
  await install(setup)
  check(true, `installato in silenzio in ${((Date.now() - t) / 1000).toFixed(1)} s, senza amministratore, in ${HOME}`)
  check(existsSync(join(HOME, 'pdfium', 'pdfium.dll')), 'motore PDF presente')

  app = await launch()
  report.primo_avvio_ms = { primo_disegno: app.paint, schermata_utilizzabile: app.ms }
  await app.page.screenshot({ path: join(OUT, '1-primo-avvio.png') })
  desktop('1-desktop.png')
  t = Date.now()
  let how = 'trovata da sola in rete'
  try {
    await until('stampante trovata', 45, async () => (await app.state()).devices.some((d) => d.network && d.status.kind === 'ready'))
  } catch {
    how = 'NON trovata da sola: aggiunta con l’indirizzo'
    await app.call('add', { address: `127.0.0.1:${PORT}` })
  }
  console.log('--  registro:', (await app.call('report')).split('\n').filter((l) => /annunci|trovata|scanner/.test(l)).join(' | '))
  console.log(`--  stampante simulata ${how} (${((Date.now() - t) / 1000).toFixed(1)} s)`)
  report.scoperta = how
  console.log('--  dispositivi:', JSON.stringify((await app.state()).devices.map((d) => [d.name, d.network, d.status.kind])))
  const dev = await until('stampante pronta', 20, async () => (await app.state()).devices.find((d) => d.network && d.status.kind === 'ready'))
  if ((await app.state()).selected !== dev.id) await app.call('select', { id: dev.id })

  // Seconda apertura con un file: deve finire nella finestra già aperta.
  spawn(EXE, [sample], { stdio: 'ignore' })
  await until('documento aperto', 20, async () => (await app.state()).doc?.pages.length === 3)
  await app.page.locator('.sheet img').waitFor({ timeout: 15000 })
  await sleep(500)
  await app.page.screenshot({ path: join(OUT, '2-documento.png') })
  await app.page.locator('.summary').click()
  await sleep(400)
  await app.page.screenshot({ path: join(OUT, '3-opzioni.png') })

  await ctl('paper?1')
  await app.page.getByRole('button', { name: 'Stampa', exact: true }).last().click()
  await app.page.getByText('Aggiungi fogli nel vassoio').waitFor({ timeout: 30000 })
  await app.page.screenshot({ path: join(OUT, '4-carta-finita.png') })
  check(true, 'carta finita: l’app spiega cosa fare')
  await ctl('paper')
  await app.page.getByText('Fatto', { exact: true }).waitFor({ timeout: 30000 })
  await sleep(1000)
  await app.page.screenshot({ path: join(OUT, '5-fatto.png') })
  const jobs = await (await ctl('jobs')).json()
  check(jobs.length === 1 && jobs[0].pages === 3, `la stampante simulata ha ricevuto una sola stampa di 3 pagine (${jobs[0]?.format})`)
  writeFileSync(join(OUT, '5-pagina-ricevuta.png'), Buffer.from(await (await ctl(`page/${jobs[0].id}/0`)).arrayBuffer()))
  await app.page.getByRole('button', { name: 'Nuovo file' }).click()

  await until('scanner', 40, async () => (await app.state()).devices.find((d) => d.id === dev.id).canScan)
  await app.page.getByRole('button', { name: 'Scansiona' }).click()
  await app.page.getByRole('button', { name: 'Scansiona' }).last().click()
  await until('pagina scansionata', 40, async () => (await app.state()).scan.pages.length === 1)
  await sleep(800)
  await app.page.screenshot({ path: join(OUT, '6-scansione.png') })
  const pdf = join(OUT, 'scansione.pdf')
  await app.call('scan-save', { path: pdf, format: 'pdf' })
  check(readFileSync(pdf).subarray(0, 5).toString() === '%PDF-', 'scansione salvata in PDF')
  await app.call('scan-clear')

  const letter = join(OUT, 'lettera.docx')
  copyFileSync(sample, letter)
  await app.page.getByRole('button', { name: 'Stampa', exact: true }).first().click()
  const r = await app.page.evaluate((p) => window.__TAURI_INTERNALS__.invoke('inko', { cmd: 'open', args: { paths: [p] } }).then(() => 'aperto', (e) => e.code), letter)
  check(r === 'needs-office', `documento Office senza Office: l’app lo riconosce (${r})`)

  await app.page.getByRole('button', { name: /Impostazioni/ }).click()
  await app.page.getByText('Chiaro').click()
  await app.page.getByRole('button', { name: 'Controlla aggiornamenti' }).click()
  await sleep(300)
  await until('controllo aggiornamenti concluso', 40, async () => ['none', 'error', 'available'].includes((await app.state()).update.phase))
  console.log('--  aggiornamenti:', JSON.stringify((await app.state()).update))
  await app.page.screenshot({ path: join(OUT, '7-impostazioni.png') })
  const text = await app.call('report')
  writeFileSync(join(OUT, 'rapporto.txt'), text)
  check(text.includes('Registro') && !text.includes('Torta') && !text.includes(process.env.USERNAME), 'rapporto senza nomi di file o utente')
  await close(app)

  const runs = []
  for (let i = 0; i < 4; i++) {
    app = await launch()
    runs.push([app.paint, app.ms])
    if (i === 0) check((await app.page.evaluate(() => document.documentElement.dataset.theme)) === 'light', 'impostazioni ricordate dopo il riavvio')
    if (i === 3) {
      await sleep(4000)
      report.memoria_mb = JSON.parse(ps(`$all=Get-CimInstance Win32_Process; $app=$all|?{$_.Name -eq 'Inko.exe'}; $web=$all|?{$_.Name -eq 'msedgewebview2.exe' -and $_.CommandLine -like '*it.inko.app*'}; function P($l){[math]::Round((($l|%{(Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue).PrivateMemorySize64}|Measure-Object -Sum).Sum)/1MB,1)}; @{app=(P $app); finestra_web=(P $web); processi_web=@($web).Count}|ConvertTo-Json -Compress`))
    }
    await close(app)
  }
  report.avvii_ms = runs.map(([p, m]) => ({ primo_disegno: p, schermata_utilizzabile: m }))
  report.installer_mb = +(statSync(setup).size / 1e6).toFixed(2)
  report.installata_mb = +(Number(ps(`(Get-ChildItem '${HOME}' -Recurse | Measure-Object Length -Sum).Sum`)) / 1e6).toFixed(2)

  execFileSync(join(HOME, 'uninstall.exe'), ['/S'])
  await until('disinstallata', 40, () => !existsSync(EXE))
  check(true, 'disinstallata in silenzio')
} catch (e) {
  if (app) {
    await app.page.screenshot({ path: join(OUT, 'errore.png') }).catch(() => {})
    await app.call('report').then((r) => writeFileSync(join(OUT, 'rapporto-errore.txt'), r), () => {})
    await app.state().then((s) => console.log(JSON.stringify({ ...s, devices: s.devices.map((d) => ({ ...d, caps: !!d.caps })) }, null, 1)), () => {})
  }
  diagnose()
  console.error(e)
  process.exitCode = 1
} finally {
  writeFileSync(join(OUT, 'misure.json'), JSON.stringify(report, null, 2))
  console.log(JSON.stringify(report, null, 2))
  sim.kill()
  toLog()
}
process.exit()
