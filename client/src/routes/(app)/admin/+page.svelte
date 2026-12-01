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

  const cards = $derived.by(() => {
    const data = (stats.data ?? {}) as Record<string, unknown>;
    return [
      { label: 'Users', value: data.users ?? data.user_count ?? '—' },
      { label: 'Tracks', value: data.tracks ?? data.track_count ?? '—' },
      { label: 'Audio files', value: data.audio_files ?? data.audio_file_count ?? '—' },
      { label: 'Queue depth', value: data.queue_depth ?? '—' },
      { label: 'Lossless coverage', value: data.lossless_coverage ?? '—' },
      { label: 'Job success rate', value: data.job_success_rate ?? '—' }
    ];
  });

  const storageCards = $derived.by(() => {
    const data = (storage.data ?? {}) as Record<string, unknown>;
    return [
      {
        label: 'Used',
        value: typeof data.used_bytes === 'number' ? formatBytes(data.used_bytes) : '—'
      },
      {
        label: 'Free',
        value: typeof data.free_bytes === 'number' ? formatBytes(data.free_bytes) : '—'
      },
      {
        label: 'Library',
        value: typeof data.library_bytes === 'number' ? formatBytes(data.library_bytes) : '—'
      },
      {
        label: 'Previews',
        value: typeof data.preview_bytes === 'number' ? formatBytes(data.preview_bytes) : '—'
      }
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
