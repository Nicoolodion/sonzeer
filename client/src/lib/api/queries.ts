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

export const queries = {
  library: (profileId: string, params: Params = {}) => ({
    queryKey: qk.library(profileId, params),
    queryFn: () => library.list(params)
  }),
  favorites: (profileId: string) => ({
    queryKey: qk.favorites(profileId),
    queryFn: () => library.list({ favorites: true, limit: 100 })
  }),
  history: (profileId: string) => ({
    queryKey: qk.history(profileId),
    queryFn: () => library.history({ limit: 30 })
  }),
  track: (profileId: string, id: string) => ({
    queryKey: qk.track(profileId, id),
    queryFn: () => catalog.track(id)
  }),
  album: (profileId: string, id: string) => ({
    queryKey: qk.album(profileId, id),
    queryFn: () => catalog.album(id)
  }),
  albumTracks: (profileId: string, id: string) => ({
    queryKey: qk.albumTracks(profileId, id),
    queryFn: () => catalog.albumTracks(id)
  }),
  artist: (profileId: string, id: string) => ({
    queryKey: qk.artist(profileId, id),
    queryFn: () => catalog.artist(id)
  }),
  artistAlbums: (profileId: string, id: string) => ({
    queryKey: qk.artistAlbums(profileId, id),
    queryFn: () => catalog.artistAlbums(id)
  }),
  artistTracks: (profileId: string, id: string) => ({
    queryKey: qk.artistTracks(profileId, id),
    queryFn: () => catalog.artistTracks(id)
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

/** Map a job event onto the caches it can invalidate. */
export function invalidateForJob(client: QueryClient, profileId: string, event: JobEvent): void {
  const trackId = event.track_id ?? null;
  const playlistId =
    event.playlist_id ?? (event.data as Record<string, unknown> | undefined)?.playlist_id;

  if (trackId) {
    void client.invalidateQueries({ queryKey: ['track', profileId, trackId] });
  }
  if (playlistId && typeof playlistId === 'string') {
    void client.invalidateQueries({ queryKey: ['playlist', profileId, playlistId] });
    void client.invalidateQueries({ queryKey: ['playlist-tracks', profileId, playlistId] });
    void client.invalidateQueries({ queryKey: ['playlists', profileId] });
  }
  if (event.kind === 'fetch_audio' || event.kind === 'promote_preview') {
    void client.invalidateQueries({ queryKey: ['library', profileId] });
    void client.invalidateQueries({ queryKey: ['favorites', profileId] });
    // A track may belong to several playlists and the fetch job does not carry
    // every playlist id. Refresh all open playlist lists when a track becomes
    // ready so their availability/quality updates without reopening the view.
    if (event.state === 'succeeded' || event.state === 'failed') {
      void client.invalidateQueries({ queryKey: ['playlist-tracks', profileId] });
      void client.invalidateQueries({ queryKey: ['playlist', profileId] });
      void client.invalidateQueries({ queryKey: ['playlists', profileId] });
    }
  }
  if (event.kind === 'fetch_preview') {
    void client.invalidateQueries({ queryKey: ['previews', profileId] });
  }
  if (event.state === 'succeeded' || event.state === 'failed' || event.state === 'cancelled') {
    void client.invalidateQueries({ queryKey: ['jobs', profileId] });
  }
}
