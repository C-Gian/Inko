<script lang="ts">
  import { cubicOut } from 'svelte/easing'
  import { call, chooseFiles, type Device, type Job } from './lib/api'
  import { clean, dismiss, ENDED, open, parsePages, print, reprint, store } from './lib/store.svelte'
  import { has, mediaLabel, t } from './lib/i18n.svelte'
  import { Preview } from './lib/preview.svelte'
  import Icon from './lib/Icon.svelte'
  import Drop from './lib/Drop.svelte'
  import Options from './lib/Options.svelte'
  import AddByAddress from './lib/AddByAddress.svelte'

  const s = $derived(store.s)
  const device = $derived(store.device)
  const job = $derived(store.job)
  const doc = $derived(s.doc)
  const mode = $derived(
    job ? (job.phase === 'flip' ? 'flip' : 'job')
    : s.opening ? 'opening'
    : !device ? 'find'
    : device.status.kind === 'unreachable' ? 'lost'
    : doc ? 'doc' : 'empty',
  )
  const pages = $derived(doc ? parsePages(store.options.pages, doc.pages.length) : [])
  // Finché l'elenco delle pagine è scritto male, si continua a vedere l'ultimo valido.
  let valid = 1
  const count = $derived(pages ? (valid = pages.length) : valid)
  let sheet = $state(0)
  let adding = $state(false)
  let queueOpen = $state(false)
  $effect(() => {
    void doc?.id
    sheet = 0
  })
  $effect(() => {
    if (pages && sheet >= pages.length) sheet = Math.max(0, pages.length - 1)
  })

  // Il foglio riempie lo spazio disponibile con le sue proporzioni vere.
  let W = $state(800)
  let H = $state(500)
  const wide = $derived(W >= 560)
  const preview = new Preview()
  const side = $derived(job ? Math.min(job.done, Math.max(0, job.total - 1)) : 0)
  const width = $derived(Math.min(1800, Math.ceil(((H / 1.3) * devicePixelRatio) / 300) * 300))
  const real = $derived(clean(store.options))

  $effect(() => {
    if (job) {
      const n = job.phase === 'done' ? 0 : side
      const g = (n: number) => `j${job.id}-${n}-`
      if (n + 1 < job.total && !ENDED.includes(job.phase)) preview.soon(g(n + 1), { job: job.id, sheet: n + 1, width })
      return preview.ask(g(n), { job: job.id, sheet: n, width })
    }
    if (!doc || !pages) return preview.ask(`d${doc?.id}`, null)
    // Solo ciò che cambia l'aspetto del foglio, così copie e qualità non lo ridisegnano.
    const options = { ...real, pages: store.options.pages, copies: 1, quality: 'normal', sides: 'one' }
    return preview.ask(`d${doc.id}`, { options, sheet: Math.min(sheet, pages.length - 1), width })
  })
  let last = 0
  const ratio = $derived(preview.shown ? (last = preview.shown.ratio) : job && last ? last : (store.media ? store.media.width / store.media.height : 0.707))
  const room = $derived(wide ? Math.max(220, W - 250) : W)
  const sh = $derived(Math.min(H - 6, room / ratio))
  const sw = $derived(sh * ratio)

  // Quanto del foglio è già entrato nella stampante: viene dall'avanzamento vero.
  const within = $derived.by(() => {
    if (!job || !job.total || ENDED.includes(job.phase) && job.phase !== 'uncertain') return 0
    if (job.phase === 'failed') return 0
    const p = job.progress * job.total - job.done
    // In pausa il foglio resta riconoscibile, invece di sparire quasi del tutto.
    return Math.min(job.phase === 'paused' ? 0.6 : 0.94, Math.max(0, p))
  })
  const tone = $derived(job && ['failed', 'uncertain'].includes(job.phase) ? 'magenta' : job?.phase === 'paused' ? 'yellow' : 'cyan')
  const fill = $derived(job && job.phase !== 'canceled' ? (['done', 'failed', 'uncertain'].includes(job.phase) ? 1 : job.progress) : 0)

  const reason = $derived((r: string[]) => {
    const k = r[0] ?? 'other'
    return has(`fix.${k}.t`) ? k : 'other'
  })
  const idle = $derived(device?.status.kind === 'attention' ? reason(device.status.reasons) : null)
  const others = $derived(store.active.filter((j) => j.id !== store.focus))
  const resumable = $derived(!!job && job.canReprint && job.counted && !job.manualDuplex && job.done > 0 && job.done < job.total)

  const message = $derived.by(() => {
    if (!job) return null
    const r = job.reasons[0] ?? ''
    if (job.phase === 'paused') {
      const k = reason(has(`fix.${r}.t`) && r !== 'other' ? job.reasons : (device?.status.reasons ?? []))
      return { h: t(`fix.${k}.t`), p: t(`fix.${k}`) }
    }
    if (job.phase === 'uncertain') return { h: t('j.unsure'), p: t(has(`u.${r}`) ? `u.${r}` : 'u.lost') }
    if (job.phase === 'failed') {
      const p = r === 'interrupted' && resumable ? t('f.interrupted.n', { n: job.done, t: job.total }) : t(has(`f.${r}`) ? `f.${r}` : 'f.interrupted')
      return { h: t('j.failed'), p }
    }
    if (job.phase === 'canceled') return { h: t('j.canceled'), p: !job.counted ? t('j.canceled.u') : job.done ? t('j.canceled.n', { n: job.done }) : t('j.canceled.0') }
    return null
  })
  const now = $derived.by(() => {
    if (!job) return ''
    const at = { a: job.first + side + 1, b: job.first + job.total }
    if (job.phase === 'queued') return t('j.queued')
    if (job.phase === 'flip') return t('j.half')
    if (job.phase === 'preparing' || !job.total) return t('j.preparing')
    if (job.phase === 'canceling') return t('j.canceling')
    if (job.phase === 'paused') return t('j.paused', at)
    if (job.phase === 'done') return t('j.done')
    return at.b === 1 ? t('j.one') : t(job.manualDuplex ? 'j.side' : 'j.page', at)
  })

  const choose = async () => open(await chooseFiles(t('empty.p')))
  const finish = (j: Job) => {
    dismiss(j)
    call('close')
  }
  const label = (d: Device) => [d.name, d.location].filter(Boolean).join(', ')

  /** Un foglio nuovo cade nella fessura; uno stampato ne risale. */
  function arrive(_: Element, { from = -34, fade = true, duration = 280 }: { from?: number | string; fade?: boolean; duration?: number }) {
    return {
      duration, easing: cubicOut,
      css: (k: number, u: number) => `transform: translateY(calc(${typeof from === 'number' ? from + 'px' : from} * ${u})); ${fade ? `opacity: ${k}` : ''}`,
    }
  }

  function keys(e: KeyboardEvent) {
    const el = e.target as HTMLElement
    if (e.key === 'Escape') {
      if (queueOpen) queueOpen = false
      else if (store.optionsOpen && !store.printersOpen) store.optionsOpen = false
    }
    if (mode !== 'doc' || !pages || el.closest('input, select, [role=dialog]')) return
    if (e.key === 'ArrowRight' || e.key === 'PageDown') sheet = Math.min(pages.length - 1, sheet + 1)
    if (e.key === 'ArrowLeft' || e.key === 'PageUp') sheet = Math.max(0, sheet - 1)
  }

  let box = $state<HTMLElement>()
  const drag = $derived.by(() => {
    if (!store.drag || !box) return null
    const r = box.getBoundingClientRect()
    return { x: store.drag.x - r.left, y: store.drag.y - r.top }
  })
