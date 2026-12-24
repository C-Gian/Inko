// Prepara i file della Release: installer con nome fisso, indice per gli aggiornamenti e note.
// Uso: node scripts/rilascio.mjs versione            stampa la versione corrente
//      node scripts/rilascio.mjs prepara <cartella>  crea i file in <cartella>
import { createHash } from 'node:crypto'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const root = join(import.meta.dirname, '..')
const version = readFileSync(join(root, 'Cargo.toml'), 'utf8').match(/\[workspace\.package\][^[]*?\nversion = "(.+?)"/)[1]
const [cmd, out] = process.argv.slice(2)

if (cmd === 'versione') console.log(version)
else if (cmd === 'prepara') {
  const news = readFileSync(join(root, 'NOVITA.md'), 'utf8').replace(/\r/g, '')
  const notes = news.split(/^## /m).find((s) => s.startsWith(version + '\n'))?.slice(version.length).trim()
  if (!notes) throw new Error(`NOVITA.md non parla della versione ${version}`)
  const exe = readFileSync(join(root, `target/release/bundle/nsis/Inko_${version}_x64-setup.exe`))
  const file = 'Inko-setup.exe'
  const sha256 = createHash('sha256').update(exe).digest('hex')
  mkdirSync(out, { recursive: true })
  writeFileSync(join(out, file), exe)
  writeFileSync(join(out, 'aggiornamento.json'), JSON.stringify({ version, notes, file, sha256, size: exe.length }, null, 2) + '\n')
  writeFileSync(join(out, 'note.md'), `${notes}\n\n---\n\nScarica **${file}** e aprilo. Se Windows mostra un avviso blu, scegli *Ulteriori informazioni* e poi *Esegui comunque*: Inko non ha una firma a pagamento.\n\nSHA-256: \`${sha256}\`\n`)
  console.log(`Inko ${version}: installer di ${(exe.length / 1e6).toFixed(1)} MB`)
} else throw new Error('Comando sconosciuto')
