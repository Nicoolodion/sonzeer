<script lang="ts">
  import { onMount } from 'svelte';
  import { toast } from 'svelte-sonner';
  import { admin } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { relativeTime } from '$lib/audio/format';
  import Button from '$lib/components/primitives/Button.svelte';

  let entries = $state<Array<Record<string, unknown>>>([]);
  let cursor = $state<string | null>(null);

  onMount(() => {
    void load();
  });

  async function load(more = false) {
    try {
      const response = await admin.auditLog({
        limit: 60,
        cursor: more ? (cursor ?? undefined) : undefined
      });
      entries = more ? [...entries, ...response.items] : response.items;
      cursor = response.next_cursor ?? null;
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }
</script>

<div class="page">
  <header>
    <h1 class="editorial">Audit log</h1>
    <Button variant="ghost" onclick={() => load(false)}>Refresh</Button>
  </header>
  <div class="table">
    <div class="thead">
      <span>Action</span><span>Actor</span><span>Target</span><span>When</span>
    </div>
    {#each entries as entry (String(entry.id))}
      <div class="tr">
        <span class="mono">{String(entry.action ?? '')}</span>
        <span>{String(entry.actor_username ?? entry.user_id ?? 'system')}</span>
        <span>{String(entry.target_type ?? '')} {String(entry.target_id ?? '')}</span>
        <span class="hint">{relativeTime(String(entry.created_at ?? ''))}</span>
      </div>
    {:else}
      <p class="hint pad">No audit entries.</p>
    {/each}
  </div>
  {#if cursor}
    <Button variant="ghost" onclick={() => load(true)}>Load more</Button>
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
  }
  h1 {
    margin: 0;
    font-size: 30px;
  }
  .table {
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    overflow: hidden;
  }
  .thead,
  .tr {
    display: grid;
    grid-template-columns: 220px 180px minmax(0, 1fr) 110px;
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
    align-items: center;
  }
  .mono {
    font-family: ui-monospace, monospace;
    font-size: 11px;
  }
  .hint {
    color: var(--text-faint);
    font-size: 11.5px;
  }
  .pad {
    padding: 16px;
  }
</style>
