// TanStack Query keys and option factories. Every key is namespaced by profile
// id so switching servers can never show another server's data.

import type { QueryClient } from '@tanstack/query-core';
import { catalog, jobs, library, playlists } from './client';
import type { JobEvent } from './types';

export type Params = Record<string, string | number | boolean | null | undefined>;

export const qk = {
  library: (profileId: string, params: Params = {}) => ['library', profileId, params] as const,
  favorites: (profileId: string) => ['favorites', profileId] as const,
  history: (profileId: string) => ['history', profileId] as const,
  track: (profileId: string, id: string) => ['track', profileId, id] as const,
  lyrics: (profileId: string, id: string) => ['lyrics', profileId, id] as const,
  album: (profileId: string, id: string) => ['album', profileId, id] as const,
  albumTracks: (profileId: string, id: string) => ['album-tracks', profileId, id] as const,
  artist: (profileId: string, id: string) => ['artist', profileId, id] as const,
  artistAlbums: (profileId: string, id: string) => ['artist-albums', profileId, id] as const,
  artistTracks: (profileId: string, id: string) => ['artist-tracks', profileId, id] as const,
  search: (profileId: string, q: string) => ['search', profileId, q] as const,
  searchRemote: (profileId: string, q: string) => ['search-remote', profileId, q] as const,
  playlists: (profileId: string) => ['playlists', profileId] as const,
  playlist: (profileId: string, id: string) => ['playlist', profileId, id] as const,
  playlistTracks: (profileId: string, id: string) => ['playlist-tracks', profileId, id] as const,
  jobs: (profileId: string) => ['jobs', profileId] as const,
  previews: (profileId: string) => ['previews', profileId] as const
};

function keyWithParams(base: readonly unknown[], params: Params): readonly unknown[] {
  return Object.keys(params).length > 0 ? [...base, params] : base;
}

export const queries = {
  library: (profileId: string, params: Params = {}) => ({
    queryKey: qk.library(profileId, params),
    queryFn: () => library.list(params)
  }),
  favorites: (profileId: string, params: Params = {}) => ({
    queryKey: keyWithParams(qk.favorites(profileId), params),
    queryFn: () => library.list({ favorites: true, limit: 100, ...params })
  }),
  history: (profileId: string) => ({
    queryKey: qk.history(profileId),
    queryFn: () => library.history({ limit: 30 })
  }),
  track: (profileId: string, id: string) => ({
    queryKey: qk.track(profileId, id),
    queryFn: () => catalog.track(id)
  }),
  lyrics: (profileId: string, id: string, enabled: boolean) => ({
    queryKey: qk.lyrics(profileId, id),
    queryFn: () => catalog.lyrics(id),
    enabled
  }),
  album: (profileId: string, id: string) => ({
    queryKey: qk.album(profileId, id),
    queryFn: () => catalog.album(id)
  }),
  albumTracks: (profileId: string, id: string, params: Params = {}) => ({
    queryKey: keyWithParams(qk.albumTracks(profileId, id), params),
    queryFn: () => catalog.albumTracks(id, params)
  }),
  artist: (profileId: string, id: string) => ({
    queryKey: qk.artist(profileId, id),
    queryFn: () => catalog.artist(id)
  }),
  artistAlbums: (profileId: string, id: string, params: Params = {}) => ({
    queryKey: keyWithParams(qk.artistAlbums(profileId, id), params),
    queryFn: () => catalog.artistAlbums(id, params)
  }),
  artistTracks: (profileId: string, id: string, params: Params = {}) => ({
    queryKey: keyWithParams(qk.artistTracks(profileId, id), params),
    queryFn: () => catalog.artistTracks(id, params)
  }),
  playlists: (profileId: string) => ({
    queryKey: qk.playlists(profileId),
    queryFn: () => playlists.list()
  }),
  playlist: (profileId: string, id: string) => ({
    queryKey: qk.playlist(profileId, id),
    queryFn: () => playlists.get(id)
  }),
  playlistTracks: (profileId: string, id: string) => ({
    queryKey: qk.playlistTracks(profileId, id),
    queryFn: () => playlists.tracks(id)
  }),
  jobs: (profileId: string) => ({
    queryKey: qk.jobs(profileId),
    queryFn: () => jobs.list({ limit: 50 })
  })
};

