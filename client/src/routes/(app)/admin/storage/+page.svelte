<script lang="ts">
  import { onMount } from 'svelte';
  import { toast } from 'svelte-sonner';
  import { admin } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { formatBytes } from '$lib/audio/format';
  import Button from '$lib/components/primitives/Button.svelte';

  let storage = $state<Record<string, unknown>>({});
  let busy = $state<string | null>(null);

  onMount(() => {
    void load();
  });

  async function load() {
    try {
      storage = await admin.storage();
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function run(name: string, fn: () => Promise<unknown>) {
    busy = name;
    try {
      await fn();
      toast.success(`${name} queued`);
      await load();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      busy = null;
    }
  }
</script>

<div class="page">
  <h1 class="editorial">Storage and maintenance</h1>
  <div class="cards">
    {#each Object.entries(storage) as [key, value] (key)}
      <div class="card">
        <p class="label">{key.replaceAll('_', ' ')}</p>
        <p class="value">
          {typeof value === 'number' && key.includes('bytes') ? formatBytes(value) : String(value)}
        </p>
      </div>
    {/each}
  </div>

  <div class="group">
    <h2>Maintenance</h2>
    <p class="hint">
      Library scanning reads the managed storage directory; it never deletes files.
    </p>
    <div class="row">
      <Button
        variant="ghost"
        disabled={busy === 'scan'}
        onclick={() => run('scan', admin.scanLibrary)}>Scan library</Button
      >
      <Button
        variant="ghost"
        disabled={busy === 'recheck'}
        onclick={() => run('recheck', admin.recheckLossless)}>Recheck lossless</Button
      >
      <Button
        variant="danger"
        disabled={busy === 'previews'}
        onclick={() => run('previews', admin.cleanupPreviews)}>Cleanup previews</Button
      >
    </div>
  </div>
</div>

<style>
  .page {
    display: grid;
    gap: 16px;
  }
  h1 {
    margin: 0;
    font-size: 30px;
  }
  h2 {
    margin: 0 0 6px;
    font-family: var(--font-serif);
    font-weight: 400;
    font-size: 22px;
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
    gap: 12px;
  }
  .card {
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 14px 16px;
    background: var(--surface-1);
  }
  .label {
    margin: 0;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.14em;
    color: var(--text-faint);
  }
  .value {
    margin: 6px 0 0;
    font-size: 22px;
    font-family: var(--font-serif);
  }
  .group {
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 16px;
    background: var(--surface-1);
    display: grid;
    gap: 10px;
  }
  .hint {
    margin: 0;
    color: var(--text-faint);
    font-size: 12px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
