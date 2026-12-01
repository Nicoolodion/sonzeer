<script lang="ts">
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { onMount } from 'svelte';
  import { useQueryClient } from '@tanstack/svelte-query';
  import { toast } from 'svelte-sonner';

  import { auth, core, profiles as profilesApi, spotify } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import type { CacheStats, Diagnostics, Preferences, Profile } from '$lib/api/types';
  import { formatBytes } from '$lib/audio/format';
  import { savePreferences, signOut, switchProfile } from '$lib/app';
  import { profile } from '$lib/stores/profile.svelte';
  import { ui } from '$lib/stores/ui.svelte';
  import Button from '$lib/components/primitives/Button.svelte';

  const section = $derived(page.params.section ?? 'appearance');
  const queryClient = useQueryClient();
  const sections = [
    { id: 'profiles', label: 'Servers' },
    { id: 'appearance', label: 'Appearance' },
    { id: 'playback', label: 'Playback' },
    { id: 'cache', label: 'Cache' },
    { id: 'account', label: 'Account' },
    { id: 'spotify', label: 'Spotify' },
    { id: 'about', label: 'About' }
  ];

  let prefs = $state<Preferences | null>(null);
  let stats = $state<CacheStats | null>(null);
  let diagnostics = $state<Diagnostics | null>(null);
  let servers = $state<Profile[]>([]);
  let sessions = $state<Array<Record<string, unknown>>>([]);
  let spotifyStatus = $state<{ connected: boolean; display_name?: string | null } | null>(null);
  let currentPassword = $state('');
  let newPassword = $state('');
  let busy = $state(false);

  onMount(() => {
    void load();
  });

  let loadedSection = '';
  $effect(() => {
    if (loadedSection !== section) {
      loadedSection = section;
      void load();
    }
  });

  async function load() {
    try {
      prefs = await core.prefs();
      if (section === 'profiles') {
        const list = await profilesApi.list();
        servers = list.items;
      }
      if (section === 'cache') stats = await core.cacheStats();
      if (section === 'about') diagnostics = await core.diagnostics();
      if (section === 'spotify') spotifyStatus = await spotify.status().catch(() => null);
      if (section === 'account') {
        try {
          const { apiRequest } = await import('$lib/api/client');
          const response = await apiRequest<{ items: Array<Record<string, unknown>> }>(
            'GET',
            '/api/v1/auth/sessions'
          );
          sessions = response.body.items ?? [];
        } catch {
          sessions = [];
        }
      }
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function patch(patchValue: Partial<Preferences>) {
    await savePreferences(patchValue);
    prefs = await core.prefs();
  }

  async function removeServer(id: string) {
    if (!confirm('Remove this server? Cached data for it is deleted.')) return;
    try {
      await profilesApi.remove(id);
      await load();
      toast.success('Server removed');
      if (!profile.authenticated) await goto('/welcome');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function changePassword(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    try {
      await auth.changePassword(currentPassword, newPassword);
      toast.success('Password changed. Sign in again.');
      await goto('/login');
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      busy = false;
    }
  }

  async function connectSpotify() {
    try {
      const authorize = await spotify.authorize();
      await openUrl(authorize.authorize_url);
      toast.info('Complete Spotify linking in your browser');
      const started = Date.now();
      const timer = setInterval(async () => {
        if (Date.now() - started > authorize.expires_in * 1000) {
          clearInterval(timer);
          return;
        }
        const status = await spotify.status().catch(() => null);
        if (status?.connected) {
          clearInterval(timer);
          spotifyStatus = status;
          toast.success('Spotify connected');
        }
      }, 3000);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function disconnectSpotify() {
    try {
      await spotify.disconnect();
      spotifyStatus = { connected: false };
      toast.success('Spotify disconnected');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }
</script>

<div class="settings">
  <aside class="menu">
    <p class="eyebrow">Settings</p>
    {#each sections as item (item.id)}
      <a href={`/settings/${item.id}`} class:active={section === item.id}>{item.label}</a>
    {/each}
  </aside>

  <section class="panel-area">
    {#if section === 'profiles'}
      <h2 class="editorial">Servers</h2>
      <ul class="list">
        {#each servers as server (server.id)}
          <li>
            <div>
              <p class="title">
                {server.server_name}
                {#if server.id === profile.profile?.id}<span class="badge">active</span>{/if}
              </p>
              <p class="sub">{server.base_url} · {server.user?.username ?? 'signed out'}</p>
            </div>
            <div class="row">
              {#if server.id !== profile.profile?.id}
                <Button variant="ghost" size="sm" onclick={() => switchProfile(server.id)}
                  >Switch</Button
                >
              {/if}
              <Button variant="danger" size="sm" onclick={() => removeServer(server.id)}
                >Remove</Button
              >
            </div>
          </li>
        {/each}
      </ul>
      <Button onclick={() => goto('/connect')}>Add another server</Button>
    {:else if section === 'appearance'}
      <h2 class="editorial">Appearance</h2>
      <div class="group">
        <p class="label">Theme</p>
        <div class="chips">
          {#each [['system', 'System'], ['light', 'Light'], ['dark', 'Dark']] as [value, label] (value)}
            <button
              class="chip"
              class:on={ui.theme === value}
              onclick={() => {
                ui.setTheme(value as 'system' | 'light' | 'dark');
                void patch({ theme: value as Preferences['theme'] });
              }}>{label}</button
            >
          {/each}
        </div>
        <p class="hint">
          System follows the OS theme; bare Linux installs without one fall back to dark.
        </p>
      </div>
      <div class="group">
        <p class="label">Motion</p>
        <div class="chips">
          {#each [['system', 'System'], ['full', 'Full'], ['reduced', 'Reduced']] as [value, label] (value)}
            <button
              class="chip"
              class:on={ui.motion === value}
              onclick={() => {
                ui.setMotion(value as 'system' | 'full' | 'reduced');
                void patch({ motion: value as Preferences['motion'] });
              }}>{label}</button
            >
          {/each}
        </div>
        <p class="hint">
          Reduced motion disables springs and long transitions; CSS also honours
          prefers-reduced-motion.
        </p>
      </div>
      <div class="group">
        <p class="label">Density</p>
        <div class="chips">
          {#each [['comfortable', 'Comfortable'], ['compact', 'Compact']] as [value, label] (value)}
            <button
              class="chip"
              class:on={ui.density === value}
              onclick={() => {
                ui.setDensity(value as 'comfortable' | 'compact');
                void patch({ density: value as Preferences['density'] });
              }}>{label}</button
            >
          {/each}
        </div>
      </div>
    {:else if section === 'playback'}
      <h2 class="editorial">Playback</h2>
      <div class="group">
        <label class="field">
          <span>Streaming quality</span>
          <select
            value={prefs?.quality ?? 'best'}
            onchange={(event) =>
              patch({
                quality: (event.target as HTMLSelectElement).value as Preferences['quality']
              })}
          >
            <option value="best">Best available</option>
            <option value="lossless">Lossless</option>
            <option value="hires">Hi-Res</option>
            <option value="cd">CD quality</option>
          </select>
        </label>
        <label class="toggle">
          <input
            type="checkbox"
            checked={prefs?.gapless ?? true}
            onchange={(event) => patch({ gapless: (event.target as HTMLInputElement).checked })}
          />
          <span>Gapless playback</span>
        </label>
        <label class="toggle">
          <input
            type="checkbox"
            checked={prefs?.scrobble ?? true}
            onchange={(event) => patch({ scrobble: (event.target as HTMLInputElement).checked })}
          />
          <span>Record play history (library tracks only)</span>
        </label>
        <p class="hint">
          Non-native sample rates are resampled to the output device. Previews play in full but are
          never scrobbled.
        </p>
      </div>
    {:else if section === 'cache'}
      <h2 class="editorial">Cache</h2>
      <div class="group">
        <p class="stat">
          Cover cache: <strong>{formatBytes(stats?.covers_bytes ?? 0)}</strong> of {formatBytes(
            stats?.covers_limit_bytes ?? 0
          )}
        </p>
        <p class="hint mono">{stats?.covers_path ?? ''}</p>
        <label class="field">
          <span>Cover cache limit</span>
          <select
            value={String(prefs?.cover_cache_bytes ?? 536870912)}
            onchange={(event) =>
              patch({ cover_cache_bytes: Number((event.target as HTMLSelectElement).value) })}
          >
            <option value="268435456">256 MB</option>
            <option value="536870912">512 MB</option>
            <option value="1073741824">1 GB</option>
            <option value="2147483648">2 GB</option>
          </select>
        </label>
        <div class="row">
          <Button
            variant="ghost"
            onclick={async () => {
              await core.clearCovers();
              stats = await core.cacheStats();
              toast.success('Cover cache cleared');
            }}>Clear covers</Button
          >
          <Button
            variant="ghost"
            onclick={async () => {
              const { apiRequest } = await import('$lib/api/client');
              await apiRequest('GET', '/api/v1/auth/me');
              toast.success('Session is valid');
            }}>Check session</Button
          >
        </div>
        <p class="hint">
          There are no downloads. Playback buffers in memory; this cache only stores cover art.
        </p>
      </div>
    {:else if section === 'account'}
      <h2 class="editorial">Account</h2>
      <div class="group">
        <p class="stat">
          {profile.user?.display_name} <span class="sub">({profile.user?.username})</span>
        </p>
        <p class="hint">{profile.user?.email ?? 'No email set'} · role {profile.user?.role}</p>
      </div>
      <form class="group" onsubmit={changePassword}>
        <p class="label">Change password</p>
        <input
          bind:value={currentPassword}
          type="password"
          placeholder="Current password"
          autocomplete="current-password"
        />
        <input
          bind:value={newPassword}
          type="password"
          placeholder="New password"
          autocomplete="new-password"
        />
        <Button type="submit" disabled={busy}>Change password</Button>
        <p class="hint">Changing the password signs out every device, including this one.</p>
      </form>
      <div class="group">
        <p class="label">Active sessions</p>
        {#if sessions.length === 0}
          <p class="hint">No session list available.</p>
        {:else}
          <ul class="list">
            {#each sessions as session (String(session.id))}
              <li>
                <span class="sub">{String(session.label ?? session.created_at ?? 'Session')}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
      <Button variant="danger" onclick={() => signOut(queryClient)}>Sign out</Button>
    {:else if section === 'spotify'}
      <h2 class="editorial">Spotify</h2>
      <div class="group">
        {#if spotifyStatus?.connected}
          <p class="stat">
            Connected{spotifyStatus.display_name ? ` as ${spotifyStatus.display_name}` : ''}
          </p>
          <div class="row">
            <Button variant="ghost" onclick={() => goto('/admin/spotify')}>Sync issues</Button>
            <Button variant="danger" onclick={disconnectSpotify}>Disconnect</Button>
          </div>
        {:else}
          <p class="hint">
            Link Spotify to import playlists and mirror changes. Sonzeer opens the browser and waits
            for the server callback.
          </p>
          <Button onclick={connectSpotify}>Link Spotify</Button>
        {/if}
      </div>
    {:else if section === 'about'}
      <h2 class="editorial">About</h2>
      <div class="group">
        <p class="stat">Sonzeer client {diagnostics?.info.version ?? ''}</p>
        <p class="hint">
          Tauri {diagnostics?.info.tauri_version} · {diagnostics?.info.platform}/{diagnostics?.info
            .arch}
        </p>
        <p class="hint">
          Server: {diagnostics?.server_url ?? 'none'}
          {diagnostics?.server_version ? `v${diagnostics.server_version}` : ''}
        </p>
        <p class="hint mono">Logs: {diagnostics?.info.logs_dir ?? ''}</p>
        <p class="hint mono">Config: {diagnostics?.info.config_dir ?? ''}</p>
      </div>
      <div class="group">
        <p class="label">Licenses</p>
        <p class="hint">
          Geist and Instrument Serif are bundled under the SIL Open Font License. Rust and
          JavaScript dependencies are listed in the build manifest.
        </p>
      </div>
    {/if}
  </section>
</div>
