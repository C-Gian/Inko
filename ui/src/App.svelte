<script lang="ts">
  import { bridge, call, chooseFiles } from './lib/api'
  import { fail, open, print, store, type View } from './lib/store.svelte'
  import { t } from './lib/i18n.svelte'
  import Icon, { type IconName } from './lib/Icon.svelte'
  import Drop from './lib/Drop.svelte'
  import Dialog from './lib/Dialog.svelte'
  import Printers from './lib/Printers.svelte'
  import PrintView from './PrintView.svelte'
  import ScanView from './ScanView.svelte'
  import SettingsView from './SettingsView.svelte'

  const s = $derived(store.s)
  const device = $derived(store.device)
  const status = $derived(device?.status)

  /** La parola grande in alto: sempre e solo quello che si sa davvero. */
  const word = $derived.by(() => {
    if (!device) return s.devices.length ? { w: t('st.choose'), c: 'yellow' } : s.searching ? { w: t('st.searching'), c: 'cyan' } : { w: t('st.none'), c: 'magenta' }
    // Quello che la stampa in corso chiede a te viene prima dello stato generale.
    const mine = store.view === 'print' ? store.job : undefined
    if (mine?.phase === 'flip') return { w: t('st.turn'), c: 'yellow' }
    if (mine?.phase === 'paused' && status!.kind !== 'attention') return { w: t(`r.${mine.reasons[0] ?? 'other'}`), c: 'yellow' }
    if (status!.kind === 'attention') return { w: t(`r.${status!.reasons[0] ?? 'other'}`), c: 'yellow' }
    return { w: t(`st.${status!.kind}`), c: status!.kind === 'unreachable' ? 'magenta' : 'cyan' }
  })
  const moving = $derived(device ? status!.kind === 'searching' || status!.kind === 'printing' && store.job?.phase !== 'flip' && store.job?.phase !== 'paused' : s.searching && !s.devices.length)
  const line = $derived.by(() => {
    if (!device) return t(s.devices.length ? 'st.sub.choose' : s.searching ? 'st.sub.searching' : 'st.sub.none')
    const notice = status!.notices.find((n) => n !== status!.reasons[0])
    return [device.name, device.location, notice && t(`r.${notice}`).toLowerCase()].filter(Boolean).join(', ')
  })

  const nav = $derived([
    ['print', 'print', t('nav.print')],
    ...(device?.canScan || s.scan.pages.length ? [['scan', 'scan', t('nav.scan')]] : []),
    ['settings', 'settings', t(s.update.phase === 'available' ? 'nav.update' : 'nav.settings')],
  ] as [View, IconName, string][])

  let password = $state('')
  function keys(e: KeyboardEvent) {
    const ctrl = e.ctrlKey || e.metaKey
    const k = e.key.toLowerCase()
    if (ctrl && k === 'o') {
      e.preventDefault()
      chooseFiles(t('empty.p')).then((p) => open(p))
    } else if (ctrl && k === 'p') {
      e.preventDefault()
      if (store.view === 'print' && !store.job && s.doc && device) print()
    } else if (!bridge && (e.key === 'F5' || (ctrl && 'rfgjsu'.includes(k)))) {
      // Sono funzioni del browser, non dell'app.
      e.preventDefault()
    }
  }
  function menu(e: MouseEvent) {
    if (!bridge && !(e.target as Element).closest('input, pre')) e.preventDefault()
  }
  const unlock = (e: SubmitEvent) => {
    e.preventDefault()
    const p = password
    password = ''
    open(store.locked!.paths, p)
  }
  $effect(() => {
    if (!store.locked) password = ''
  })
</script>

<svelte:window onkeydown={keys} oncontextmenu={menu} />

