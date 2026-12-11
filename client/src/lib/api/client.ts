// Typed wrappers over the single Rust command `api_request`.
//
// No credential is ever visible here: the Rust core injects the bearer token,
// handles refresh-and-retry and returns a status + JSON body.

import { invoke } from '@tauri-apps/api/core';
import { ApiError, normalizeError } from './errors';
import type {
  AddTracksResult,
  Album,
  Artist,
  AuthUser,
  CacheStats,
  ConnectResponse,
  CoverInfo,
  Diagnostics,
  HistoryEntry,
  Job,
  ListResponse,
  Playlist,
  PlaylistDetail,
  PlaylistTracks,
  PlayerSnapshot,
  Preferences,
  Preview,
  Profile,
  RemoteTrack,
  RepeatMode,
  SearchResults,
  SessionView,
  SpotifyImportResult,
  SpotifyPlaylist,
  SpotifyStatus,
  Track,
  TrackDetail,
  TrackLyrics
} from './types';

export interface ApiResponse<T> {
  status: number;
  body: T;
}

export type Query = Record<
  string,
  string | number | boolean | null | undefined | Array<string | number>
>;

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

async function call<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  if (!isTauri()) {
    throw new ApiError({
      code: 'desktop_only',
      title: 'Desktop runtime required',
      detail: 'This action talks to the Sonic core through Tauri.'
    });
  }
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw normalizeError(error);
  }
}

export async function apiRequest<T>(
  method: string,
  path: string,
  options: { query?: Query; body?: unknown } = {}
): Promise<ApiResponse<T>> {
  return call<ApiResponse<T>>('api_request', {
    method,
    path,
    query: options.query ?? null,
    body: options.body ?? null
  });
}

export async function get<T>(path: string, query?: Query): Promise<T> {
  const response = await apiRequest<T>('GET', path, { query });
  return response.body;
}

export async function post<T>(path: string, body?: unknown, query?: Query): Promise<T> {
  const response = await apiRequest<T>('POST', path, { body, query });
  return response.body;
}

export async function patch<T>(path: string, body?: unknown, query?: Query): Promise<T> {
  const response = await apiRequest<T>('PATCH', path, { body, query });
  return response.body;
}

export async function put<T>(path: string, body?: unknown): Promise<T> {
  const response = await apiRequest<T>('PUT', path, { body });
  return response.body;
}

export async function del<T>(path: string, body?: unknown): Promise<T> {
  const response = await apiRequest<T>('DELETE', path, { body });
  return response.body;
}

// -- Auth -------------------------------------------------------------------

export const auth = {
  status: () => call<SessionView>('auth_status'),
  connect: (baseUrl: string, instancePassword?: string | null) =>
    call<ConnectResponse>('auth_connect', {
      baseUrl,
      instancePassword: instancePassword || null
    }),
  login: (input: {
    baseUrl: string;
    username: string;
    password: string;
    instancePassword?: string | null;
    rememberPassword: boolean;
    serverName?: string | null;
    serverVersion?: string | null;
  }) => call<SessionView>('auth_login', input),
  register: (input: {
    baseUrl: string;
    username: string;
    password: string;
    displayName?: string | null;
    email?: string | null;
    instancePassword?: string | null;
    rememberPassword: boolean;
    serverName?: string | null;
    serverVersion?: string | null;
  }) => call<SessionView>('auth_register', input),
  me: () => call<AuthUser>('auth_me'),
  logout: () => call<void>('auth_logout'),
  changePassword: (currentPassword: string, newPassword: string) =>
    call<{ ok: boolean; reauth_required: boolean }>('auth_change_password', {
      currentPassword,
      newPassword
    })
};

