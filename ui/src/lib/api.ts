/** Contratto con il motore. I codici diventano parole in i18n.ts. */
export interface Supply { name: string; color: string; level: number | null; low: boolean }
export type Kind = 'searching' | 'ready' | 'printing' | 'attention' | 'unreachable'
export interface Status { kind: Kind; reasons: string[]; notices: string[]; supplies: Supply[] }
export interface Media { key: string; label: string; width: number; height: number; margins: number[]; borderless: boolean }
export interface Caps {
  color: boolean; duplex: boolean; media: Media[]; media_default: string; media_types: string[]; media_type_default: string
  qualities: number[]; copies_max: number
}
export interface Device {
  id: string; name: string; location: string; status: Status; caps: Caps | null
  canScan: boolean; network: boolean; manual: boolean; printable: boolean
}
export type Phase = 'queued' | 'preparing' | 'printing' | 'paused' | 'flip' | 'canceling' | 'done' | 'canceled' | 'failed' | 'uncertain'
export interface Job {
  id: number; title: string; device: string; phase: Phase; total: number; done: number; progress: number
  reasons: string[]; counted: boolean; canReprint: boolean; manualDuplex: boolean; first: number
}
export interface Doc { id: number; title: string; photo: boolean; pages: [number, number][] }
export interface ScanPage { id: number; crop: [number, number, number, number]; turns: number; width: number; height: number }
export interface Code { code: string; paths?: string[] }
export interface Settings {
  theme?: 'dark' | 'light'; lang?: 'it' | 'en'; options?: Partial<Options>; scan?: { color: boolean; quality: ScanQuality }
}
export type ScanQuality = 'fast' | 'good' | 'best'
export interface State {
  devices: Device[]; selected: string | null; jobs: Job[]; searching: boolean; version: string; canUpdate: boolean
  doc: Doc | null; opening: boolean
  scan: { busy: boolean; error: string | null; caps: { color: boolean; gray: boolean; dpis: number[] } | null; pages: ScanPage[]; unsaved: boolean }
  update: {
    phase: 'idle' | 'checking' | 'none' | 'available' | 'downloading' | 'installing' | 'error'
    info: { version: string; notes: string; size: number } | null; received: number; error: Code | null
  }
  settings: Settings
}
export interface Options {
  copies: number; pages: string; color: boolean; quality: 'draft' | 'normal' | 'high'; media: string; mediaType: string
  fit: 'fit' | 'fill' | 'actual'; orient: 'auto' | 'portrait' | 'landscape'; borderless: boolean
  sides: 'one' | 'manual' | 'auto'; backReverse: boolean; backRotate: boolean
}

export const bridge = import.meta.env.MODE === 'ponte'

export async function call<T = unknown>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  if (bridge) {
    const r = await fetch(`/api/${cmd}`, { method: 'POST', body: JSON.stringify(args) })
    const json = r.headers.get('content-type') === 'application/json'
    const v = json ? await r.json() : await r.arrayBuffer()
    if (!r.ok) throw v
    return v as T
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<T>('inko', { cmd, args })
}

export async function image(cmd: string, args: Record<string, unknown>): Promise<string> {
  return URL.createObjectURL(new Blob([await call<ArrayBuffer>(cmd, args)]))
}

export interface DragEvent { type: 'enter' | 'over' | 'drop' | 'leave'; x: number; y: number; paths: string[] }

export async function listen(on: {
  state: (s: State) => void; openError: (e: Code) => void; closeAsked: (busy: boolean) => void; drag: (d: DragEvent) => void
}) {
  if (bridge) {
    let last = ''
    const poll = async () => {
      const r = await fetch('/rev').then((r) => r.text()).catch(() => last)
      if (r !== last) {
        last = r
        on.state(await call<State>('state'))
      }
      setTimeout(poll, 60)
    }
    poll()
    return
  }
  const { listen } = await import('@tauri-apps/api/event')
  const { getCurrentWebview } = await import('@tauri-apps/api/webview')
  await listen<State>('state', (e) => on.state(e.payload))
  await listen<Code>('open-error', (e) => on.openError(e.payload))
  await listen<{ busy: boolean }>('close-asked', (e) => on.closeAsked(e.payload.busy))
  await getCurrentWebview().onDragDropEvent(({ payload: p }) => {
    const k = window.devicePixelRatio
    const pos = 'position' in p ? p.position : { x: 0, y: 0 }
    on.drag({ type: p.type, x: pos.x / k, y: pos.y / k, paths: 'paths' in p ? p.paths : [] })
  })
}

export const EXTENSIONS = ['pdf', 'jpg', 'jpeg', 'jfif', 'png', 'webp', 'txt', 'md', 'csv', 'log', 'doc', 'docx', 'docm', 'rtf', 'odt', 'xls', 'xlsx', 'xlsm', 'ods', 'ppt', 'pptx', 'ppsx', 'odp']

export async function chooseFiles(name: string): Promise<string[]> {
  if (bridge) {
    const p = prompt(name)
    return p ? p.split(',') : []
  }
  const { open } = await import('@tauri-apps/plugin-dialog')
  return (await open({ multiple: true, filters: [{ name, extensions: EXTENSIONS }] })) ?? []
}

export async function chooseTarget(name: string, ext: string): Promise<string | null> {
  if (bridge) return prompt(name)
  const { save } = await import('@tauri-apps/plugin-dialog')
  return save({ defaultPath: `${name}.${ext}`, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
}
