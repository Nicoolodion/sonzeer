<script lang="ts">
  import { onMount } from 'svelte';
  import { toast } from 'svelte-sonner';
  import { admin, spotify } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { relativeTime } from '$lib/audio/format';

  let status = $state<{
    linked: boolean;
    configured: boolean;
    display_name?: string | null;
  } | null>(null);
  let issues = $state<Array<Record<string, unknown>>>([]);
  let loading = $state(true);

  onMount(() => {
    void load();
  });

  async function load() {
    loading = true;
    try {
      status = await spotify.status().catch(() => null);
      const response = await admin.spotifyIssues();
      issues = response.items;
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      loading = false;
    }
  }
</script>

<div class="page">
  <h1 class="editorial">Spotify sync</h1>
  <p class="hint">
    Server: {status?.configured ? 'Spotify credentials configured' : 'Spotify not configured'}
    · Your account: {status?.linked
      ? `linked${status.display_name ? ` as ${status.display_name}` : ''}`
      : 'not linked'}
  </p>

  {#if loading}
    <p class="hint">Loading…</p>
  {:else if issues.length === 0}
    <p class="hint">No sync issues.</p>
  {:else}
    <div class="table">
      <div class="thead"><span>Playlist</span><span>Issue</span><span>When</span></div>
      {#each issues as issue (String(issue.id))}
        <div class="tr">
          <span>{String(issue.playlist_name ?? issue.playlist_id ?? '')}</span>
          <span class="msg">{String(issue.detail ?? issue.message ?? issue.reason ?? '')}</span>
          <span class="hint">{relativeTime(String(issue.created_at ?? ''))}</span>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .page {
    display: grid;
    gap: 14px;
  }
  h1 {
    margin: 0;
    font-size: 30px;
  }
  .hint {
    color: var(--text-faint);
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
    grid-template-columns: 240px minmax(0, 1fr) 110px;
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
    font-size: 12px;
  }
  .msg {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-muted);
  }
</style>
