<script lang="ts">
  import { call, type Code } from './lib/api'
  import { save, store } from './lib/store.svelte'
  import { language, t } from './lib/i18n.svelte'
  import Segments from './lib/Segments.svelte'
  import Icon from './lib/Icon.svelte'

  const up = $derived(store.s.update)
  const theme = $derived(store.s.settings.theme ?? 'dark')
  const device = $derived(store.device)
  const percent = $derived(up.info ? Math.round((up.received / up.info.size) * 100) : 0)
  const notes = $derived((up.info?.notes ?? '').split('\n').map((l) => l.replace(/^\s*[-*]\s*/, '').trim()).filter(Boolean))
  const busy = $derived(store.active.length > 0 || store.s.scan.busy)

  let report = $state<string | null>(null)
  let diag = $state(false)
  let copied = $state(false)
  async function diagnose() {
    diag = true
    report = null
    report = await call<string>('report')
  }
  async function copy() {
    try {
      await navigator.clipboard.writeText(report!)
    } catch {
      const a = document.createElement('textarea')
      a.value = report!
      document.body.append(a)
      a.select()
      document.execCommand('copy')
      a.remove()
    }
    copied = true
    setTimeout(() => (copied = false), 2500)
  }
  function setTheme(v: 'dark' | 'light') {
    document.documentElement.dataset.theme = v
    save({ theme: v })
    call('theme', { light: v === 'light' }).catch(() => {})
  }
</script>

