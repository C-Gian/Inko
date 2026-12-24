// Scarica PDFium (il motore PDF di Chrome) già compilato, dal pacchetto pypdfium2 su PyPI,
// ne verifica lo SHA-256 e lo mette in vendor/pdfium. Uso: node scripts/pdfium.mjs
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, writeFileSync, rmSync } from 'node:fs'
import { inflateRawSync } from 'node:zlib'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const VERSION = '5.16.0'
const TARGETS = {
  'win32-x64': ['win_amd64', '20b6c37a2e88c2f8a446f4c64fa782fb55851202026bff743583be7ea7be47dc', 'pdfium.dll'],
  'linux-x64': ['manylinux_2_17_x86_64.manylinux2014_x86_64', '0e3db86fab2a61f32fee081bad893fd7935bf2ff48f1dadd4d38d53d27058e75', 'libpdfium.so'],
  'darwin-arm64': ['macosx_13_0_arm64', 'c5da8b7dda11331208dc5678f06184ed87444078dd3cdc9830aa56c4f9c427cc', 'libpdfium.dylib'],
  'darwin-x64': ['macosx_13_0_x86_64', '65aeda7bb1baa9b445b4a5e0312ad2e753f0d0b54f3a44628f7fdbf7c2b1cdd1', 'libpdfium.dylib'],
}
const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const out = join(root, 'vendor', 'pdfium')
const key = `${process.platform}-${process.arch}`
const target = TARGETS[key]
if (!target) throw new Error(`Nessun PDFium pronto per ${key}`)
const [tag, sha, lib] = target
const stamp = join(out, `.${VERSION}-${key}`)
if (existsSync(stamp) && existsSync(join(out, lib))) process.exit(0)

const name = `pypdfium2-${VERSION}-py3-none-${tag}.whl`
const index = join(out, 'index.json')
const wheel = join(out, name)
rmSync(out, { recursive: true, force: true })
mkdirSync(join(out, 'licenze'), { recursive: true })
// curl c'è su Windows 10+, macOS e Linux, e rispetta proxy e certificati di sistema.
const curl = (url, file) => execFileSync('curl', ['-fsSL', '--retry', '4', '-o', file, url], { stdio: 'inherit' })
curl(`https://pypi.org/pypi/pypdfium2/${VERSION}/json`, index)
const entry = JSON.parse(readFileSync(index, 'utf8')).urls.find((u) => u.filename === name)
if (!entry) throw new Error(`${name} non trovato su PyPI`)
curl(entry.url, wheel)
const zip = readFileSync(wheel)
const got = createHash('sha256').update(zip).digest('hex')
if (got !== sha) throw new Error(`SHA-256 di PDFium diverso da quello atteso: ${got}`)

// Lettore ZIP minimo: indice centrale + deflate.
let e = zip.length - 22
while (zip.readUInt32LE(e) !== 0x06054b50) e--
let p = zip.readUInt32LE(e + 16)
let found = false
for (let i = 0; i < zip.readUInt16LE(e + 10); i++) {
  const [method, csize, nlen, xlen, clen, off] = [zip.readUInt16LE(p + 10), zip.readUInt32LE(p + 20), zip.readUInt16LE(p + 28), zip.readUInt16LE(p + 30), zip.readUInt16LE(p + 32), zip.readUInt32LE(p + 42)]
  const path = zip.toString('utf8', p + 46, p + 46 + nlen)
  p += 46 + nlen + xlen + clen
  const isLib = path === `pypdfium2_raw/${lib}`
  const isLicense = path.includes('/BUILD_LICENSES/') && /\/[^/]+$/.test(path) && !/android|musl|v8_xfa/.test(path)
  if (!isLib && !isLicense) continue
  const start = off + 30 + zip.readUInt16LE(off + 26) + zip.readUInt16LE(off + 28)
  const raw = zip.subarray(start, start + csize)
  const data = method === 8 ? inflateRawSync(raw) : raw
  writeFileSync(isLib ? join(out, lib) : join(out, 'licenze', path.split('/').pop()), data)
  found ||= isLib
}
if (!found) throw new Error('Libreria PDFium assente nel pacchetto')
rmSync(wheel); rmSync(index)
writeFileSync(stamp, sha)
console.log(`PDFium pronto in ${out}`)
