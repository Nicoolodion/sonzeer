<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    variant = 'primary',
    size = 'md',
    type = 'button',
    disabled = false,
    title = '',
    onclick,
    children
  }: {
    variant?: 'primary' | 'ghost' | 'subtle' | 'danger' | 'accent-soft';
    size?: 'sm' | 'md' | 'lg' | 'icon';
    type?: 'button' | 'submit' | 'reset';
    disabled?: boolean;
    title?: string;
    onclick?: (event: MouseEvent) => void;
    children: Snippet;
  } = $props();
</script>

<button
  {type}
  class="btn {variant} {size}"
  {disabled}
  {title}
  aria-label={title || undefined}
  {onclick}
>
  {@render children()}
</button>

<style>
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    border-radius: 999px;
    border: 1px solid transparent;
    font: inherit;
    font-weight: 550;
    cursor: pointer;
    transition:
      background var(--motion-fast) var(--ease-out-soft),
      color var(--motion-fast) var(--ease-out-soft),
      border-color var(--motion-fast) var(--ease-out-soft),
      transform var(--motion-fast) var(--ease-out-soft);
    white-space: nowrap;
  }
  .btn:active:not(:disabled) {
    transform: translateY(1px);
  }
  .btn:disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }
  .sm {
    padding: 6px 12px;
    font-size: 12px;
  }
  .md {
    padding: 9px 18px;
    font-size: 13px;
  }
  .lg {
    padding: 12px 24px;
    font-size: 14px;
  }
  .icon {
    width: 34px;
    height: 34px;
    padding: 0;
    border-radius: 50%;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-contrast);
  }
  .primary:hover:not(:disabled) {
    background: var(--accent-strong);
  }
  .ghost {
    background: transparent;
    color: var(--text-muted);
    border-color: var(--border);
  }
  .ghost:hover:not(:disabled) {
    color: var(--text);
    border-color: var(--border-strong);
  }
  .subtle {
    background: var(--surface-2);
    color: var(--text);
  }
  .subtle:hover:not(:disabled) {
    background: var(--surface-3);
  }
  .danger {
    background: color-mix(in oklab, var(--danger) 18%, var(--surface-2));
    color: var(--danger);
  }
  .accent-soft {
    background: var(--accent-soft);
    color: var(--accent);
  }
</style>
