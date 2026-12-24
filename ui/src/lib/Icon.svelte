<script module lang="ts">
  const PATHS = {
    print: 'M7 9V4h10v5M7 17H4v-7h16v7h-3M7 14h10v6H7z',
    scan: 'M4 8V5h3M20 8V5h-3M4 16v3h3M20 16v3h-3M3 12h18',
    settings: 'M4 7h10M18 7h2M4 17h2M10 17h10M16 4.5v5M8 14.5v5',
    down: 'M8 10l4 4 4-4',
    up: 'M8 14l4-4 4 4',
    left: 'M14 8l-4 4 4 4',
    right: 'M10 8l4 4-4 4',
    minus: 'M8 12h8',
    plus: 'M8 12h8M12 8v8',
    close: 'M7.5 7.5l9 9M16.5 7.5l-9 9',
    rotate: 'M18.5 9.5A7 7 0 1 0 19 13M19 5v5h-5',
    trash: 'M5 7h14M10 7V4.5h4V7M7 7l.8 12.5h8.4L17 7',
    check: 'M6 12.5l4 4 8-9',
  }
  export type IconName = keyof typeof PATHS
</script>

<script lang="ts">
  let { name, size = 20 }: { name: IconName; size?: number } = $props()
</script>

<svg aria-hidden="true" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">
  <path d={PATHS[name]} />
</svg>
