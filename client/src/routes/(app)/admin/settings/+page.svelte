<script lang="ts">
  import { onMount } from 'svelte';
  import { toast } from 'svelte-sonner';
  import { admin } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import Button from '$lib/components/primitives/Button.svelte';

  let settings = $state<Record<string, unknown>>({});
  let loading = $state(true);
  let saving = $state(false);

  onMount(() => {
    void load();
  });

  async function load() {
    loading = true;
    try {
      settings = await admin.settings();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      loading = false;
    }
  }

  async function save(key: string, value: unknown) {
    saving = true;
    try {
      settings = await admin.updateSettings({ [key]: value });
      toast.success('Setting saved');
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      saving = false;
    }
  }
</script>

<div class="page">
  <h1 class="editorial">Server settings</h1>
  {#if loading}
    <p class="hint">Loading…</p>
  {:else}
    <div class="group">
      <label class="toggle">
        <input
          type="checkbox"
          checked={Boolean(settings.registration_enabled)}
          onchange={(event) =>
            save('registration_enabled', (event.target as HTMLInputElement).checked)}
          disabled={saving}
        />
        <span>Registration enabled</span>
      </label>
      <label class="toggle">
        <input
          type="checkbox"
          checked={Boolean(settings.allow_lossy_fallback)}
          onchange={(event) =>
            save('allow_lossy_fallback', (event.target as HTMLInputElement).checked)}
          disabled={saving}
        />
        <span>Allow lossy fallback</span>
      </label>
      <label class="toggle">
        <input
          type="checkbox"
          checked={Boolean(settings.maintenance_mode)}
          onchange={(event) => save('maintenance_mode', (event.target as HTMLInputElement).checked)}
          disabled={saving}
        />
        <span>Maintenance mode</span>
      </label>
    </div>

    <div class="group">
      <label class="field">
        <span>Maximum users</span>
        <input
          type="number"
          min="0"
          value={Number(settings.max_users ?? 0)}
          onchange={(event) => save('max_users', Number((event.target as HTMLInputElement).value))}
        />
      </label>
      <label class="field">
        <span>Preview TTL (hours)</span>
        <input
          type="number"
          min="0"
          value={Number(settings.preview_ttl_hours ?? 24)}
          onchange={(event) =>
            save('preview_ttl_hours', Number((event.target as HTMLInputElement).value))}
        />
      </label>
      <label class="field">
        <span>Fetch concurrency</span>
        <input
          type="number"
          min="0"
          value={Number(settings.fetch_concurrency ?? 2)}
          onchange={(event) =>
            save('fetch_concurrency', Number((event.target as HTMLInputElement).value))}
        />
        <span class="hint">Applies after a server restart.</span>
      </label>
      <label class="field">
        <span>Recheck schedule</span>
        <input
          value={String(settings.recheck_schedule ?? '')}
          onchange={(event) => save('recheck_schedule', (event.target as HTMLInputElement).value)}
        />
        <span class="hint">Cron expression evaluated by the server.</span>
      </label>
    </div>

    <Button variant="ghost" onclick={load}>Reload</Button>
  {/if}
</div>

<style>
  .page {
    display: grid;
    gap: 16px;
    max-width: 640px;
  }
  h1 {
    margin: 0;
    font-size: 30px;
  }
  .group {
    display: grid;
    gap: 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 16px;
    background: var(--surface-1);
  }
  .toggle {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 13px;
  }
  .toggle input {
    width: 17px;
    height: 17px;
    accent-color: var(--accent);
  }
  .field {
    display: grid;
    gap: 5px;
    font-size: 12.5px;
    color: var(--text-muted);
  }
  .field input {
    padding: 9px 11px;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
  }
  .hint {
    color: var(--text-faint);
    font-size: 11px;
  }
</style>
