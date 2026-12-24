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
  /** Opzioni con cui è partito ogni lavoro, per mostrarne il foglio. */
  sheets = new Map<number, { doc: number; options: Options }>()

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
    openError: (e) => fail(e),
    closeAsked: (busy) => (store.closing = { busy }),
    drag: onDrag,
  })
  // Uno stato può essere cambiato tra la prima lettura e l'ascolto.
  apply(await call<State>('state'))
  Object.assign(store.options, store.s.settings.options ?? {})
  if (store.s.canUpdate) setTimeout(() => call('update-check').catch(() => {}), 6000)
}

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
  // Domande in sospeso: vanno mostrate appena possibile.
  if (store.focus === null) {
    const ask = s.jobs.find((j) => j.phase === 'uncertain' || j.phase === 'flip' || (j.phase === 'failed' && !s.doc))
    if (ask) store.focus = ask.id
  }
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
  else store.drag = d
}

export async function print() {
  const doc = store.s.doc
  if (!doc) return
  const o = $state.snapshot(store.options)
  try {
    const id = await call<number>('print', { options: clean(o) })
    store.sheets.set(id, { doc: doc.id, options: o })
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
    sides: o.sides === 'auto' && !c.duplex ? 'manual' : o.sides,
  }
}

export function save(s: Settings) {
  const settings = { ...store.s.settings, ...s }
  store.s = { ...store.s, settings }
  call('settings', { settings }).catch(() => {})
}

export async function reprint(job: Job, from: number) {
  const sheet = store.sheets.get(job.id)
  const id = await call<number | null>('reprint', { id: job.id, from })
  if (id !== null) {
    if (sheet) store.sheets.set(id, sheet)
    store.focus = id
  }
}

export function dismiss(job: Job) {
  store.focus = null
  call('dismiss', { id: job.id })
}
