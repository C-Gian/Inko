<script lang="ts">
  import { call, type Code } from './api'
  import { t } from './i18n.svelte'
  let { onadded, dark = false }: { onadded: () => void; dark?: boolean } = $props()
  let address = $state('')
  let busy = $state(false)
  let error = $state('')
  const id = $props.id()

  async function add(e: SubmitEvent) {
    e.preventDefault()
    if (busy || !address.trim()) return
    busy = true
    error = ''
    try {
      await call('add', { address: address.trim() })
      onadded()
    } catch (e) {
      error = t(`err.${(e as Code).code}`)
    }
    busy = false
  }
</script>

<form onsubmit={add} class={{ onpaper: dark }}>
  <label for={id}>{t('p.add')}</label>
  <div>
    <!-- svelte-ignore a11y_autofocus -->
    <input {id} class="field" bind:value={address} placeholder={t('p.add.ph')} autofocus autocomplete="off" spellcheck="false" aria-describedby="{id}-help" aria-invalid={!!error} />
    <button class={dark ? 'dark' : 'ghost'} disabled={busy || !address.trim()}>{busy ? t('p.searching') : t('p.add.b')}</button>
  </div>
  <p id="{id}-help" class={{ error }} role={error ? 'alert' : undefined}>{error || t('p.add.p')}</p>
</form>

<style>
  form {
    text-align: left;
  }
  label {
    font-weight: 600;
    display: block;
    margin-bottom: 8px;
  }
  div {
    display: flex;
    gap: 8px;
  }
  p {
    font-size: 13.5px;
    color: var(--muted);
    margin-top: 8px;
  }
  .error {
    color: var(--magenta);
  }
  .onpaper p {
    color: var(--ink-muted);
  }
  .onpaper .error {
    color: var(--paper-magenta);
  }
  .onpaper .field {
    background: #fff;
    color: var(--ink);
    border-color: #8a94a3;
  }
  .onpaper .field::placeholder {
    color: #5c6675;
  }
</style>
