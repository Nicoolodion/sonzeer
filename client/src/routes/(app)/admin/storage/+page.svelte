<script lang="ts">
  import { onMount } from 'svelte';
  import { toast } from 'svelte-sonner';
  import { admin } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { formatBytes } from '$lib/audio/format';
  import Button from '$lib/components/primitives/Button.svelte';

  interface ScopeStat {
    scope: string;
    files: number;
    bytes: number;
  }

  interface StorageInfo {
    root?: string;
    free_gb?: number;
    minimum_free_gb?: number;
    by_scope?: ScopeStat[];
    covers?: { count?: number };
  }

  let storage = $state<StorageInfo>({});
  let busy = $state<string | null>(null);

  const scopes = $derived(storage.by_scope ?? []);
  const usedBytes = $derived(scopes.reduce((sum, scope) => sum + (scope.bytes ?? 0), 0));
  const totalFiles = $derived(scopes.reduce((sum, scope) => sum + (scope.files ?? 0), 0));

  onMount(() => {
    void load();
  });

  async function load() {
    try {
      storage = (await admin.storage()) as StorageInfo;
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
    <div class="card">
      <p class="label">Free space</p>
      <p class="value">
        {storage.free_gb != null ? `${storage.free_gb.toFixed(1)} GB` : '—'}
      </p>
    </div>
    <div class="card">
      <p class="label">Audio used</p>
      <p class="value">{usedBytes > 0 ? formatBytes(usedBytes) : '—'}</p>
    </div>
    <div class="card">
      <p class="label">Audio files</p>
      <p class="value">{totalFiles}</p>
    </div>
    <div class="card">
      <p class="label">Cover art</p>
      <p class="value">{storage.covers?.count ?? 0}</p>
    </div>
  </div>

  {#if storage.root}
    <p class="hint mono">Root: {storage.root}</p>
  {/if}

  {#if scopes.length > 0}
    <div class="table">
      <div class="thead">
        <span>Scope</span><span>Files</span><span>Size</span>
      </div>
      {#each scopes as scope (scope.scope)}
        <div class="tr">
          <span>{scope.scope}</span>
          <span>{scope.files}</span>
          <span>{formatBytes(scope.bytes ?? 0)}</span>
        </div>
      {/each}
    </div>
  {/if}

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
  .mono {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    overflow-wrap: anywhere;
  }
  .table {
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    overflow: hidden;
  }
  .thead,
  .tr {
    display: grid;
    grid-template-columns: 1fr 100px 140px;
    gap: 10px;
    padding: 9px 12px;
  }
  .thead {
    background: var(--surface-2);
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.12em;
    color: var(--text-faint);
  }
  .tr {
    border-top: 1px solid var(--border);
    font-size: 12.5px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
