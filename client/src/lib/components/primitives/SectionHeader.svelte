<script lang="ts">
  import type { Snippet } from 'svelte';
  let {
    title,
    label = '',
    children
  }: { title: string; label?: string; children?: Snippet } = $props();
</script>

<header class="section">
  <div>
    {#if label}<p class="label">{label}</p>{/if}
    <h2>{title}</h2>
  </div>
  {#if children}<div class="actions">{@render children()}</div>{/if}
</header>

<style>
  .section {
    display: flex;
    align-items: end;
    justify-content: space-between;
    gap: 16px;
    margin: 28px 0 14px;
  }
  .label {
    margin: 0 0 4px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.16em;
    color: var(--text-faint);
  }
  h2 {
    margin: 0;
    font-family: var(--font-serif);
    font-size: clamp(22px, 3vw, 30px);
    font-weight: 400;
    letter-spacing: -0.01em;
  }
  .actions {
    display: flex;
    gap: 8px;
    align-items: center;
  }
</style>
