<script lang="ts">
  import { call, type Device } from './api'
  import { store } from './store.svelte'
  import { t } from './i18n.svelte'
  import Icon from './Icon.svelte'
  import AddByAddress from './AddByAddress.svelte'

  let adding = $state(false)
  const close = () => (store.printersOpen = false)
  const supplies = $derived(store.device?.status.supplies ?? [])

  function describe(d: Device) {
    if (!d.printable) return t('p.cannot')
    const where = d.location || (d.network ? t('p.net') : t('p.usb'))
    const k = d.status.kind
    const state = k === 'attention' ? t(`r.${d.status.reasons[0] ?? 'other'}`) : t(`st.${k}`)
    return `${where}, ${state.toLowerCase()}`
  }
  function pick(d: Device) {
    if (!d.printable && !d.canScan) return
    call('select', { id: d.id })
    close()
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && close()} />
<button class="veil" aria-label={t('j.close')} tabindex="-1" onclick={close}></button>
<div class="panel" role="dialog" aria-label={t('p.t')}>
  <ul>
    {#each store.s.devices as d (d.id)}
      <li>
        <button class="pick" aria-pressed={d.id === store.s.selected} disabled={!d.printable && !d.canScan} onclick={() => pick(d)}>
          <span class="mark">{#if d.id === store.s.selected}<Icon name="check" />{/if}</span>
          <span class="text"><b>{d.name}</b><small>{describe(d)}</small></span>
        </button>
        {#if d.manual || d.status.kind === 'unreachable'}
          <button class="round" aria-label={t('p.forget', { n: d.name })} title={t('p.forget', { n: d.name })} onclick={() => call('forget', { id: d.id })}><Icon name="trash" /></button>
        {/if}
      </li>
    {:else}
      <li class="none">{store.s.searching ? t('st.sub.searching') : t('w.none')}</li>
    {/each}
  </ul>

  {#if store.device}
    <section>
      <h3>{t('p.ink')}</h3>
      {#each supplies as s (s.name)}
        <div class="ink">
          <span>{s.name}</span>
          {#if s.level !== null}
            <span class="bar"><i style:width="{Math.max(3, s.level)}%" style:background={/^#[0-9a-f]{6}/i.test(s.color) && !/^#0{6}/.test(s.color) ? s.color.slice(0, 7) : 'var(--text)'}></i></span>
            <b>{s.level}%</b>
          {:else}
            <span class="bar unknown"></span>
            <b>{s.low ? t('p.low') : t('p.ink.unknown')}</b>
          {/if}
        </div>
      {:else}
        <p class="mute">{t('p.ink.none')}</p>
      {/each}
    </section>
  {/if}

  <footer>
    {#if adding}
      <AddByAddress onadded={close} />
    {:else}
      <button class="ghost" disabled={store.s.searching} onclick={() => call('retry')}>{store.s.searching ? t('p.searching') : t('p.search')}</button>
      <button class="ghost" onclick={() => (adding = true)}>{t('p.add')}</button>
    {/if}
  </footer>
</div>

<style>
  .veil {
    position: fixed;
    inset: 0;
    z-index: 20;
    background: var(--shade);
    animation: fade 0.18s;
    cursor: default;
  }
  .panel {
    position: fixed;
    z-index: 21;
    top: 116px;
    left: calc(var(--edge) - 12px);
    width: min(430px, calc(100vw - 2 * var(--edge) + 24px));
    max-height: calc(100vh - 136px);
    overflow: auto;
    background: var(--raised);
    border-radius: var(--r-panel);
    transform-origin: 60px 0;
    animation: open 0.2s var(--ease);
  }
  @keyframes open {
    from {
      transform: scale(0.96) translateY(-8px);
      opacity: 0;
    }
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
  ul {
    padding: 8px;
  }
  li {
    display: flex;
    align-items: center;
  }
  .none {
    padding: 14px;
    color: var(--muted);
  }
  .pick {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 10px;
    align-items: center;
    text-align: left;
    padding: 10px 12px 10px 10px;
    border-radius: 14px;
  }
  .pick:hover:not(:disabled) {
    background: var(--ground);
  }
  .pick:focus-visible {
    outline-offset: -3px;
  }
  .pick:disabled {
    color: var(--muted);
  }
  .round:hover {
    background: var(--ground);
  }
  .mark {
    width: 20px;
    color: var(--cyan);
    display: grid;
  }
  .text {
    min-width: 0;
  }
  b {
    font-weight: 600;
  }
  .text b,
  small {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  small {
    font-size: 13.5px;
    color: var(--muted);
  }
  section {
    margin: 0 20px;
    padding: 16px 0;
    border-top: 1px solid var(--line);
  }
  h3 {
    font-size: 15px;
    font-weight: 600;
    margin-bottom: 6px;
  }
  .ink {
    display: grid;
    grid-template-columns: minmax(70px, 1fr) 1.3fr auto;
    gap: 14px;
    align-items: center;
    font-size: 14px;
    padding: 4px 0;
  }
  .ink b {
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    text-align: right;
    min-width: 40px;
  }
  .bar {
    height: 8px;
    border-radius: 4px;
    background: var(--slot);
    overflow: hidden;
  }
  .bar i {
    display: block;
    height: 100%;
    border-radius: 4px;
  }
  .bar.unknown {
    background: none;
    border: 1px dashed var(--line);
  }
  footer {
    margin: 0 20px;
    padding: 16px 0 20px;
    border-top: 1px solid var(--line);
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  footer :global(form) {
    flex: 1;
  }
</style>
