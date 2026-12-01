<script lang="ts">
  let { size = 18, label = 'Loading' }: { size?: number; label?: string } = $props();
</script>

<span class="spinner" style={`--size:${size}px`} role="status" aria-label={label}></span>

<style>
  .spinner {
    display: inline-block;
    width: var(--size);
    height: var(--size);
    border-radius: 50%;
    border: 2px solid var(--border-strong);
    border-top-color: var(--accent);
    animation: spin 720ms linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