export const profiles = {
  list: () => call<{ items: Profile[]; active: string | null }>('profile_list'),
  active: () => call<Profile | null>('profile_active'),
  switch: (profileId: string) => call<SessionView>('profile_switch', { profileId }),
  rename: (profileId: string, serverName: string) =>
    call<Profile>('profile_rename', { profileId, serverName }),
  updateUrl: (profileId: string, baseUrl: string) =>
    call<Profile>('profile_update_url', { profileId, baseUrl }),
  remove: (profileId: string) => call<void>('profile_remove', { profileId })
};

// -- Catalog ----------------------------------------------------------------

export const catalog = {
  search: (q: string, types = 'tracks,albums,artists', limit = 20) =>
    get<SearchResults>('/api/v1/search', { q, type: types, limit }),
  searchRemote: (q: string, limit = 12) =>
    get<ListResponse<RemoteTrack>>('/api/v1/search/remote', { q, limit }),
  resolve: (candidate: RemoteTrack) =>
    post<Track>('/api/v1/tracks/resolve', {
      title: candidate.title,
      artist: candidate.artist,
      album: candidate.album,
      duration: candidate.duration,
      isrc: candidate.isrc,
      deezer_id: candidate.deezer_id ?? null,
      cover: candidate.cover
    }),
  tracks: (query: Query = {}) => get<ListResponse<Track>>('/api/v1/tracks', query),
  track: (id: string) => get<TrackDetail>(`/api/v1/tracks/${id}`),
  lyrics: (id: string) => get<TrackLyrics>(`/api/v1/tracks/${id}/lyrics`),
  refreshLyrics: (id: string) => post<TrackLyrics>(`/api/v1/tracks/${id}/lyrics/refresh`),
  albums: (query: Query = {}) => get<ListResponse<Album>>('/api/v1/albums', query),
  album: (id: string) => get<Album>(`/api/v1/albums/${id}`),
  albumTracks: (id: string, query: Query = {}) =>
    get<ListResponse<Track>>(`/api/v1/albums/${id}/tracks`, query),
  artists: (query: Query = {}) => get<ListResponse<Artist>>('/api/v1/artists', query),
  artist: (id: string) => get<Artist>(`/api/v1/artists/${id}`),
  artistAlbums: (id: string, query: Query = {}) =>
    get<ListResponse<Album>>(`/api/v1/artists/${id}/albums`, query),
  artistTracks: (id: string, query: Query = {}) =>
    get<ListResponse<Track>>(`/api/v1/artists/${id}/tracks`, query),
  save: (id: string) =>
    post<{ saved: boolean; job_id?: string | null }>(`/api/v1/tracks/${id}/save`),
  unsave: (id: string) => del<{ saved: boolean }>(`/api/v1/tracks/${id}/save`),
  fetch: (id: string) =>
    post<{ job_id?: string | null; status: string }>(`/api/v1/tracks/${id}/fetch`),
  createPreview: (trackId: string) => post<Preview>(`/api/v1/tracks/${trackId}/preview`),
  previews: () => get<Preview[]>('/api/v1/previews'),
  preview: (id: string) => get<Preview>(`/api/v1/previews/${id}`),
  deletePreview: (id: string) => del<{ cancelled: boolean }>(`/api/v1/previews/${id}`)
};

// -- Library ----------------------------------------------------------------

export const library = {
  list: (query: Query = {}) => get<ListResponse<Track>>('/api/v1/me/library', query),
  remove: (trackId: string) => del<{ removed: boolean }>(`/api/v1/me/library/${trackId}`),
  favorite: (trackId: string) => put<{ favorite: boolean }>(`/api/v1/me/favorites/${trackId}`),
  unfavorite: (trackId: string) => del<{ favorite: boolean }>(`/api/v1/me/favorites/${trackId}`),
  history: (query: Query = {}) => get<ListResponse<HistoryEntry>>('/api/v1/me/history', query),
  recordHistory: (input: {
    track_id: string;
    audio_file_id?: string | null;
    position_ms?: number;
    completed?: boolean;
  }) => post<{ ok: boolean }>('/api/v1/me/history', input),
  clearHistory: () => del<{ deleted: number }>('/api/v1/me/history')
};

