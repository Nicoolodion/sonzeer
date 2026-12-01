<script lang="ts">
  import { goto } from '$app/navigation';
  import { onMount } from 'svelte';
  onMount(() => {
    void goto('/settings/appearance', { replaceState: true });
  });
</script>

<p class="loading">Opening settings…</p>

<style>
  .loading {
    padding: 40px;
    color: var(--text-faint);
  }
</style>