/** Invalidate every cache that renders a track's favorite state. */
export function invalidateFavorite(client: QueryClient, profileId: string): void {
  for (const queryKey of [
    ['library', profileId],
    ['favorites', profileId],
    ['playlist-tracks', profileId],
    ['album-tracks', profileId],
    ['artist-tracks', profileId],
    ['search', profileId],
    ['track', profileId]
  ]) {
    void client.invalidateQueries({ queryKey });
  }
}

interface PendingInvalidations {
  keys: Map<string, readonly unknown[]>;
  timer: ReturnType<typeof setTimeout> | null;
}

const INVALIDATION_DEBOUNCE_MS = 500;
const pendingByClient = new WeakMap<QueryClient, PendingInvalidations>();

function isTerminal(event: JobEvent): boolean {
  return event.state === 'succeeded' || event.state === 'failed' || event.state === 'cancelled';
}

/**
 * Collect query keys per client and flush them once per burst. A 200-track
 * fetch emits hundreds of events that map onto the same handful of families,
 * so deduplicating here avoids thousands of invalidations.
 */
function scheduleInvalidation(client: QueryClient, queryKey: readonly unknown[]): void {
  let pending = pendingByClient.get(client);
  if (!pending) {
    pending = { keys: new Map(), timer: null };
    pendingByClient.set(client, pending);
  }
  pending.keys.set(JSON.stringify(queryKey), queryKey);
  if (pending.timer) return;
  pending.timer = setTimeout(() => {
    pending.timer = null;
    const keys = [...pending.keys.values()];
    pending.keys.clear();
    for (const key of keys) {
      void client.invalidateQueries({ queryKey: key });
    }
  }, INVALIDATION_DEBOUNCE_MS);
}

/** Map a job event onto the caches it can invalidate. */
export function invalidateForJob(client: QueryClient, profileId: string, event: JobEvent): void {
  // Running/queued events only report progress; the only visible change is
  // the job's own status row. Everything else waits for a terminal event.
  if (!isTerminal(event)) {
    scheduleInvalidation(client, ['jobs', profileId]);
    return;
  }

  const trackId = event.track_id ?? null;
  const playlistId =
    event.playlist_id ?? (event.data as Record<string, unknown> | undefined)?.playlist_id;

  if (trackId) {
    scheduleInvalidation(client, ['track', profileId, trackId]);
    if (event.kind === 'fetch_lyrics') {
      scheduleInvalidation(client, ['lyrics', profileId, trackId]);
    }
  }
  if (playlistId && typeof playlistId === 'string') {
    scheduleInvalidation(client, ['playlist', profileId, playlistId]);
    scheduleInvalidation(client, ['playlist-tracks', profileId, playlistId]);
    scheduleInvalidation(client, ['playlists', profileId]);
  }
  if (event.kind === 'fetch_audio' || event.kind === 'promote_preview') {
    scheduleInvalidation(client, ['library', profileId]);
    scheduleInvalidation(client, ['favorites', profileId]);
    // A track may belong to several playlists and the fetch job does not carry
    // every playlist id. Refresh all open playlist lists when a track becomes
    // ready so their availability/quality updates without reopening the view.
    scheduleInvalidation(client, ['playlist-tracks', profileId]);
    scheduleInvalidation(client, ['playlist', profileId]);
    scheduleInvalidation(client, ['playlists', profileId]);
    scheduleInvalidation(client, ['album-tracks', profileId]);
    scheduleInvalidation(client, ['artist-tracks', profileId]);
    scheduleInvalidation(client, ['search', profileId]);
  }
  if (event.kind === 'fetch_preview') {
    scheduleInvalidation(client, ['previews', profileId]);
  }
  scheduleInvalidation(client, ['jobs', profileId]);
}
