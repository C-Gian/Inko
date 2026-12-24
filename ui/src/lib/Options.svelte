<script lang="ts">
  import { clean, parsePages, store } from './store.svelte'
  import { has, mediaLabel, t } from './i18n.svelte'
  import type { Options } from './api'
  import Icon from './Icon.svelte'
  import Segments from './Segments.svelte'

  const o = $derived(store.options)
  /** Le scelte davvero in vigore su questa stampante. */
  const real = $derived(clean(store.options))
  const caps = $derived(store.device?.caps)
  const total = $derived(store.s.doc?.pages.length ?? 1)
  const pagesOk = $derived(parsePages(o.pages, total) !== null)
  const max = 99
  let more = $state(false)
  const id = $props.id()

  const set = <K extends keyof Options>(k: K, v: Options[K]) => (store.options[k] = v)
  const copies = (n: number) => set('copies', Math.min(max, Math.max(1, Math.round(n) || 1)))

  /** 3 bozza, 4 normale, 5 alta. */
  const qualities = $derived(
    (
      [
        [3, 'draft'],
        [4, 'normal'],
        [5, 'high'],
      ] as const
    )
      .filter(([n]) => !caps?.qualities.length || caps.qualities.includes(n))
      .map(([, v]) => ({ value: v, label: t(`o.${v}`) })),
  )
  const types = $derived((caps?.media_types ?? []).filter((k) => has(`mt.${k}`)))
  const sides = $derived([
    { value: 'one' as const, label: t('o.one') },
    ...(caps?.duplex ? [{ value: 'auto' as const, label: t('o.duplex') }] : []),
    ...(caps?.duplex ? [] : [{ value: 'manual' as const, label: t('o.manual') }]),
  ])

</script>

