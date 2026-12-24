<script lang="ts">
  import type { Snippet } from 'svelte'
  let { title, onclose, children }: { title: string; onclose: () => void; children: Snippet } = $props()
  const id = $props.id()
</script>

<dialog
  {@attach (d: HTMLDialogElement) => d.showModal()}
  aria-labelledby={id}
  oncancel={(e) => {
    e.preventDefault()
    onclose()
  }}
>
  <h2 {id}>{title}</h2>
  {@render children()}
</dialog>

<style>
  dialog {
    border: 0;
    margin: auto;
    background: var(--raised);
    color: var(--text);
    border-radius: var(--r-panel);
    padding: 28px;
    width: min(420px, calc(100vw - 36px));
    animation: in 0.2s var(--ease);
  }
  dialog :global(.main:disabled) {
    background: var(--ground);
  }
  dialog::backdrop {
    background: var(--shade);
    animation: fade 0.2s;
  }
  h2 {
    font-size: 24px;
    font-weight: 600;
    letter-spacing: -0.02em;
    margin-bottom: 8px;
  }
  @keyframes in {
    from {
      transform: translateY(12px);
      opacity: 0;
    }
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
</style>