</script>

<svelte:window onkeydown={keys} />

{#snippet blot()}
  {#if drag}
    <div class="blot" style:--x="{drag.x}px" style:--y="{drag.y}px"><span>{t('empty.drop')}</span></div>
  {/if}
{/snippet}

<div class={['view', { wide, open: store.optionsOpen && mode === 'doc' }]}>
  <div class="stage">
    <div class="space" bind:clientWidth={W} bind:clientHeight={H}>
      {#if mode === 'doc' || mode === 'job'}
        <div class={['group', { aside: !!message }]}>
          {#key job ? `${job.id}-${job.phase === 'done' ? 'done' : side}` : `d${doc?.id}`}
            <div
              class="sheet paper"
              bind:this={box}
              style:width="{sw}px"
              style:height="{sh}px"
              in:arrive={job?.phase === 'done' ? { from: '100%', fade: false, duration: 620 } : job && side > 0 ? { from: '-115%', fade: false, duration: 420 } : {}}
            >
              <div class={['move', { gray: job?.phase === 'queued' }]} style:transform="translateY({within * 100}%)">
                {#if preview.shown}<img src={preview.shown.url} alt={t('page.of', { a: sheet + 1, b: pages?.length ?? 1 })} />{/if}
                {@render blot()}
                {#if job?.phase === 'done'}<span class="done"><Icon name="check" size={34} /></span>{/if}
              </div>
            </div>
          {/key}
          {#if mode === 'doc' && doc}
            <div class="info">
              <div class="name">
                <b title={doc.title}>{doc.title}</b>
                {#if count > 1}<span class="mute">{t('page.of', { a: sheet + 1, b: count })}</span>{/if}
              </div>
              <div class="tools">
                {#if count > 1}
                  <button class="round line" aria-label={t('page.prev')} disabled={sheet === 0} onclick={() => sheet--}><Icon name="left" /></button>
                  <button class="round line" aria-label={t('page.next')} disabled={sheet >= count - 1} onclick={() => sheet++}><Icon name="right" /></button>
                {/if}
                <button class="round line" aria-label={t('file.close')} title={t('file.close')} onclick={() => call('close')}><Icon name="close" /></button>
              </div>
            </div>
          {:else if message}
            <div class="say" role="status">
              <h2>{message.h}</h2>
              <p>{message.p}</p>
            </div>
          {/if}
        </div>
      {:else}
        {#key mode}
          <div class={['note paper', { low: mode === 'empty' || mode === 'opening' }]} bind:this={box} in:arrive={{}}>
            {#if mode === 'empty'}
              <button class="target" onclick={choose} aria-label={t('empty.b')} tabindex="-1"></button>
              <svg aria-hidden="true" width="60" height="72" viewBox="0 0 64 76"><path d="M32 4C32 4 10 30 10 46a22 22 0 0 0 44 0C54 30 32 4 32 4Z" fill="none" stroke="currentColor" stroke-width="2.5" stroke-dasharray="5 6" stroke-linecap="round" /></svg>
              <h2>{t('empty.t')}</h2>
              <p>{t('empty.p')}</p>
              <button class="dark" onclick={choose}>{t('empty.b')}</button>
            {:else if mode === 'opening'}
              <Drop color="var(--ink)" size={56} falling />
              <h2>{t('opening')}</h2>
              <p>{t('opening.p')}</p>
            {:else if mode === 'lost'}
              <h2>{t('x.t')}</h2>
              <ol>
                {#each ['1', '2', '3'] as n (n)}
                  <li><b class="n">{n}</b><div><b>{t(`x.${n}`)}</b><p>{t(`x.${n}p`)}</p></div></li>
                {/each}
              </ol>
            {:else if mode === 'flip'}
              <h2>{t('flip.t')}</h2>
              <svg class="flip" aria-hidden="true" viewBox="0 0 340 118">
                <!-- Prima: fogli usciti, testo verso di te. Dopo: nel vassoio, testo verso il muro, inizio pagina in basso. -->
                <g fill="#fff" stroke="currentColor" stroke-width="2" stroke-linejoin="round">
                  <path d="M42 24h66v84H42z" /><path d="M36 18h66v84H36z" />
                </g>
                <path d="M46 34h34M46 46h46M46 56h46M46 66h28" stroke="var(--paper-cyan)" stroke-width="3.5" stroke-linecap="round" />
                <path d="M140 62c18-26 42-26 58-4" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" /><path d="M200 44l-1 16-15-4" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" />
                <path d="M236 14h66v84h-66z" fill="#fff" stroke="currentColor" stroke-width="2" stroke-linejoin="round" />
                <path d="M264 80h28M246 68h46M246 58h46M258 46h34" stroke="var(--paper-cyan)" stroke-width="3.5" stroke-linecap="round" stroke-dasharray="1 7" opacity=".75" />
                <path d="M222 98v12h94V98" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <ol>
                {#each ['1', '2', '3'] as n (n)}
                  <li><b class="n">{n}</b><div><p class="strong">{t(`flip.${n}`)}</p></div></li>
                {/each}
              </ol>
            {:else if s.devices.length}
              <h2>{t('w.choose')}</h2>
              <ul>
                {#each s.devices as d (d.id)}
                  <li><button disabled={!d.printable && !d.canScan} onclick={() => call('select', { id: d.id })}><span><b>{label(d)}</b><small>{d.printable ? t(d.network ? 'p.net' : 'p.usb') : t('p.cannot')}</small></span><Icon name="right" /></button></li>
                {/each}
              </ul>
            {:else if s.searching}
              <Drop color="var(--paper-cyan)" size={56} falling />
              <h2>{t('w.search')}</h2>
              <p>{t('w.search.p')}</p>
            {:else}
              <h2>{t('w.none')}</h2>
              <p>{t('w.none.p')}</p>
              {#if adding}<div class="form"><AddByAddress dark onadded={() => (adding = false)} /></div>{/if}
            {/if}
            {@render blot()}
          </div>
        {/key}
      {/if}
    </div>
  </div>
  <div class="slot {tone}"><i style:transform="scaleX({fill})"></i></div>

  {#if store.optionsOpen && mode === 'doc'}<div class="options"><Options /></div>{/if}

  <footer>
    {#if job}
      <div class="now" role="status">
        {#if !message || job.phase === 'paused'}
          <b>{now}</b>
          <span class="mute">{job.phase === 'canceling' ? t('j.canceling.p') : job.phase === 'queued' ? t('j.queued.p') : job.title}</span>
        {:else}
          <span class="mute">{job.title}</span>
        {/if}
      </div>
      <div class="actions">
        {#if job.phase === 'flip'}
          <button class="ghost" onclick={() => call('cancel', { id: job.id })}>{t('j.cancel')}</button>
          <button class="main" onclick={() => call('continue', { id: job.id })}>{t('flip.b')}</button>
        {:else if job.phase === 'done'}
          {#if doc}<button class="ghost" onclick={() => dismiss(job)}>{t('j.again')}</button>{/if}
          <button class="main" onclick={() => finish(job)}>{t('j.new')}</button>
        {:else if job.phase === 'canceled'}
          <button class="main" onclick={() => dismiss(job)}>{t(doc ? 'j.back' : 'j.close')}</button>
        {:else if job.phase === 'failed' || job.phase === 'uncertain'}
          <button class="ghost" onclick={() => dismiss(job)}>{t(job.phase === 'failed' ? 'j.close' : job.canReprint ? 'j.ok' : 'j.got')}</button>
          {#if job.canReprint}
            {#if resumable}
              <button class="ghost" onclick={() => reprint(job, 0)}>{t('j.all')}</button>
              <button class="main" onclick={() => reprint(job, job.done)}>{t('j.resume', { n: job.first + job.done + 1 })}</button>
            {:else}
              <button class="main" onclick={() => reprint(job, 0)}>{t(job.phase === 'uncertain' || job.done ? 'j.all' : 'j.retry')}</button>
            {/if}
          {/if}
        {:else}
          <button class="ghost" onclick={choose}>{t('j.new')}</button>
          <button class="ghost" disabled={job.phase === 'canceling'} onclick={() => call('cancel', { id: job.id })}>{t('j.cancel')}</button>
        {/if}
      </div>
    {:else if mode === 'lost'}
      <p class="hint">{t('x.wait')}</p>
      <div class="actions">
        <button class="ghost" onclick={() => (store.printersOpen = true)}>{t('x.other')}</button>
        <button class="main" onclick={() => call('retry')}>{t('x.retry')}</button>
      </div>
    {:else if mode === 'find' && !s.searching}
      <span></span>
      <div class="actions">
        {#if !adding}<button class="ghost" onclick={() => (s.devices.length ? (store.printersOpen = true) : (adding = true))}>{t('w.ip')}</button>{/if}
        <button class={s.devices.length ? 'ghost' : 'main'} onclick={() => call('retry')}>{t('w.again')}</button>
      </div>
    {:else}
      {#if mode === 'doc'}
        <button class="summary" aria-expanded={store.optionsOpen} onclick={() => (store.optionsOpen = !store.optionsOpen)}>
          <span>{store.options.copies === 1 ? t('o.copy1') : t('o.copyn', { n: store.options.copies })}</span>
          {#if store.media}<span>{mediaLabel(store.media.label)}</span>{/if}
          <span>{t(real.color ? 'o.colour' : 'o.bw')}</span>
          <Icon name={store.optionsOpen ? 'down' : 'up'} />
        </button>
      {:else if !others.length}
        <p class="hint">{idle ? t(`fix.${idle}.t`) : t('empty.hint')}</p>
      {/if}
      <div class="actions">
        {#if others.length}
          <button class="ghost queue" aria-expanded={queueOpen} onclick={() => (others.length === 1 ? (store.focus = others[0].id) : (queueOpen = !queueOpen))}>
            <Drop color="var(--cyan)" size={18} falling />{t('q.show', { n: others.length })}
          </button>
        {/if}
        <button class="main" disabled={mode !== 'doc' || !pages} onclick={print}>{t('print')}</button>
      </div>
      {#if queueOpen && others.length > 1}
        <ul class="list" aria-label={t('q.t')}>
          {#each others as j (j.id)}
            <li>
              <button onclick={() => { store.focus = j.id; queueOpen = false }}><b>{j.title}</b><small>{t(j.phase === 'queued' ? 'j.queued' : j.phase === 'paused' ? 'r.paused' : 'st.printing')}</small></button>
              <button class="round" aria-label="{t('j.cancel')}: {j.title}" onclick={() => call('cancel', { id: j.id })}><Icon name="close" /></button>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}
  </footer>
</div>

<style>
  .view {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template: 'stage' 1fr 'slot' auto 'foot' auto / 1fr;
    position: relative;
  }
  .stage {
    grid-area: stage;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  /* Il foglio si vede solo sopra la fessura. */
  .space {
    flex: 1;
    min-height: 0;
    display: flex;
    justify-content: center;
    align-items: flex-end;
    clip-path: inset(-100vh -100vw 0 -100vw);
  }
  .slot {
    grid-area: slot;
    height: 10px;
    border-radius: 5px;
    background: var(--slot);
    box-shadow: 0 1px 0 var(--slot-lip);
    overflow: hidden;
    flex: none;
    position: relative;
  }
  .slot i {
    position: absolute;
    inset: 0;
    transform-origin: 0 0;
    background: var(--cyan);
    transition: transform 0.45s linear, background 0.3s;
  }
  .slot.yellow i {
    background: var(--yellow);
  }
  .slot.magenta i {
    background: var(--magenta);
  }

  .group {
    display: flex;
    align-items: flex-end;
    justify-content: center;
    gap: 22px;
    max-width: 100%;
  }
  .sheet {
    flex: none;
    position: relative;
    background: none;
  }
  .move {
    position: relative;
    width: 100%;
    height: 100%;
    background: var(--paper);
    border-radius: 3px 3px 0 0;
    overflow: hidden;
    transition: transform 0.45s linear, opacity 0.3s;
  }
  .move img {
    display: block;
    width: 100%;
    height: 100%;
    animation: show 0.18s;
  }
  .move.gray {
    opacity: 0.55;
  }
  @keyframes show {
    from {
      opacity: 0;
    }
  }
  .done {
    position: absolute;
    right: 16px;
    bottom: 18px;
    width: 64px;
    height: 64px;
    border-radius: 6% 50% 50% 50%;
    rotate: 45deg;
    display: grid;
    place-items: center;
    background: var(--paper-cyan);
    color: #fff;
    animation: stamp 0.3s 0.55s var(--ease) backwards;
  }
  .done :global(svg) {
    rotate: -45deg;
    translate: 3px 3px;
  }
  @keyframes stamp {
    from {
      transform: scale(1.7);
      opacity: 0;
    }
  }

  .info {
    width: 206px;
    flex: none;
    padding-bottom: 28px;
  }
  .name b {
    font-weight: 600;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .name span {
    display: block;
    font-size: 14px;
    font-variant-numeric: tabular-nums;
  }
  .tools {
    display: flex;
    gap: 6px;
    margin-top: 12px;
  }
  .say {
    width: 320px;
    flex: 0 1 320px;
    min-width: 200px;
    padding: 0 0 44px 18px;
    animation: show 0.25s;
  }
  .say h2 {
    font-size: 26px;
    font-weight: 600;
    letter-spacing: -0.02em;
    line-height: 1.12;
    margin-bottom: 9px;
    text-wrap: balance;
  }
  .say p {
    color: var(--muted);
    font-size: 16px;
  }

  /* Finestra stretta: le parole vanno sopra il foglio. */
  .view:not(.wide) .group {
    flex-direction: column-reverse;
    align-items: center;
    gap: 0;
  }
  .view:not(.wide) .info {
    position: absolute;
    z-index: 1;
    bottom: 100%;
    left: 0;
    right: 0;
    width: auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 0 0 12px;
  }
  .view:not(.wide):has(.info) {
    margin-top: 58px;
  }
  .view:not(.wide) .name {
    min-width: 0;
  }
  .view:not(.wide) .name b {
    -webkit-line-clamp: 1;
    line-clamp: 1;
  }
  .view:not(.wide) .tools {
    margin: 0;
    flex: none;
  }
  .view:not(.wide) .say {
    position: absolute;
    z-index: 2;
    left: 0;
    right: 0;
    top: 0;
    width: auto;
    padding: 0 0 36px;
    background: linear-gradient(var(--ground) 82%, transparent);
  }

  /* Fogli con istruzioni */
  .note {
    position: relative;
    width: min(470px, 100%);
    height: min(100%, 560px);
    padding: 40px;
    overflow: hidden auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: safe center;
    text-align: center;
    gap: 6px;
    border-radius: 3px 3px 0 0;
  }
  .note > :global(*) {
    flex: none;
  }
  .note h2 {
    margin-top: 16px;
  }
  .note .dark {
    margin-top: 22px;
    position: relative;
  }
  .target {
    position: absolute;
    inset: 0;
    cursor: pointer;
  }
  .note svg {
    color: var(--ink);
  }
  .note:has(ol) {
    align-items: stretch;
    text-align: left;
    justify-content: safe center;
  }
  .note:has(ol) h2,
  .note:has(ul) h2 {
    margin: 0 0 10px;
  }
  .note ol li {
    display: flex;
    gap: 22px;
    padding: 15px 0;
    border-top: 1px solid var(--paper-line);
  }
  .note ol li:first-child {
    border: 0;
  }
  .n {
    font-size: 26px;
    line-height: 1;
    font-weight: 600;
    width: 20px;
    flex: none;
  }
  .note ol div b {
    font-size: 17.5px;
    font-weight: 600;
  }
  .note p.strong {
    color: var(--ink);
  }
  .flip {
    width: 100%;
    max-height: 130px;
    margin: 6px 0 2px;
  }
  .note:has(.flip) ol li {
    padding: 11px 0;
  }
  .note ul {
    align-self: stretch;
  }
  .note ul button {
    width: 100%;
    min-height: 60px;
    padding: 10px 6px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    text-align: left;
    border-top: 1px solid var(--paper-line);
    transition: padding 0.16s var(--ease);
  }
  .note ul button:hover:not(:disabled) {
    padding-left: 14px;
    background: #e8ecf0;
  }
  .note ul b {
    font-weight: 600;
  }
  .note small {
    display: block;
    color: var(--ink-muted);
    font-size: 13.5px;
  }
  .form {
    margin-top: 18px;
    align-self: stretch;
  }

  /* L'inchiostro si allarga sul foglio dal punto in cui arriva il file. */
  .blot {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: var(--paper-cyan);
    color: #fff;
    font-size: 27px;
    font-weight: 600;
    letter-spacing: -0.025em;
    clip-path: circle(150% at var(--x) var(--y));
    animation: blot 0.42s cubic-bezier(0.2, 0.8, 0.3, 1);
    pointer-events: none;
  }
  @keyframes blot {
    from {
      clip-path: circle(0 at var(--x) var(--y));
    }
  }

  .options {
    grid-area: stage;
    position: absolute;
    z-index: 5;
    left: 0;
    right: 0;
    bottom: 0;
    max-height: calc(100% + 58px);
    display: flex;
    animation: rise 0.22s var(--ease);
  }
  .options > :global(*) {
    flex: 1;
    min-width: 0;
  }
  @media (min-width: 860px) {
    .view.open {
      grid-template: 'stage opts' 1fr 'slot slot' auto 'foot foot' auto / 1fr 350px;
      column-gap: 24px;
    }
    .view.open .options {
      grid-area: opts;
      position: static;
      align-self: end;
      margin: -34px 0 20px;
      max-height: calc(100% + 14px);
      min-height: 0;
      height: fit-content;
    }
  }
  @media (max-width: 859px) {
    .options > :global(*) {
      box-shadow: 0 -10px 40px var(--shade);
    }
  }
  @keyframes rise {
    from {
      transform: translateY(16px);
      opacity: 0;
    }
  }

  footer {
    grid-area: foot;
    position: relative;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 14px;
    padding: 20px 0 26px;
    min-height: 102px;
  }
  .actions {
    display: flex;
    gap: 10px;
    align-items: center;
    margin-left: auto;
    flex: none;
  }
  .hint {
    color: var(--muted);
    text-wrap: balance;
  }
  .now {
    min-width: 0;
  }
  .now b {
    display: block;
    font-size: 21px;
    font-weight: 600;
    letter-spacing: -0.015em;
    line-height: 1.25;
    font-variant-numeric: tabular-nums;
  }
  .now span {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .summary {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 48px;
    padding: 0 14px 0 20px;
    border-radius: 24px;
    border: 1px solid var(--line);
    background: var(--raised);
    font-weight: 500;
    min-width: 0;
    text-align: left;
    line-height: 1.2;
    transition: border-color 0.16s;
  }
  .summary:hover {
    border-color: var(--muted);
  }
  .summary span + span::before {
    content: '';
    display: inline-block;
    width: 3px;
    height: 3px;
    border-radius: 2px;
    background: var(--muted);
    margin-right: 10px;
    vertical-align: middle;
  }
  .queue {
    display: flex;
    gap: 9px;
    align-items: center;
  }
  .list {
    position: absolute;
    right: 0;
    bottom: calc(100% - 10px);
    z-index: 6;
    background: var(--raised);
    border-radius: var(--r-panel);
    padding: 8px;
    width: min(340px, 100%);
    animation: rise 0.2s var(--ease);
  }
  .list li {
    display: flex;
    align-items: center;
  }
  .list li button:first-child {
    flex: 1;
    min-width: 0;
    text-align: left;
    padding: 9px 12px;
    border-radius: 12px;
  }
  .list button:hover {
    background: var(--ground);
  }
  .list b,
  .list small {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
  }
  .list small {
    color: var(--muted);
  }
  @media (max-width: 620px) {
    footer:has(.actions > :nth-child(2)) {
      flex-wrap: wrap;
    }
    footer:has(.actions > :nth-child(2)) .actions {
      flex: 1 1 100%;
      flex-wrap: wrap;
      justify-content: flex-end;
    }
    .main {
      min-width: 130px;
      padding: 0 24px;
    }
    .note {
      padding: 26px 24px;
    }
  }
  @media (max-height: 700px) {
    .note ol li {
      padding: 9px 0;
    }
  }
  @media (max-height: 620px) {
    footer {
      padding: 12px 0 16px;
      min-height: 84px;
    }
    .flip {
      max-height: 84px;
    }
    .note {
      padding-block: 18px;
    }
  }
</style>
