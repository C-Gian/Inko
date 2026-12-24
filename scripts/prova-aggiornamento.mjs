// Aggiornamento vero, dalle Release pubbliche: installa la versione precedente, preme "Aggiorna e riavvia"
// e controlla che quella nuova parta da sola con le impostazioni di prima.
// Uso: node scripts/prova-aggiornamento.mjs <installer precedente> <versione nuova>
import { join } from 'node:path'
import { check, close, desktop, install, installed, launch, OUT, running, sleep, until } from './windows.mjs'

const [setup, wanted] = process.argv.slice(2)
let app
try {
  await install(setup)
  const before = installed()
  check(before !== wanted, `installata la versione precedente, ${before}`)
  app = await launch()
  await app.page.getByRole('button', { name: /Impostazioni/ }).click()
  await app.page.getByText('Chiaro').click()
  await app.page.getByText('English').click()
  await sleep(500)
  await until('aggiornamento trovato', 60, async () => {
    const u = (await app.state()).update
    if (u.phase === 'available') return true
    if (u.phase !== 'checking') await app.call('update-check').catch(() => {})
    await sleep(2000)
  })
  const u = (await app.state()).update
  check(u.info.version === wanted, `trovata la versione ${u.info.version} con le sue novità: ${JSON.stringify(u.info.notes)}`)
  await app.page.screenshot({ path: join(OUT, 'aggiornamento-1-novita.png') })
  await app.page.getByRole('button', { name: 'Update and restart' }).click()
  for (let i = 0; i < 40 && app.browser.isConnected(); i++) {
    const p = await app.state().then((s) => s.update.phase, () => null)
    if (i === 2) await app.page.screenshot({ path: join(OUT, 'aggiornamento-2-scarico.png') }).catch(() => {})
    if (p === 'error') throw new Error(JSON.stringify((await app.state()).update))
    if (!p) break
    await sleep(100)
  }
  await until('nuova versione installata', 120, () => installed().startsWith(wanted))
  check(true, `ora è installata la ${installed()}`)
  await until('app ripartita da sola', 60, running)
  check(true, 'l’app è ripartita da sola')
  await sleep(3000)
  desktop('aggiornamento-3-ripartita.png')
  await close(app)
  app = await launch()
  const s = await app.state()
  check(s.version === wanted, `la finestra dice ${s.version}`)
  check(s.settings.theme === 'light' && s.settings.lang === 'en', 'impostazioni conservate')
  await app.page.getByRole('button', { name: /Settings/ }).click()
  await app.page.getByRole('button', { name: 'Check for updates' }).click()
  await app.page.getByText('It’s the latest version.').waitFor({ timeout: 40000 })
  await app.page.screenshot({ path: join(OUT, 'aggiornamento-4-fatto.png') })
  check(true, 'nessun altro aggiornamento proposto')
  await close(app)
} catch (e) {
  await app?.page.screenshot({ path: join(OUT, 'errore-aggiornamento.png') }).catch(() => {})
  try {
    desktop('errore-aggiornamento-desktop.png')
  } catch {}
  console.error(e)
  process.exitCode = 1
}
process.exit()