{#if diag}
  <div class="diag">
    <header>
      <button class="round line" aria-label={t('d.back')} onclick={() => (diag = false)}><Icon name="left" /></button>
      <div><h2>{t('d.t')}</h2><p class="mute">{t('d.p')}</p></div>
      <button class="main" disabled={!report} onclick={copy}>{copied ? t('d.copied') : t('d.copy')}</button>
    </header>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <pre tabindex="0">{report ?? t('d.wait')}</pre>
  </div>
{:else}
  <div class="view">
    <ul>
      <li>
        <b>{t('set.theme')}</b>
        <div class="pick"><Segments hideLabel label={t('set.theme')} value={theme} onpick={setTheme} items={[{ value: 'dark', label: t('set.dark') }, { value: 'light', label: t('set.light') }]} /></div>
      </li>
      <li>
        <b>{t('set.lang')}</b>
        <div class="pick"><Segments hideLabel label={t('set.lang')} value={language()} onpick={(v) => save({ lang: v })} items={[{ value: 'it', label: 'Italiano' }, { value: 'en', label: 'English' }]} /></div>
      </li>
      <li>
        <div><b>{t('set.printers')}</b><p>{device ? [device.name, device.location].filter(Boolean).join(', ') : t('st.none')}</p></div>
        <button class="ghost" onclick={() => (store.printersOpen = true)}>{t('set.manage')}</button>
      </li>
      <li>
        <div><b>{t('set.diag')}</b><p>{t('set.diag.p')}</p></div>
        <button class="ghost" onclick={diagnose}>{t('set.open')}</button>
      </li>
    </ul>

    <section aria-live="polite">
      <p>{t('up.t')}</p>
      {#if up.info && up.phase !== 'none' && up.phase !== 'checking'}
        <h2>{t('up.new', { v: up.info.version })}</h2>
        {#if notes.length}<ul class="notes">{#each notes as n, i (i)}<li>{n}</li>{/each}</ul>{/if}
        {#if up.phase === 'downloading' || up.phase === 'installing'}
          <div class="slot" role="progressbar" aria-valuenow={percent} aria-valuemin="0" aria-valuemax="100"><i style:transform="scaleX({percent / 100})"></i></div>
          <div class="line">
            <span>{up.phase === 'installing' ? t('up.installing') : percent >= 100 && busy ? t('up.busy') : t('up.down', { p: percent })}</span>
            {#if up.phase === 'downloading'}<button class="link" onclick={() => call('update-stop')}>{t('up.stop')}</button>{/if}
          </div>
        {:else}
          <button class="main" disabled={busy} onclick={() => call('update-install').catch(() => {})}>{t('up.install')}</button>
          <p class={{ error: up.phase === 'error' }}>{up.phase === 'error' ? t(`err.${(up.error as Code)?.code ?? 'internal'}`) : busy ? t('up.busy') : t('up.keep')}</p>
        {/if}
      {:else}
        <h2>{t('up.current', { v: store.s.version })}</h2>
        {#if store.s.canUpdate}
          <button class="ghost" disabled={up.phase === 'checking'} onclick={() => call('update-check').catch(() => {})}>{up.phase === 'checking' ? t('up.checking') : t('up.check')}</button>
          {#if up.phase === 'none'}<p>{t('up.none')}</p>{/if}
          {#if up.phase === 'error'}<p class="error">{t(`err.${(up.error as Code)?.code ?? 'internal'}`)}</p>{/if}
        {:else}
          <p>{t('up.off')}</p>
        {/if}
      {/if}
    </section>
  </div>
{/if}

<style>
  .view {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 350px;
    gap: 48px;
    align-items: start;
    padding-bottom: 28px;
  }
  .view > ul > li {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 20px;
    min-height: 82px;
    padding: 14px 0;
    border-top: 1px solid var(--line);
  }
  b {
    font-weight: 600;
    font-size: 16.5px;
  }
  p {
    color: var(--muted);
    font-size: 14px;
  }
  .pick {
    width: 236px;
    flex: none;
    --track: var(--raised);
  }
  section {
    background: var(--raised);
    border-radius: var(--r-panel);
    padding: 26px;
  }
  h2 {
    font-size: 29px;
    font-weight: 600;
    letter-spacing: -0.03em;
    line-height: 1.15;
    margin: 2px 0 18px;
  }
  section .main {
    width: 100%;
  }
  section > button + p {
    margin-top: 12px;
  }
  section .ghost:hover:not(:disabled) {
    background: var(--ground);
  }
  .notes {
    margin: 0 0 22px;
    max-height: 220px;
    overflow: auto;
  }
  .notes li {
    padding: 4px 0 4px 20px;
    position: relative;
  }
  .notes li::before {
    content: '';
    position: absolute;
    left: 2px;
    top: 11px;
    width: 8px;
    height: 8px;
    border-radius: 6% 50% 50% 50%;
    rotate: 45deg;
    background: var(--cyan);
  }
  .error {
    color: var(--magenta);
  }
  .slot {
    height: 10px;
    border-radius: 5px;
    background: var(--slot);
    overflow: hidden;
  }
  .slot i {
    display: block;
    height: 100%;
    background: var(--cyan);
    transform-origin: 0 0;
    transition: transform 0.2s linear;
  }
  .line {
    display: flex;
    justify-content: space-between;
    margin-top: 12px;
  }
  .diag {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 18px;
    padding-bottom: 28px;
  }
  .diag header {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  .diag header div {
    flex: 1;
    min-width: 0;
  }
  .diag h2 {
    font-size: 24px;
    margin: 0 0 2px;
  }
  pre {
    flex: 1;
    min-height: 0;
    margin: 0;
    overflow: auto;
    background: var(--paper);
    color: var(--ink);
    border-radius: 3px;
    padding: 22px 24px;
    font: 13px/1.55 'Cascadia Mono', Consolas, 'DejaVu Sans Mono', monospace;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  @media (max-width: 860px) {
    .view {
      grid-template-columns: minmax(0, 1fr);
      gap: 24px;
    }
    section {
      order: -1;
    }
    .diag header {
      flex-wrap: wrap;
    }
  }
  @media (max-width: 620px) {
    .pick {
      width: 200px;
    }
    .diag .main {
      flex: 1 0 100%;
    }
  }
</style>
