import { image } from './api'

export interface Shot { key: string; url: string; ratio: number }

const cache = new Map<string, Promise<Shot>>()

function shot(key: string, args: Record<string, unknown>): Promise<Shot> {
  let p = cache.get(key)
  if (!p) {
    p = image('preview', args).then(async (url) => {
      const i = new Image()
      i.src = url
      await i.decode()
      return { key, url, ratio: i.naturalWidth / i.naturalHeight }
    })
    p.catch(() => cache.delete(key))
    cache.set(key, p)
    if (cache.size > 12) {
      const [old, v] = cache.entries().next().value!
      cache.delete(old)
      v.then((s) => setTimeout(() => URL.revokeObjectURL(s.url), 4000), () => {})
    }
  }
  return p
}

/** Anteprima del foglio: tiene quella vecchia finché la nuova non è pronta, se è dello stesso documento. */
export class Preview {
  shown = $state.raw<Shot | null>(null)
  #group = ''
  #want = ''

  /** Prepara in anticipo il foglio che verrà dopo. */
  soon(group: string, args: Record<string, unknown>) {
    shot(group + JSON.stringify(args), args).catch(() => {})
  }

  ask(group: string, args: Record<string, unknown> | null) {
    if (group !== this.#group) {
      this.#group = group
      this.shown = null
    }
    const key = args ? group + JSON.stringify(args) : ''
    this.#want = key
    if (!args) return
    const go = () =>
      shot(key, args).then(
        (s) => this.#want === key && (this.shown = s),
        () => {},
      )
    if (!this.shown || cache.has(key)) {
      go()
      return
    }
    const timer = setTimeout(go, 110)
    return () => clearTimeout(timer)
  }
}
