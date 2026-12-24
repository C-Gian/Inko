<script lang="ts">
  import { call, chooseTarget, image, type Code, type ScanPage, type ScanQuality } from './lib/api'
  import { fail, save, store } from './lib/store.svelte'
  import { t } from './lib/i18n.svelte'
  import Icon from './lib/Icon.svelte'
  import Segments from './lib/Segments.svelte'
  import Dialog from './lib/Dialog.svelte'

  type Crop = [number, number, number, number]
  const scan = $derived(store.s.scan)
  const pages = $derived(scan.pages)
  const color = $derived(store.s.settings.scan?.color ?? true)
  const quality = $derived<ScanQuality>(store.s.settings.scan?.quality ?? 'good')
  let current = $state<number | null>(null)
  const page = $derived(pages.find((p) => p.id === current) ?? pages[pages.length - 1])
  let clearing = $state(false)
  let saving = $state(false)

  // Un'immagine per ogni pagina e verso: cambia solo se la pagina gira.
  const images = $state<Record<string, string>>({})
  const asked = new Set<string>()
  function load(p: ScanPage, side: number) {
    const k = `${p.id}-${p.turns}-${side}`
    if (!asked.has(k)) {
      asked.add(k)
      image('scan-page', { id: p.id, side }).then((u) => (images[k] = u), () => asked.delete(k))
    }
    return k
  }
  $effect(() => {
    for (const p of pages) load(p, 220)
    if (page) load(page, 1500)
  })

  $effect(() => {
    if (store.device?.canScan) call('scan-caps').catch(() => {})
  })

  const remember = (v: Partial<{ color: boolean; quality: ScanQuality }>) => save({ scan: { color, quality, ...v } })
  async function go() {
    try {
      current = await call<number>('scan', { quality, color: scan.caps ? color && scan.caps.color : color })
    } catch {
      // Il motivo è nello stato, e si legge accanto al pulsante.
    }
  }
  async function saveAs(format: 'pdf' | 'jpg') {
    const day = new Date().toLocaleDateString('sv')
    const path = await chooseTarget(`${t('s.name')} ${day}`, format)
    if (!path) return
    saving = true
    try {
      const n = await call<number>('scan-save', { path, format })
      store.say(n > 1 ? t('s.saved.n', { n }) : t('s.saved'))
    } catch (e) {
      fail(e)
    }
    saving = false
  }
  async function copy() {
    saving = true
    try {
      await call('scan-print')
    } catch (e) {
      fail(e)
    }
    saving = false
  }
  const edit = (id: number, action: string, crop?: Crop) => call('scan-edit', { id, action, crop })

  const src = $derived(page && (images[`${page.id}-${page.turns}-1500`] ?? images[`${page.id}-${page.turns}-220`]))

  // Ritaglio
  let W = $state(500)
  let H = $state(400)
  const box = $derived.by(() => {
    if (!page) return { w: 0, h: 0 }
    const r = page.width / page.height
    const h = Math.min(H - 40, (W - 40) / r)
    return { w: h * r, h }
  })
  let live = $state<Crop | null>(null)
  $effect(() => {
    void page?.crop
    live = null
  })
  const crop = $derived<Crop>(live ?? page?.crop ?? [0, 0, 1, 1])
  const MIN = 0.06
  const CORNERS = [[0, 1], [2, 1], [2, 3], [0, 3]] as const

  function moved(c: Crop, k: number, dx: number, dy: number): Crop {
    const n = [...c] as Crop
    const [x, y] = CORNERS[k]
    n[x] = x === 0 ? Math.min(c[2] - MIN, Math.max(0, c[0] + dx)) : Math.max(c[0] + MIN, Math.min(1, c[2] + dx))
    n[y] = y === 1 ? Math.min(c[3] - MIN, Math.max(0, c[1] + dy)) : Math.max(c[1] + MIN, Math.min(1, c[3] + dy))
    return n
  }
  function grab(e: PointerEvent, k: number) {
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const start = crop
    const id = page.id
    const move = (m: PointerEvent) => (live = moved(start, k, (m.clientX - e.clientX) / box.w, (m.clientY - e.clientY) / box.h))
    const up = () => {
      el.removeEventListener('pointermove', move)
      if (live) edit(id, 'crop', live)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('lostpointercapture', up, { once: true })
  }
  function nudge(e: KeyboardEvent, k: number) {
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key]
    if (!d) return
    e.preventDefault()
    const q = e.shiftKey ? 0.05 : 0.01
    live = moved(crop, k, d[0] * q, d[1] * q)
    edit(page.id, 'crop', live)
  }

  const error = $derived.by(() => {
    const e = scan.error as string | Code | null
    return e ? t(`se.${typeof e === 'string' ? e : e.code}`) : ''
  })
