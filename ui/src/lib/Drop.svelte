<script lang="ts">
  /** La goccia dice lo stato con il colore; quando cerca o stampa, cade. */
  let { color, size = 26, falling = false }: { color: string; size?: number; falling?: boolean } = $props()
</script>

<span class={{ falling }} style:width="{size}px" style:height="{size}px" style:color>
  <svg aria-hidden="true" width={size} height={size} viewBox="0 0 24 24">
    <path d="M12 1.5C12 1.5 4 11 4 15.6A8 8 0 0 0 20 15.6C20 11 12 1.5 12 1.5Z" fill="currentColor" />
  </svg>
</span>

<style>
  span {
    display: inline-block;
    flex: none;
    transition: color 0.4s;
  }
  svg {
    display: block;
    transform-origin: 50% 0;
  }
  .falling svg {
    animation: fall 1.6s infinite;
  }
  @keyframes fall {
    0% {
      transform: scale(0.2);
      opacity: 0;
    }
    45% {
      transform: scale(1);
      opacity: 1;
      animation-timing-function: cubic-bezier(0.6, 0, 1, 0.6);
    }
    60% {
      transform: scale(1);
      opacity: 1;
      animation-timing-function: cubic-bezier(0.6, 0, 1, 0.6);
    }
    85%,
    100% {
      transform: translateY(60%) scale(0.9, 1.1);
      opacity: 0;
    }
  }
</style>
