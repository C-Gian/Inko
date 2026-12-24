import { call, listen, type Code, type Device, type DragEvent, type Job, type Options, type Settings, type State } from './api'
import { setLang, t } from './i18n.svelte'

export type View = 'print' | 'scan' | 'settings'

const DEFAULTS: Options = {
  copies: 1, pages: '', color: true, quality: 'normal', media: '', mediaType: '', fit: 'fit', orient: 'auto', borderless: false,
  sides: 'one', backReverse: false, backRotate: false,
}

class Store {
  s = $state.raw<State>(null!)
  view = $state<View>('print')
  options = $state<Options>({ ...DEFAULTS })
  optionsOpen = $state(false)
  /** Lavoro mostrato nella schermata principale. */
  focus = $state<number | null>(null)
  drag = $state<DragEvent | null>(null)
  toast = $state<string | null>(null)
  /** File protetto in attesa della password. */
  locked = $state<{ paths: string[]; wrong: boolean } | null>(null)
  closing = $state<{ busy: boolean } | null>(null)
  printersOpen = $state(false)

  device = $derived<Device | undefined>(this.s?.devices.find((d) => d.id === this.s.selected))
  job = $derived<Job | undefined>(this.s?.jobs.find((j) => j.id === this.focus))
  media = $derived(
    this.device?.caps?.media.find((m) => m.key === this.options.media) ??
      this.device?.caps?.media.find((m) => m.key === this.device?.caps?.media_default) ??
      this.device?.caps?.media[0],
  )
  active = $derived(this.s?.jobs.filter((j) => !ENDED.includes(j.phase)) ?? [])

  #timer = 0
  say(m: string) {
    this.toast = m
    clearTimeout(this.#timer)
    this.#timer = window.setTimeout(() => (this.toast = null), 6500)
  }
}
export const ENDED = ['done', 'canceled', 'failed', 'uncertain']
export const store = new Store()

export async function start() {
  apply(await call<State>('state'))
  await listen({
    state: apply,
    openError: (e) => fail(e, e.paths),
    closeAsked: (busy) => (store.closing = { busy }),
    drag: onDrag,
  })
  // Uno stato può essere cambiato tra la prima lettura e l'ascolto.
  apply(await call<State>('state'))
  Object.assign(store.options, store.s.settings.options ?? {})
  call('ready').catch(() => {})
  if (store.s.canUpdate) setTimeout(() => call('update-check').catch(() => {}), 6000)
}

const seen = new Set<number>()

function apply(s: State) {
  const first = !store.s
  const doc = store.s?.doc?.id
  store.s = s
  if (first || s.settings.theme !== document.documentElement.dataset.theme) document.documentElement.dataset.theme = s.settings.theme ?? 'dark'
  setLang(s.settings.lang ?? 'it')
  if (s.doc && s.doc.id !== doc) {
    // Nuovo documento: si guarda quello, e le scelte legate al vecchio si azzerano.
    store.focus = null
    store.view = 'print'
    Object.assign(store.options, { pages: '', copies: 1, orient: 'auto' })
  }
  if (store.focus !== null && !s.jobs.some((j) => j.id === store.focus)) store.focus = null
  // Una stampa finita mentre si guardava altro: basta un avviso.
  for (const j of s.jobs) {
    if (j.id !== store.focus && (j.phase === 'done' || j.phase === 'canceled') && !seen.has(j.id)) {
      seen.add(j.id)
      if (!first && j.phase === 'done') store.say(t('q.done', { n: j.title }))
      call('dismiss', { id: j.id })
    }
  }
  // Domande in sospeso: vanno mostrate appena possibile.
  if (store.focus === null) store.focus = s.jobs.find((j) => ['uncertain', 'flip', 'failed'].includes(j.phase))?.id ?? null
  if (store.view === 'scan' && !store.device?.canScan && !s.scan.pages.length) store.view = 'print'
}

export function fail(e: unknown, paths?: string[]) {
  const c = (e as Code)?.code ?? 'internal'
  if (c === 'password' && paths) {
    store.locked = { paths, wrong: store.locked !== null }
    return
  }
  store.say(t(`err.${c}`))
}

export async function open(paths: string[], password?: string) {
  if (!paths.length) return
  try {
    await call('open', { paths, password })
    store.locked = null
  } catch (e) {
    if (password === undefined) store.locked = null
    fail(e, paths)
  }
}

function onDrag(d: DragEvent) {
  if (d.type === 'drop') {
    store.drag = null
    open(d.paths)
  } else if (d.type === 'leave') store.drag = null
  else {
    store.drag = { ...d, paths: [] }
    store.view = 'print'
  }
}

export async function print() {
  if (!store.s.doc) return
  const o = $state.snapshot(store.options)
  try {
    const id = await call<number>('print', { options: clean(o) })
    store.optionsOpen = false
    store.focus = id
    const { pages: _p, copies: _c, orient: _o, ...keep } = o
    save({ options: keep })
  } catch (e) {
    fail(e)
  }
}

/** Solo ciò che la stampante sa fare: le scelte ricordate possono venire da un'altra stampante. */
export function clean(o: Options): Options {
  const c = store.device?.caps
  if (!c) return o
  const m = store.media
  return {
    ...o,
    media: m?.key ?? '',
    color: o.color && c.color,
    borderless: o.borderless && !!m?.borderless,
    mediaType: c.media_types.includes(o.mediaType) ? o.mediaType : c.media_type_default,
    sides: o.sides === 'one' ? 'one' : c.duplex ? 'auto' : 'manual',
  }
}

export function save(s: Settings) {
  const settings = { ...store.s.settings, ...s }
  store.s = { ...store.s, settings }
  call('settings', { settings }).catch(() => {})
}

export async function reprint(job: Job, from: number) {
  const id = await call<number | null>('reprint', { id: job.id, from })
  if (id !== null) store.focus = id
}

export function dismiss(job: Job) {
  store.focus = null
  call('dismiss', { id: job.id })
}

/** Stessa grammatica del motore. Restituisce le pagine da zero, o null se il testo non è valido. */
export function parsePages(s: string, total: number): number[] | null {
  if (!s.trim()) return Array.from({ length: total }, (_, i) => i)
  const out: number[] = []
  for (const part of s.split(/[,;]/).map((p) => p.trim()).filter(Boolean)) {
    const m = part.match(/^(\d*)\s*(?:([-–])\s*(\d*))?$/)
    if (!m) return null
    const a = m[1] ? +m[1] : m[2] ? 1 : 0
    const b = m[2] ? (m[3] ? +m[3] : total) : a
    if (!a || a > b || a > total) return null
    for (let i = a; i <= Math.min(b, total); i++) out.push(i - 1)
  }
  return out.length ? out : null
}