</script>

<div class={['view', { has: pages.length > 0 }]}>
  {#if pages.length}
    <ol class="thumbs">
      {#each pages as p, i (p.id)}
        <li><button aria-label={t('s.page', { n: i + 1 })} aria-pressed={p.id === page?.id} onclick={() => (current = p.id)}>
          <img src={images[`${p.id}-${p.turns}-220`]} alt="" /><span>{i + 1}</span>
        </button></li>
      {/each}
    </ol>
  {/if}

  <div class="glass" bind:clientWidth={W} bind:clientHeight={H}>
    {#if page && !scan.busy}
      <div class="page" style:width="{box.w}px" style:height="{box.h}px">
        {#if src}<img {src} alt={t('s.page', { n: pages.indexOf(page) + 1 })} />{/if}
        <div class="shade"><div class="crop" style:left="{crop[0] * 100}%" style:top="{crop[1] * 100}%" style:right="{(1 - crop[2]) * 100}%" style:bottom="{(1 - crop[3]) * 100}%"></div></div>
        {#each CORNERS as [x, y], k (k)}
          <button class={['corner', { nesw: k % 2 === 1 }]} style:left="{crop[x] * 100}%" style:top="{crop[y] * 100}%" aria-label={t('s.corner', { n: k + 1 })} onpointerdown={(e) => grab(e, k)} onkeydown={(e) => nudge(e, k)}></button>
        {/each}
      </div>
      <div class="tools">
        <button class="round" aria-label={t('s.rotate')} title={t('s.rotate')} onclick={() => edit(page.id, 'rotate')}><Icon name="rotate" /></button>
        {#if pages.length > 1}
          <button class="round" aria-label={t('s.up')} title={t('s.up')} disabled={page === pages[0]} onclick={() => edit(page.id, 'up')}><Icon name="up" /></button>
          <button class="round" aria-label={t('s.down')} title={t('s.down')} disabled={page === pages[pages.length - 1]} onclick={() => edit(page.id, 'down')}><Icon name="down" /></button>
        {/if}
        <button class="round" aria-label={t('s.remove')} title={t('s.remove')} onclick={() => edit(page.id, 'remove')}><Icon name="trash" /></button>
      </div>
    {:else if scan.busy}
      <div class="page blank" style:height="{Math.min(H - 40, 520)}px"></div>
      <div class="lamp"></div>
    {:else}
      <div class="place">
        <svg aria-hidden="true" viewBox="0 0 220 150">
          <rect x="6" y="6" width="208" height="138" rx="10" fill="none" stroke="var(--slot-lip)" stroke-width="2" />
          <path d="M22 134 V50 h116 v84z" fill="var(--paper)" />
          <path d="M36 66h52M36 80h84M36 92h84M36 104h60" stroke="var(--paper-line)" stroke-width="4" stroke-linecap="round" />
          <path d="M7 143l11-1-10-10z" fill="var(--cyan)" stroke="var(--cyan)" stroke-width="2" stroke-linejoin="round" />
        </svg>
        <h2>{t('s.empty.t')}</h2>
        <p>{t('s.empty.p')}</p>
      </div>
    {/if}
  </div>

  <div class="side">
    {#if !scan.caps || scan.caps.color}
      <Segments label={t('s.color')} value={color} onpick={(v) => remember({ color: v })} items={[{ value: true, label: t('o.colour') }, { value: false, label: t('s.gray') }]} />
    {/if}
    <Segments label={t('o.quality')} value={quality} onpick={(v) => remember({ quality: v })} items={[{ value: 'fast', label: t('s.fast') }, { value: 'good', label: t('s.good') }, { value: 'best', label: t('s.best') }]} />
    {#if error}
      <p class="error" role="alert">{error}</p>
    {:else if pages.length && !scan.busy}
      <p class="mute">{t('s.crop')}</p>
    {/if}
  </div>

  <footer>
    {#if scan.busy}
      <b role="status">{t('s.busy')}</b>
      <div class="actions"><button class="ghost" onclick={() => call('scan-stop')}>{t('s.stop')}</button></div>
    {:else if pages.length}
      <div class="actions left">
        <button class="ghost" onclick={go}>{t('s.more')}</button>
        <button class="link mute" onclick={() => (scan.unsaved ? (clearing = true) : call('scan-clear'))}>{t('s.clear')}</button>
      </div>
      <div class="actions">
        <button class="ghost" disabled={saving} onclick={copy}>{t('s.print')}</button>
        <button class="ghost" disabled={saving} onclick={() => saveAs('jpg')}>{t('s.jpg')}</button>
        <button class="main" disabled={saving} onclick={() => saveAs('pdf')}>{t('s.pdf')}</button>
      </div>
    {:else}
      <div class="actions"><button class="main" disabled={!store.device?.canScan} onclick={go}>{t('s.go')}</button></div>
    {/if}
  </footer>
</div>

{#if clearing}
  <Dialog title={t('s.clear.ask')} onclose={() => (clearing = false)}>
    <div class="choices">
      <button class="ghost" onclick={() => (clearing = false)}>{t('no')}</button>
      <button class="main danger" onclick={() => { clearing = false; call('scan-clear') }}>{t('s.clear.yes')}</button>
    </div>
  </Dialog>
{/if}

<style>
  .view {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template: 'glass side' 1fr 'foot foot' auto / 1fr 290px;
    column-gap: 28px;
  }
  .view.has {
    grid-template: 'thumbs glass side' 1fr 'foot foot foot' auto / 76px 1fr 290px;
  }
  .thumbs {
    grid-area: thumbs;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 4px;
    margin: -4px;
    scrollbar-width: none;
  }
  .thumbs button {
    display: block;
    width: 72px;
    background: var(--paper);
    border-radius: 3px;
    position: relative;
    overflow: hidden;
    min-height: 60px;
  }
  .thumbs button[aria-pressed='true'] {
    outline: 3px solid var(--cyan);
    outline-offset: 0;
  }
  .thumbs button:focus-visible {
    outline: 3px solid var(--text);
    outline-offset: 0;
  }
  .thumbs img {
    display: block;
    width: 100%;
  }
  .thumbs img:not([src]) {
    visibility: hidden;
  }
  .thumbs span {
    position: absolute;
    left: 4px;
    bottom: 4px;
    min-width: 20px;
    text-align: center;
    border-radius: 6px;
    background: var(--ink);
    color: var(--paper);
    font-size: 12.5px;
    font-weight: 600;
  }
  .glass {
    grid-area: glass;
    background: var(--slot);
    border-radius: 14px;
    box-shadow: 0 1px 0 var(--slot-lip);
    display: grid;
    place-items: center;
    position: relative;
    overflow: hidden;
    min-height: 0;
    min-width: 0;
  }
  .page {
    position: relative;
    background: var(--paper);
  }
  .page img {
    display: block;
    width: 100%;
    height: 100%;
    -webkit-user-drag: none;
  }
  .blank {
    aspect-ratio: 0.707;
    max-width: 90%;
  }
  .crop {
    position: absolute;
    border: 2px solid var(--paper-cyan);
    box-shadow: 0 0 0 2000px rgb(4 6 9 / 0.5);
  }
  .shade {
    position: absolute;
    inset: 0;
    overflow: hidden;
    pointer-events: none;
  }
  .corner {
    position: absolute;
    width: 44px;
    height: 44px;
    margin: -22px;
    display: grid;
    place-items: center;
    cursor: nwse-resize;
    touch-action: none;
    border-radius: 22px;
  }
  .corner.nesw {
    cursor: nesw-resize;
  }
  .corner::after {
    content: '';
    box-sizing: content-box;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--paper-cyan);
    border: 2px solid #fff;
    transition: scale 0.14s;
  }
  .corner:hover::after,
  .corner:active::after {
    scale: 1.3;
  }
  .corner:focus-visible {
    outline-color: var(--paper-cyan);
    outline-offset: -8px;
  }
  .tools {
    position: absolute;
    right: 10px;
    top: 10px;
    display: flex;
    flex-direction: column;
    background: var(--raised);
    border-radius: 22px;
  }
  .tools .round:hover:not(:disabled) {
    background: var(--ground);
  }
  /* La lampada dello scanner. */
  .lamp {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    height: 3px;
    background: #8fe3ff;
    box-shadow: 0 0 34px 12px rgb(44 184 230 / 0.55);
    animation: lamp 3.4s ease-in-out infinite alternate;
  }
  @keyframes lamp {
    from {
      transform: translateY(20px);
    }
    to {
      transform: translateY(calc(min(100vh, 900px) - 330px));
    }
  }
  .place {
    text-align: center;
    padding: 24px;
    max-width: 440px;
    color: #eef1f5;
  }
  .place svg {
    width: min(250px, 70%);
    max-height: 34vh;
  }
  .place h2 {
    font-size: 27px;
    font-weight: 600;
    letter-spacing: -0.025em;
    margin: 18px 0 6px;
    text-wrap: balance;
  }
  .place p {
    color: #a3acba;
    text-wrap: balance;
  }
  :global([data-theme='light']) .place,
  :global([data-theme='light']) .place p {
    color: #12151c;
  }
  .side {
    grid-area: side;
    align-self: center;
    display: flex;
    flex-direction: column;
    gap: 18px;
    --track: var(--raised);
  }
  .side p {
    font-size: 14px;
  }
  .error {
    color: var(--magenta);
    font-weight: 500;
  }
  footer {
    grid-area: foot;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 14px;
    padding: 20px 0 26px;
    min-height: 102px;
  }
  footer b {
    font-size: 21px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-left: auto;
  }
  .actions.left {
    margin: 0;
    gap: 18px;
  }
  .choices {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 10px;
    margin-top: 20px;
  }
  @media (max-width: 860px) {
    .view {
      grid-template: 'glass' 1fr 'side' auto 'foot' auto / 1fr;
      row-gap: 14px;
    }
    .view.has {
      grid-template: 'thumbs' auto 'glass' 1fr 'side' auto 'foot' auto / 1fr;
    }
    .thumbs {
      flex-direction: row;
    }
    .thumbs button {
      width: 46px;
      height: 60px;
    }
    .thumbs img {
      height: 100%;
      object-fit: cover;
    }
    .side {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
      align-self: end;
      gap: 12px 16px;
    }
    .side p {
      grid-column: 1 / -1;
    }
    .side .mute {
      display: none;
    }
    footer {
      flex-wrap: wrap;
      padding-top: 4px;
    }
  }
  @media (max-width: 620px) {
    .place {
      padding: 14px;
    }
    .place svg {
      max-height: 17vh;
    }
    .place h2 {
      font-size: 22px;
      margin-top: 10px;
    }
    .side {
      grid-template-columns: 1fr;
    }
    .side :global(legend) {
      position: absolute;
      clip-path: inset(50%);
    }
    footer {
      gap: 10px;
      padding-bottom: 18px;
    }
    .actions.left {
      flex: 1;
      justify-content: space-between;
    }
    .actions .main {
      min-width: 0;
      padding: 0 20px;
      font-size: 17px;
    }
    .actions .ghost {
      padding: 0 14px;
    }
  }
</style>