<main>
  <header>
    <div class="who">
      {#if store.view === 'print'}
        <h1 aria-live="polite">{word.w}{' '}<Drop color="var(--{word.c})" falling={moving} /></h1>
      {:else}
        <h1>{t(store.view === 'scan' ? 'nav.scan' : 'nav.settings')}</h1>
      {/if}
      {#if store.view === 'settings'}
        <p class="line">Inko {s.version}</p>
      {:else}
        <button class="line" aria-haspopup="dialog" aria-expanded={store.printersOpen} onclick={() => (store.printersOpen = true)}><span>{line}</span><Icon name="down" /></button>
      {/if}
    </div>
    <nav>
      {#each nav as [v, icon, label] (v)}
        <button class="round" aria-label={label} title={label} aria-current={store.view === v ? 'page' : undefined} onclick={() => (store.view = v)}>
          <Icon name={icon} size={21} />
          {#if v === 'settings' && s.update.phase === 'available'}<i></i>{/if}
        </button>
      {/each}
    </nav>
  </header>

  {#if store.view === 'print'}<PrintView />{:else if store.view === 'scan'}<ScanView />{:else}<SettingsView />{/if}
</main>

{#if store.printersOpen}<Printers />{/if}

{#if store.toast}
  <div class="toast" role="alert">
    <span>{store.toast}</span>
    <button class="round" aria-label={t('j.close')} onclick={() => (store.toast = null)}><Icon name="close" /></button>
  </div>
{/if}

{#if store.locked}
  <Dialog title={t('pw.t')} onclose={() => (store.locked = null)}>
    <form onsubmit={unlock}>
      <label for="pw" class={{ error: store.locked.wrong }} role={store.locked.wrong ? 'alert' : undefined}>{t(store.locked.wrong ? 'pw.wrong' : 'pw.p')}</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input id="pw" type="password" class="field" bind:value={password} autofocus autocomplete="off" />
      <div class="choices">
        <button type="button" class="ghost" onclick={() => (store.locked = null)}>{t('no')}</button>
        <button class="main" disabled={!password}>{t('pw.b')}</button>
      </div>
    </form>
  </Dialog>
{/if}

{#if store.closing}
  <Dialog title={t('c.t')} onclose={() => (store.closing = null)}>
    <p class="mute">{t(store.closing.busy ? 'c.busy' : 'c.scan')}</p>
    <div class="choices">
      <button class="ghost" onclick={() => call('quit').catch(fail)}>{t('c.yes')}</button>
      <button class="main" onclick={() => (store.closing = null)}>{t('c.no')}</button>
    </div>
  </Dialog>
{/if}

<style>
  main {
    height: 100%;
    display: flex;
    flex-direction: column;
    padding: 26px var(--edge) 0;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
    margin-bottom: 22px;
    flex: none;
  }
  .who {
    min-width: 0;
  }
  h1 {
    font-size: clamp(32px, 5.2vw, 45px);
    font-weight: 600;
    letter-spacing: -0.035em;
    line-height: 1.08;
  }
  h1 :global(span) {
    margin-left: 0.18em;
    vertical-align: -0.02em;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: 100%;
    color: var(--muted);
    min-height: 34px;
    margin-top: 2px;
    text-align: left;
    border-radius: 8px;
  }
  .line span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .line :global(svg) {
    flex: none;
  }
  button.line:hover {
    color: var(--text);
  }
  nav {
    display: flex;
    gap: 4px;
    flex: none;
  }
  nav button {
    color: var(--muted);
    position: relative;
  }
  nav button:hover {
    color: var(--text);
  }
  nav [aria-current] {
    background: var(--raised);
    color: var(--text);
  }
  nav i {
    position: absolute;
    right: 6px;
    top: 7px;
    width: 9px;
    height: 9px;
    border-radius: 6% 50% 50% 50%;
    rotate: 45deg;
    background: var(--cyan);
  }
  .toast {
    position: fixed;
    z-index: 30;
    left: 50%;
    bottom: 112px;
    translate: -50% 0;
    width: max-content;
    max-width: min(560px, calc(100vw - 2 * var(--edge)));
    display: flex;
    align-items: center;
    gap: 10px;
    background: var(--text);
    color: var(--ground);
    font-weight: 500;
    border-radius: 24px;
    padding: 4px 4px 4px 22px;
    animation: toast 0.24s var(--ease);
  }
  .toast span {
    padding: 8px 0;
  }
  .toast .round:hover {
    background: color-mix(in oklab, var(--text), var(--ground) 14%);
  }
  @keyframes toast {
    from {
      transform: translateY(14px);
      opacity: 0;
    }
  }
  form label {
    display: block;
    color: var(--muted);
    margin-bottom: 14px;
  }
  .error {
    color: var(--magenta);
  }
  .choices {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    align-items: center;
    gap: 10px;
    margin-top: 22px;
  }
  @media (max-width: 620px) {
    header {
      gap: 6px;
    }
    nav {
      gap: 0;
    }
    h1 {
      font-size: clamp(26px, 6.2vw, 32px);
    }
    .toast {
      bottom: auto;
      top: 14px;
    }
  }
  @media (max-height: 620px) {
    main {
      padding-top: 16px;
    }
    header {
      margin-bottom: 12px;
    }
  }
</style>
