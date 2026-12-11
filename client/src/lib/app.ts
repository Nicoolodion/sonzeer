// Application bootstrap and backend event bridge.

import { goto } from '$app/navigation';
import type { QueryClient } from '@tanstack/query-core';
import { dehydrate, hydrate } from '@tanstack/query-core';
import { del as idbDel, get as idbGet, set as idbSet } from 'idb-keyval';
import { toast } from 'svelte-sonner';

import {
  auth,
  core,
  isTauri,
  library,
  profiles as profilesApi,
  player as playerApi
} from '$lib/api/client';
import { listenAppEvent, listenApiEvents } from '$lib/api/sse';
import { invalidateForJob, qk } from '$lib/api/queries';
import type {
  JobEvent,
  PlayerPosition,
  PlayerSnapshot,
  Preferences,
  QueueItem
} from '$lib/api/types';
import { applyAccent, resetAccent } from '$lib/design/color';
import { initAndroidBackButton } from '$lib/mobile/back';
import { onMediaAction, type MediaActionEvent } from '$lib/mobile/mediaSession';
import { isAndroid } from '$lib/mobile/platform';
import { activity } from '$lib/stores/activity.svelte';
import { connectivity } from '$lib/stores/connectivity.svelte';
import { player } from '$lib/stores/player.svelte';
import { profile } from '$lib/stores/profile.svelte';
import { sleep } from '$lib/stores/sleep.svelte';
import { ui } from '$lib/stores/ui.svelte';

const CACHE_PREFIX = 'sonzeer-query-cache';
let saveTimer: ReturnType<typeof setTimeout> | null = null;
let bound = false;
let activeClient: QueryClient | null = null;
let accentRequest = 0;

let mediaSessionBound = false;
let mediaIgnoreActionsUntil = 0;

function cacheKey(profileId: string | null): string {
  return `${CACHE_PREFIX}:${profileId ?? 'anonymous'}`;
}

