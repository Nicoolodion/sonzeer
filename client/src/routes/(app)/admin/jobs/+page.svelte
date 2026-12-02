<script lang="ts">
  import { onMount } from 'svelte';
  import { toast } from 'svelte-sonner';
  import { admin } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import type { Job } from '$lib/api/types';
  import { relativeTime } from '$lib/audio/format';
  import Button from '$lib/components/primitives/Button.svelte';

  let jobs = $state<Job[]>([]);
  let status = $state('');
  let kind = $state('');
  let loading = $state(true);

  onMount(() => {
    void load();
  });

  async function load() {
    loading = true;
    try {
      const response = await admin.jobs({
        status: status || undefined,
        kind: kind || undefined,
        limit: 100
      });
      jobs = response.items;
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      loading = false;
    }
  }
</script>

<div class="page">
  <header>
    <h1 class="editorial">Jobs</h1>
    <div class="row">
      <select bind:value={status} onchange={load}>
        <option value="">All states</option>
        <option value="queued">queued</option>
        <option value="running">running</option>
        <option value="succeeded">succeeded</option>
        <option value="failed">failed</option>
        <option value="cancelled">cancelled</option>
      </select>
      <select bind:value={kind} onchange={load}>
        <option value="">All kinds</option>
        <option value="fetch_audio">fetch_audio</option>
        <option value="fetch_preview">fetch_preview</option>
        <option value="promote_preview">promote_preview</option>
        <option value="import_spotify_playlist">import_spotify_playlist</option>
        <option value="sync_spotify_playlist">sync_spotify_playlist</option>
      </select>
      <Button variant="ghost" onclick={load}>Refresh</Button>
    </div>
  </header>

  {#if loading}
    <p class="hint">Loading…</p>
  {:else}
    <div class="table">
      <div class="thead">
        <span>Kind</span><span>State</span><span>Phase</span><span>Message</span><span>Age</span>
      </div>
      {#each jobs as job (job.id)}
        <div class="tr">
          <span class="mono">{job.kind}</span>
          <span class="state {job.status}">{job.status}</span>
          <span
            >{job.phase ??
              (job.attempts != null ? `${job.attempts}/${job.max_attempts ?? '?'}` : '—')}</span
          >
          <span class="msg">{job.message ?? job.error ?? job.last_error ?? ''}</span>
          <span class="hint">{relativeTime(job.created_at)}</span>
        </div>
      {:else}
        <p class="hint pad">No jobs.</p>
      {/each}
    </div>
  {/if}
</div>

<style>
  .page {
    display: grid;
    gap: 14px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  h1 {
    margin: 0;
    font-size: 30px;
  }
  .row {
    display: flex;
    gap: 8px;
  }
  select {
    padding: 7px 10px;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text);
    font: inherit;
    font-size: 12px;
  }
  .table {
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    overflow: hidden;
  }
  .thead,
  .tr {
    display: grid;
    grid-template-columns: 160px 90px 110px minmax(0, 1fr) 90px;
    gap: 10px;
    padding: 9px 12px;
    align-items: center;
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
    font-size: 12px;
  }
  .mono {
    font-family: ui-monospace, monospace;
    font-size: 11px;
  }
  .msg {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-muted);
  }
  .state {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }
  .state.failed {
    color: var(--danger);
  }
  .state.succeeded {
    color: var(--success);
  }
  .state.running {
    color: var(--accent);
  }
  .hint {
    color: var(--text-faint);
    font-size: 11.5px;
  }
  .pad {
    padding: 16px;
  }
</style>