<div class="panel" role="group" aria-label={t('o.title')}>
  {#if !more}
  <div class="row">
    <label for="{id}-copies">{t('o.copies')}</label>
    <div class="step">
      <button class="round line" aria-label={t('o.less')} disabled={o.copies <= 1} onclick={() => copies(o.copies - 1)}><Icon name="minus" /></button>
      <input id="{id}-copies" inputmode="numeric" value={o.copies} onchange={(e) => { copies(+e.currentTarget.value); e.currentTarget.value = String(store.options.copies) }} />
      <button class="round line" aria-label={t('o.more')} disabled={o.copies >= max} onclick={() => copies(o.copies + 1)}><Icon name="plus" /></button>
    </div>
  </div>
  {#if caps?.color}
    <Segments label={t('o.color')} value={real.color} onpick={(v) => set('color', v)} items={[{ value: true, label: t('o.colour') }, { value: false, label: t('o.bw') }]} />
  {/if}
  {#if qualities.length > 1}
    <Segments label={t('o.quality')} value={o.quality} onpick={(v) => set('quality', v)} items={qualities} />
  {/if}
  <Segments label={t('o.fit')} value={o.fit} onpick={(v) => set('fit', v)} items={[{ value: 'fit', label: t('o.fitted') }, { value: 'fill', label: t('o.fill') }, { value: 'actual', label: t('o.actual') }]} />

    <button class="more" onclick={() => (more = true)}>{t('o.rest')}<Icon name="right" /></button>
  {:else}
    <!-- svelte-ignore a11y_autofocus -->
    <button class="more back" autofocus onclick={() => (more = false)}><Icon name="left" />{t('o.rest')}</button>
      <div class="pair">
        <label>
          {t('o.media')}
          <select class="field" value={real.media} onchange={(e) => set('media', e.currentTarget.value)}>
            {#each caps?.media ?? [] as m (m.key)}<option value={m.key}>{mediaLabel(m.label)}</option>{/each}
          </select>
        </label>
        {#if types.length > 1}
          <label>
            {t('o.type')}
            <select class="field" value={real.mediaType} onchange={(e) => set('mediaType', e.currentTarget.value)}>
              {#each types as k (k)}<option value={k}>{t(`mt.${k}`)}</option>{/each}
            </select>
          </label>
        {/if}
      </div>
      {#if store.media?.borderless}
        <label class="check"><input type="checkbox" checked={o.borderless} onchange={(e) => set('borderless', e.currentTarget.checked)} /><span></span>{t('o.borderless')}</label>
      {/if}
      {#if total > 1}
        <label>
          {t('o.pages')}
          <input class="field" bind:value={store.options.pages} placeholder={t('o.pages.ph')} autocomplete="off" aria-invalid={!pagesOk} />
          {#if !pagesOk}<small role="alert">{t('o.pages.bad', { n: total })}</small>{/if}
        </label>
        <Segments label={t('o.sides')} value={real.sides} onpick={(v) => set('sides', v)} items={sides} />
        {#if real.sides === 'manual'}
          <div class="turn">
            <p>{t('o.back')}</p>
            <label class="check"><input type="checkbox" checked={o.backReverse} onchange={(e) => set('backReverse', e.currentTarget.checked)} /><span></span>{t('o.reverse')}</label>
            <label class="check"><input type="checkbox" checked={o.backRotate} onchange={(e) => set('backRotate', e.currentTarget.checked)} /><span></span>{t('o.rotate')}</label>
          </div>
        {/if}
      {/if}
      <Segments label={t('o.orient')} value={o.orient} onpick={(v) => set('orient', v)} items={[{ value: 'auto', label: t('o.auto') }, { value: 'portrait', label: t('o.portrait') }, { value: 'landscape', label: t('o.landscape') }]} />
  {/if}
</div>

<style>
  .panel {
    background: var(--raised);
    border-radius: var(--r-panel);
    padding: 22px;
    display: flex;
    flex-direction: column;
    gap: 15px;
    overflow: auto;
    max-height: 100%;
  }
  .panel > :global(*) {
    flex: none;
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .step {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .step input {
    width: 48px;
    height: 44px;
    border: 0;
    border-radius: 10px;
    background: none;
    text-align: center;
    font-size: 20px;
    font-weight: 600;
  }
  .step .round:hover:not(:disabled) {
    background: var(--ground);
  }
  .more {
    border-top: 1px solid var(--line);
    margin-bottom: -8px;
    padding: 14px 0 6px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-weight: 500;
  }
  .more.back {
    border: 0;
    margin: -8px 0 -6px -6px;
    padding: 6px 0;
    justify-content: flex-start;
    gap: 8px;
    font-size: 17px;
    font-weight: 600;
  }
  .pair {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
    gap: 12px;
  }
  .panel > label:not(.check),
  .pair label {
    font-size: 13.5px;
    color: var(--muted);
    min-width: 0;
  }
  .field {
    display: block;
    margin-top: 7px;
    font-size: 15px;
  }
  select.field {
    appearance: none;
    text-overflow: ellipsis;
    padding-right: 34px;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='%238a94a3' stroke-width='1.75' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M8 10l4 4 4-4'/%3E%3C/svg%3E");
    background-repeat: no-repeat;
    background-size: 20px;
    background-position: right 10px center;
  }
  small {
    display: block;
    margin-top: 6px;
    color: var(--magenta);
    font-size: 13.5px;
  }
  .turn p {
    font-size: 13.5px;
    color: var(--muted);
  }
  .check {
    display: flex;
    align-items: center;
    gap: 11px;
    min-height: 40px;
    cursor: pointer;
    position: relative;
    width: fit-content;
  }
  .check input {
    position: absolute;
    opacity: 0;
    width: 22px;
    height: 22px;
    margin: 0;
  }
  .check span {
    width: 22px;
    height: 22px;
    border-radius: 7px;
    border: 1.5px solid var(--muted);
    display: grid;
    place-items: center;
    flex: none;
  }
  .check input:checked + span {
    background: var(--text);
    border-color: var(--text);
  }
  .check input:checked + span::after {
    content: '';
    width: 10px;
    height: 5px;
    border: solid var(--ground);
    border-width: 0 0 2.5px 2.5px;
    rotate: -45deg;
    translate: 0 -1.5px;
  }
  .check input:focus-visible + span {
    outline: 2.5px solid var(--cyan);
    outline-offset: 3px;
  }
</style>