// -- Playlists --------------------------------------------------------------

export const playlists = {
  list: () => get<ListResponse<Playlist>>('/api/v1/playlists'),
  get: (id: string) => get<PlaylistDetail>(`/api/v1/playlists/${id}`),
  create: (input: { name: string; description?: string; is_public?: boolean }) =>
    post<{ id: string; job_id: string | null }>('/api/v1/playlists', input),
  update: (id: string, input: { name?: string; description?: string; is_public?: boolean }) =>
    patch<Playlist>(`/api/v1/playlists/${id}`, input),
  remove: (id: string) => del<void>(`/api/v1/playlists/${id}`),
  tracks: (id: string) => get<PlaylistTracks>(`/api/v1/playlists/${id}/tracks`),
  addTracks: (id: string, trackIds: string[]) =>
    post<AddTracksResult>(`/api/v1/playlists/${id}/tracks`, { track_ids: trackIds }),
  removeTrack: (id: string, trackId: string) =>
    del<{ removed: boolean }>(`/api/v1/playlists/${id}/tracks/${trackId}`),
  reorder: (id: string, etag: string, trackIds: string[]) =>
    call<{ ok: boolean; etag: string | null }>('playlist_reorder', {
      playlistId: id,
      etag,
      trackIds
    }),
  fetch: (id: string) =>
    post<{ jobs: string[]; status: string; syncing: boolean; missing: number }>(
      `/api/v1/playlists/${id}/fetch`
    ),
  recheckLossless: (id: string) =>
    post<{ jobs: string[]; status: string }>(`/api/v1/playlists/${id}/recheck-lossless`),
  syncIssues: (id: string) => get<ListResponse<unknown>>(`/api/v1/playlists/${id}/sync-issues`),
  sync: (id: string) => post<unknown>(`/api/v1/playlists/${id}/sync`),
  syncSpotify: (id: string, direction: 'push' | 'pull') =>
    post<unknown>(
      direction === 'pull' ? `/api/v1/playlists/${id}/sync` : `/api/v1/playlists/${id}/sync/spotify`
    )
};

// -- Jobs and events --------------------------------------------------------

export const jobs = {
  list: (query: Query = {}) => get<{ items: Job[] }>('/api/v1/jobs', query),
  get: (id: string) => get<Job>(`/api/v1/jobs/${id}`),
  cancel: (id: string) => post<Job>(`/api/v1/jobs/${id}/cancel`),
  retry: (id: string) => post<Job>(`/api/v1/jobs/${id}/retry`)
};

// -- Spotify ----------------------------------------------------------------

export const spotify = {
  status: () => get<SpotifyStatus>('/api/v1/spotify/status'),
  authorize: () => call<{ authorize_url: string; expires_in: number }>('spotify_open_authorize'),
  playlists: (offset = 0, limit = 50) =>
    get<{
      items: SpotifyPlaylist[];
      total: number;
      next_offset?: number | null;
    }>('/api/v1/spotify/playlists', { offset, limit }),
  import: (spotifyPlaylistId: string) =>
    post<SpotifyImportResult>('/api/v1/spotify/import', {
      spotify_playlist_id: spotifyPlaylistId
    }),
  disconnect: () => del<void>('/api/v1/spotify'),
  openExternal: (url: string) => call<void>('open_external', { url })
};

// -- Admin ------------------------------------------------------------------

