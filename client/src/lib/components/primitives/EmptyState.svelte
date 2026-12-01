<script lang="ts">
  import type { Snippet } from 'svelte';
  let {
    title,
    detail = '',
    children
  }: { title: string; detail?: string; children?: Snippet } = $props();
</script>

<div class="empty">
  <p class="title">{title}</p>
  {#if detail}<p class="detail">{detail}</p>{/if}
  {#if children}<div class="actions">{@render children()}</div>{/if}
</div>

<style>
  .empty {
    display: grid;
    gap: 8px;
    justify-items: center;
    text-align: center;
    padding: 48px 24px;
    color: var(--text-muted);
    border: 1px dashed var(--border);
    border-radius: var(--radius-lg);
  }
  .title {
    margin: 0;
    color: var(--text);
    font-family: var(--font-serif);
    font-size: 22px;
  }
  .detail {
    margin: 0;
    max-width: 46ch;
    font-size: 13px;
  }
  .actions {
    margin-top: 8px;
  }
</style>