export async function initApp(queryClient: QueryClient): Promise<void> {
  ui.watchSystem();
  await initAndroidIntegration();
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

async function initAndroidIntegration(): Promise<void> {
  if (!isTauri() || !isAndroid()) return;
  await initAndroidBackButton();
  if (mediaSessionBound) return;
  try {
    await listenAppEvent<null>('mobile:media-cleared', () => {
      mediaIgnoreActionsUntil = Date.now() + 1000;
    });
    await onMediaAction((event) => {
      void handleMediaAction(event);
    });
    mediaSessionBound = true;
  } catch (error) {
    console.warn('media session unavailable', error);
  }
}

async function handleMediaAction(event: MediaActionEvent): Promise<void> {
  if (Date.now() < mediaIgnoreActionsUntil) return;
  try {
    switch (event.action) {
      case 'play':
        await playerApi.play();
        break;
      case 'pause':
        await playerApi.pause();
        break;
      case 'next':
        await playerApi.next();
        break;
      case 'previous':
        await playerApi.previous();
        break;
      case 'stop':
        await playerApi.stop();
        break;
      case 'seek':
        if (typeof event.seekPosition === 'number') {
          await playerApi.seek(Math.max(0, Math.round(event.seekPosition * 1000)));
        }
        break;
    }
  } catch (error) {
    console.warn('media session action failed', error);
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

interface PlaySession {
  trackId: string;
  item: QueueItem;
  positionMs: number;
  durationMs: number | null;
  recorded: boolean;
}

let playSession: PlaySession | null = null;

function startPlaySession(
  item: QueueItem | null,
  positionMs = 0,
  durationMs: number | null = null
): void {
  playSession =
    item && item.source === 'track' && item.track_id
      ? {
          trackId: item.track_id,
          item,
          positionMs,
          durationMs,
          recorded: false
        }
      : null;
}

function updatePlayProgress(positionMs: number, durationMs: number | null): void {
  if (!playSession) return;
  playSession.positionMs = Math.max(playSession.positionMs, positionMs);
  if (durationMs != null) playSession.durationMs = durationMs;
}

/** A `player:track` event means a load; always start a fresh play session. */
function changePlaySession(item: QueueItem | null): void {
  if (playSession) finalizePlaySession();
  startPlaySession(item);
}

/** Reconcile with snapshots, which may also report a track change. */
function syncPlaySession(
  item: QueueItem | null,
  positionMs = 0,
  durationMs: number | null = null
): void {
  const nextId = item?.track_id ?? null;
  if (playSession && item && nextId === playSession.trackId) {
    playSession.item = item;
    updatePlayProgress(positionMs, durationMs);
    return;
  }
  if (playSession) finalizePlaySession();
  if (nextId) startPlaySession(item, positionMs, durationMs);
}

function finalizePlaySession(): void {
  const session = playSession;
  playSession = null;
  if (!session || session.recorded) return;
  session.recorded = true;
  if (!ui.scrobble || session.item.source !== 'track' || !session.trackId) return;

  const duration = session.durationMs ?? session.item.duration_ms ?? null;
  const position = session.positionMs;
  const enough =
    position >= 240_000 || (duration != null && duration > 0 && position >= duration / 2);
  if (!enough) return;

  const completed =
    duration != null && duration > 0 ? position >= duration * 0.9 : position >= 240_000;
  void library
    .recordHistory({
      track_id: session.trackId,
      position_ms: Math.round(position),
      completed
    })
    .then(() => {
      const profileId = profile.profile?.id;
      if (activeClient && profileId) {
        void activeClient.invalidateQueries({ queryKey: qk.history(profileId) });
      }
    })
    .catch((error) => console.warn('play history unavailable', error));
}

function resetHistoryTracking(): void {
  playSession = null;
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
  activeClient = queryClient;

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

  await listenAppEvent<PlayerSnapshot>('player:state', (snapshot) => {
    player.apply(snapshot);
    const item = snapshot.current !== null ? (snapshot.queue[snapshot.current] ?? null) : null;
    syncPlaySession(item, snapshot.position_ms, snapshot.duration_ms);
  });
  await listenAppEvent<PlayerPosition>('player:position', (position) => {
    player.applyPosition(position);
    updatePlayProgress(position.position_ms, position.duration_ms);
  });
  await listenAppEvent<{
    items: PlayerSnapshot['queue'];
    order: number[];
    current: number | null;
    shuffle: boolean;
    repeat: PlayerSnapshot['repeat'];
  }>('player:queue', (payload) => player.setQueue(payload));
  await listenAppEvent<{ item: PlayerSnapshot['queue'][number]; index: number | null }>(
    'player:track',
    (payload) => {
      changePlaySession(payload.item);
      sleep.handleTrackChange();
      void updateAccentForNowPlaying(payload.item?.track_id);
    }
  );
  await listenAppEvent<{ message: string }>('player:error', (payload) => {
    player.fail(payload.message);
    toast.error(payload.message);
  });

  await listenAppEvent<{ online: boolean; profile_id?: string | null }>(
    'connection:changed',
    (payload) => {
      if (payload.profile_id != null && payload.profile_id !== profile.profile?.id) return;
      connectivity.sse = payload.online;
      activity.online = payload.online;
    }
  );

  await listenAppEvent<{ profile_id: string }>('auth:expired', () => {
    resetHistoryTracking();
    activity.clear();
    resetAccent();
    // Keep the profile (and its URL) so the login form can prefill it.
    profile.status = 'anonymous';
    profile.user = null;
    void goto('/login');
  });

  await listenAppEvent<Record<string, never>>('auth:logged_out', () => {
    resetHistoryTracking();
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

  syncPlaySession(player.item, player.position, player.duration);
  await updateAccentForNowPlaying();
}

function isUserVisible(event: JobEvent): boolean {
  return event.kind === 'import_spotify_playlist' || event.kind === 'fetch_preview';
}

async function onProfileChanged(queryClient: QueryClient): Promise<void> {
  const previous = profile.profile?.id ?? null;
  if (saveTimer) {
    clearTimeout(saveTimer);
    saveTimer = null;
  }
  resetHistoryTracking();
  queryClient.clear();
  await idbDel(cacheKey(previous));
  activity.clear();
  connectivity.sse = false;
  activity.online = true;
  sleep.stop();
  player.clear();
  resetAccent();
  await refreshSession();
  await restoreCache(queryClient);
  void goto('/');
}

async function updateAccentForNowPlaying(trackId?: string | null): Promise<void> {
  const id = trackId ?? player.item?.track_id ?? null;
  const request = ++accentRequest;
  if (!id) {
    resetAccent();
    return;
  }
  try {
    const cover = await core.cover('track', id, undefined, 128);
    if (request !== accentRequest) return;
    applyAccent({
      accent: cover.accent,
      accent_muted: cover.accent_muted,
      surface_tint: cover.surface_tint
    });
  } catch {
    if (request === accentRequest) resetAccent();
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
    resetHistoryTracking();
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