export const admin = {
  stats: () => get<Record<string, unknown>>('/api/v1/admin/stats'),
  storage: () => get<Record<string, unknown>>('/api/v1/admin/storage'),
  users: (query: Query = {}) => get<{ items: AuthUser[] }>('/api/v1/admin/users', query),
  createUser: (input: Record<string, unknown>) => post<AuthUser>('/api/v1/admin/users', input),
  updateUser: (id: string, input: Record<string, unknown>) =>
    patch<AuthUser>(`/api/v1/admin/users/${id}`, input),
  deleteUser: (id: string, purge = false) =>
    del<void>(`/api/v1/admin/users/${id}${purge ? '?purge=true' : ''}`),
  resetPassword: (id: string) =>
    post<{ temporary_password?: string; password?: string }>(
      `/api/v1/admin/users/${id}/reset-password`
    ),
  settings: () => get<Record<string, unknown>>('/api/v1/admin/settings'),
  updateSettings: (input: Record<string, unknown>) =>
    patch<Record<string, unknown>>('/api/v1/admin/settings', input),
  jobs: async (query: Query = {}) => {
    const response = await get<Job[] | { items?: Job[] }>('/api/v1/admin/jobs', query);
    return { items: Array.isArray(response) ? response : (response.items ?? []) };
  },
  auditLog: (query: Query = {}) =>
    get<ListResponse<Record<string, unknown>>>('/api/v1/admin/audit-log', query),
  spotifyIssues: () =>
    get<ListResponse<Record<string, unknown>>>('/api/v1/admin/spotify/sync-issues'),
  mergeTracks: (keepId: string, mergeId: string) =>
    post<unknown>('/api/v1/admin/tracks/merge', { keep_id: keepId, merge_id: mergeId }),
  scanLibrary: () => post<unknown>('/api/v1/admin/library/scan'),
  recheckLossless: () => post<unknown>('/api/v1/admin/maintenance/recheck-lossless'),
  cleanupPreviews: () => post<unknown>('/api/v1/admin/maintenance/cleanup-previews')
};

// -- Local core commands ----------------------------------------------------

export const core = {
  prefs: () => call<Preferences>('prefs_get'),
  setPrefs: (patch: Partial<Preferences>) => call<Preferences>('prefs_set', { patch }),
  cacheStats: () => call<CacheStats>('cache_stats'),
  clearCovers: () => call<void>('cache_clear_covers'),
  cover: (
    kind: 'track' | 'album' | 'artist' | 'playlist' | 'remote',
    id?: string,
    url?: string,
    size = 512
  ) => call<CoverInfo>('cover_cache', { kind, id: id ?? null, url: url ?? null, size }),
  prefetchCovers: (items: Array<{ kind: string; id: string }>) =>
    call<number>('cover_prefetch', { items }),
  info: () => call<import('./types').AppInfo>('app_info'),
  diagnostics: () => call<Diagnostics>('app_diagnostics')
};

export const player = {
  snapshot: () => call<PlayerSnapshot>('player_snapshot'),
  setQueue: (items: import('./types').QueueItem[], start = 0, autoplay = true) =>
    call<void>('player_set_queue', { items, start, autoplay }),
  enqueue: (item: import('./types').QueueItem) => call<void>('player_enqueue', { item }),
  playNext: (item: import('./types').QueueItem) => call<void>('player_play_next', { item }),
  next: () => call<void>('player_next'),
  previous: () => call<void>('player_previous'),
  jump: (index: number) => call<void>('player_jump', { index }),
  toggleShuffle: () => call<void>('player_toggle_shuffle'),
  setRepeat: (repeat: RepeatMode) => call<void>('player_set_repeat', { repeat }),
  remove: (index: number) => call<void>('player_remove', { index }),
  move: (from: number, to: number) => call<void>('player_move', { from, to }),
  clear: () => call<void>('player_clear'),
  play: () => call<void>('player_play'),
  pause: () => call<void>('player_pause'),
  toggle: () => call<void>('player_toggle'),
  seek: (positionMs: number) => call<void>('player_seek', { positionMs }),
  setVolume: (volume: number) => call<void>('player_set_volume', { volume }),
  stop: () => call<void>('player_stop'),
  setQuality: (quality: string) => call<void>('player_set_quality', { quality }),
  setFade: (fadeMs: number) => call<void>('player_set_fade', { fadeMs }),
  devices: () => call<Record<string, unknown>>('player_audio_devices')
};
