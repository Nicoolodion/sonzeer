<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { admin } from '$lib/api/client';
  import { profile } from '$lib/stores/profile.svelte';
  import { formatBytes } from '$lib/audio/format';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  const profileId = $derived(profile.profile?.id ?? '');
  const stats = createQuery(() => ({
    queryKey: ['admin-stats', profileId],
    queryFn: () => admin.stats(),
    enabled: !!profileId
  }));
  const storage = createQuery(() => ({
    queryKey: ['admin-storage', profileId],
    queryFn: () => admin.storage(),
    enabled: !!profileId
  }));

  function num(value: unknown): number | null {
    return typeof value === 'number' && Number.isFinite(value) ? value : null;
  }

  function record(value: unknown): Record<string, unknown> {
    return value && typeof value === 'object' && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : {};
  }

  const cards = $derived.by(() => {
    const data = record(stats.data);
    const users = record(data.users);
    const catalog = record(data.catalog);
    const audio = record(data.audio);
    const queue = record(data.queue);
    const queueDepth = Object.values(queue).reduce<number>(
      (sum, value) => sum + (num(value) ?? 0),
      0
    );
    const ready = num(audio.ready);
    const lossless = num(audio.lossless);
    const coverage = ready && lossless !== null ? `${Math.round((lossless / ready) * 100)}%` : '—';
    return [
      {
        label: 'Users',
        value: users.total !== undefined ? `${users.total} (${users.active ?? 0} active)` : '—'
      },
      { label: 'Tracks', value: num(catalog.tracks) ?? '—' },
      { label: 'Audio files', value: ready ?? '—' },
      { label: 'Queue depth', value: queueDepth },
      { label: 'Lossless coverage', value: coverage },
      { label: 'Active previews', value: num(data.previews_active) ?? '—' }
    ];
  });

  const storageCards = $derived.by(() => {
    const data = record(storage.data);
    const scopes = Array.isArray(data.by_scope) ? data.by_scope.map(record) : [];
    const used = scopes.reduce((sum, scope) => sum + (num(scope.bytes) ?? 0), 0);
    const library = scopes
      .filter((scope) => scope.scope === 'library')
      .reduce((sum, scope) => sum + (num(scope.bytes) ?? 0), 0);
    const previews = scopes
      .filter((scope) => scope.scope === 'preview')
      .reduce((sum, scope) => sum + (num(scope.bytes) ?? 0), 0);
    const freeGb = num(data.free_gb);
    return [
      { label: 'Used', value: used > 0 ? formatBytes(used) : '—' },
      { label: 'Free', value: freeGb !== null ? `${freeGb.toFixed(1)} GB` : '—' },
      { label: 'Library', value: library > 0 ? formatBytes(library) : '—' },
      { label: 'Previews', value: previews > 0 ? formatBytes(previews) : '—' }
    ];
  });
</script>

<div class="dashboard">
  {#if stats.isLoading}
    <div class="loading"><Spinner /></div>
  {:else}
    <div class="cards">
      {#each cards as card (card.label)}
        <div class="card">
          <p class="label">{card.label}</p>
          <p class="value">{String(card.value)}</p>
        </div>
      {/each}
    </div>
  {/if}

  <h2>Storage</h2>
  <div class="cards">
    {#each storageCards as card (card.label)}
      <div class="card">
        <p class="label">{card.label}</p>
        <p class="value">{card.value}</p>
      </div>
    {/each}
  </div>

  {#if stats.error || storage.error}
    <p class="error">Admin statistics are unavailable for this account.</p>
  {/if}
</div>

<style>
  .dashboard {
    display: grid;
    gap: 16px;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 40px;
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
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
    font-size: 10.5px;
    text-transform: uppercase;
    letter-spacing: 0.14em;
    color: var(--text-faint);
  }
  .value {
    margin: 6px 0 0;
    font-size: 24px;
    font-family: var(--font-serif);
  }
  h2 {
    margin: 10px 0 0;
    font-family: var(--font-serif);
    font-weight: 400;
    font-size: 22px;
  }
  .error {
    color: var(--danger);
    font-size: 12.5px;
  }
</style>
