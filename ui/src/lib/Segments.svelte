<script lang="ts" generics="T extends string | boolean">
  let { label, value, items, onpick, hideLabel = false }: {
    label: string
    value: T
    items: { value: T; label: string }[]
    onpick: (v: T) => void
    hideLabel?: boolean
  } = $props()
  const id = $props.id()
  const at = $derived(Math.max(0, items.findIndex((i) => i.value === value)))
</script>

<fieldset>
  <legend class={{ hidden: hideLabel }}>{label}</legend>
  <div class="track" style:--n={items.length} style:--at={at}>
    <span class="thumb"></span>
    {#each items as i (i.value)}
      <label class={{ on: i.value === value }}>
        <input type="radio" name={id} checked={i.value === value} onchange={() => onpick(i.value)} />
        {i.label}
      </label>
    {/each}
  </div>
</fieldset>

<style>
  fieldset {
    border: 0;
    margin: 0;
    padding: 0;
    min-width: 0;
  }
  legend {
    padding: 0;
    margin-bottom: 7px;
    font-size: 13.5px;
    color: var(--muted);
  }
  .hidden {
    position: absolute;
    clip-path: inset(50%);
    width: 1px;
    height: 1px;
    overflow: hidden;
  }
  .track {
    position: relative;
    display: grid;
    grid-template-columns: repeat(var(--n), 1fr);
    background: var(--track, var(--ground));
    border-radius: 22px;
    height: 44px;
  }
  .thumb {
    position: absolute;
    inset: 3px;
    width: calc((100% - 6px) / var(--n));
    translate: calc(100% * var(--at)) 0;
    background: var(--text);
    border-radius: 19px;
    transition: translate 0.24s var(--ease);
  }
  label {
    position: relative;
    display: grid;
    place-items: center;
    padding: 0 8px;
    font-size: 14.5px;
    font-weight: 500;
    text-align: center;
    line-height: 1.1;
    border-radius: 22px;
    cursor: pointer;
    transition: color 0.2s;
  }
  .on {
    color: var(--ground);
    font-weight: 600;
  }
  input {
    position: absolute;
    inset: 0;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }
  label:has(:focus-visible) {
    outline: 2.5px solid var(--cyan);
    outline-offset: 2px;
  }
</style>
