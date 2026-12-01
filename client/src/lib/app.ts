// Application bootstrap and backend event bridge.

import { goto } from '$app/navigation';
import type { QueryClient } from '@tanstack/query-core';
import { dehydrate, hydrate } from '@tanstack/query-core';
import { del as idbDel, get as idbGet, set as idbSet } from 'idb-keyval';
import { toast } from 'svelte-sonner';

import { auth, core, isTauri, profiles as profilesApi, player as playerApi } from '$lib/api/client';
import { listenAppEvent, listenApiEvents } from '$lib/api/sse';
import { invalidateForJob, qk } from '$lib/api/queries';
import type { JobEvent, PlayerPosition, PlayerSnapshot, Preferences } from '$lib/api/types';
import { applyAccent, resetAccent } from '$lib/design/color';
import { activity } from '$lib/stores/activity.svelte';
import { connectivity } from '$lib/stores/connectivity.svelte';
import { player } from '$lib/stores/player.svelte';
import { profile } from '$lib/stores/profile.svelte';
import { ui } from '$lib/stores/ui.svelte';

const CACHE_PREFIX = 'sonzeer-query-cache';
let saveTimer: ReturnType<typeof setTimeout> | null = null;
let bound = false;

function cacheKey(profileId: string | null): string {
  return `${CACHE_PREFIX}:${profileId ?? 'anonymous'}`;
}

export async function initApp(queryClient: QueryClient): Promise<void> {
  ui.watchSystem();
  connectivity.watch();
  await loadPreferences();
  await refreshSession();
  await restoreCache(queryClient);
  bindCachePersistence(queryClient);
  if (!bound) {
    bound = true;
    await bindBackendEvents(queryClient);
  }
}

async function loadPreferences(): Promise<void> {
  if (!isTauri()) {
    ui.applyDocument();
    return;
  }
  try {
    const prefs = await core.prefs();
    ui.applyPrefs(prefs);
  } catch (error) {
    console.warn('preferences unavailable', error);
    ui.applyDocument();
  }
}

export async function refreshSession(): Promise<void> {
  if (!isTauri()) {
    profile.status = 'anonymous';
    return;
  }
  try {
    const status = await auth.status();
    profile.apply(status);
    if (status.authenticated) {
      connectivity.maintenance = false;
      await loadServers();
      await syncPlayer();
    }
  } catch (error) {
    profile.status = 'anonymous';
    console.warn('session restore failed', error);
  }
}

async function loadServers(): Promise<void> {
  try {
    const list = await profilesApi.list();
    profile.setServers(list.items, list.active);
  } catch (error) {
    console.warn('profiles unavailable', error);
  }
}

async function syncPlayer(): Promise<void> {
  try {
    player.apply(await playerApi.snapshot());
  } catch {
    // The engine is optional during onboarding.
  }
}

async function restoreCache(queryClient: QueryClient): Promise<void> {
  if (!isTauri()) return;
  try {
    const cached = await idbGet(cacheKey(profile.profile?.id ?? null));
    if (cached) hydrate(queryClient, cached);
  } catch (error) {
    console.warn('query cache restore failed', error);
  }
}

let persistenceBound = false;
function bindCachePersistence(queryClient: QueryClient): void {
  if (persistenceBound || !isTauri()) return;
  persistenceBound = true;
  queryClient.getQueryCache().subscribe(() => {
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      const state = dehydrate(queryClient, {
        shouldDehydrateQuery: (query) => query.state.status === 'success'
      });
      void idbSet(cacheKey(profile.profile?.id ?? null), state);
    }, 800);
  });
}

async function bindBackendEvents(queryClient: QueryClient): Promise<void> {
  if (!isTauri()) return;

  await listenApiEvents((payload) => {
    if (payload.profile_id !== profile.profile?.id) return;
    activity.apply(payload.event);
    invalidateForJob(queryClient, payload.profile_id, payload.event);
    if (payload.event.state === 'succeeded' && isUserVisible(payload.event)) {
      toast.success(payload.event.message || 'Done');
    }
    if (payload.event.state === 'failed') {
      toast.error(payload.event.message || 'A job failed');
    }
  });

  await listenAppEvent<PlayerSnapshot>('player:state', (snapshot) => player.apply(snapshot));
  await listenAppEvent<PlayerPosition>('player:position', (position) =>
    player.applyPosition(position)
  );
  await listenAppEvent<{
    items: PlayerSnapshot['queue'];
    order: number[];
    current: number | null;
    shuffle: boolean;
    repeat: PlayerSnapshot['repeat'];
  }>('player:queue', (payload) => player.setQueue(payload));
  await listenAppEvent<{ item: PlayerSnapshot['queue'][number]; index: number | null }>(
    'player:track',
    () => {
      void updateAccentForNowPlaying();
    }
  );
  await listenAppEvent<{ message: string }>('player:error', (payload) => {
    player.fail(payload.message);
    toast.error(payload.message);
  });

  await listenAppEvent<{ online: boolean }>('connection:changed', (payload) => {
    connectivity.sse = payload.online;
    activity.online = payload.online;
  });

  await listenAppEvent<{ profile_id: string }>('auth:expired', () => {
    activity.clear();
    resetAccent();
    // Keep the profile (and its URL) so the login form can prefill it.
    profile.status = 'anonymous';
    profile.user = null;
    void goto('/login');
  });

  await listenAppEvent<Record<string, never>>('auth:logged_out', () => {
    activity.clear();
    resetAccent();
    profile.reset();
    void goto('/login');
  });

  await listenAppEvent<{ profile_id: string | null }>('profile:changed', () => {
    void onProfileChanged(queryClient);
  });

  await listenAppEvent<string>('app:deep_link', () => {
    toast.info('Spotify returned to Sonzeer. Checking the connection…');
  });
}

function isUserVisible(event: JobEvent): boolean {
  return event.kind === 'import_spotify_playlist' || event.kind === 'fetch_preview';
}

async function onProfileChanged(queryClient: QueryClient): Promise<void> {
  const previous = profile.profile?.id ?? null;
  queryClient.clear();
  await idbDel(cacheKey(previous));
  player.clear();
  resetAccent();
  await refreshSession();
  await restoreCache(queryClient);
  void goto('/');
}

async function updateAccentForNowPlaying(): Promise<void> {
  const item = player.item;
  if (!item) {
    resetAccent();
    return;
  }
  try {
    const cover = await core.cover('track', item.track_id, undefined, 128);
    applyAccent({
      accent: cover.accent,
      accent_muted: cover.accent_muted,
      surface_tint: cover.surface_tint
    });
  } catch {
    resetAccent();
  }
}

export async function switchProfile(profileId: string): Promise<void> {
  const view = await profilesApi.switch(profileId);
  profile.apply(view);
  await syncPlayer();
}

export async function signOut(queryClient: QueryClient): Promise<void> {
  try {
    await auth.logout();
  } finally {
    queryClient.clear();
    await idbDel(cacheKey(profile.profile?.id ?? null));
    player.clear();
    activity.clear();
    resetAccent();
    profile.reset();
    void goto('/login');
  }
}

export async function savePreferences(patch: Partial<Preferences>): Promise<void> {
  try {
    const prefs = await core.setPrefs(patch);
    ui.applyPrefs(prefs);
  } catch (error) {
    toast.error('Could not save preferences');
    console.warn(error);
  }
}

export { qk };
