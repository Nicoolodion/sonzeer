// Hand-written DTOs for responses the OpenAPI document describes loosely.
// `schema.d.ts` remains the generated contract for paths and core schemas.

import type { components } from './schema';

export type User = components['schemas']['User'];
export type AudioVariant = components['schemas']['AudioVariant'];

export interface Track {
  id: string;
  title: string;
  artist_id?: string | null;
  artist?: string | null;
  album_id?: string | null;
  album?: string | null;
  duration_ms?: number | null;
  isrc?: string | null;
  track_number?: number | null;
  release_year?: number | null;
  cover_url?: string | null;
  entitled: boolean;
  available: boolean;
  best_quality?: string | null;
  stream_url?: string | null;
  added_at?: string | null;
  is_favorite: boolean;
}
export interface JobEvent {
  id: number;
  job_id: string;
  user_id: string;
  kind: string;
  state: 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled' | string;
  phase: string;
  progress?: number | null;
  message: string;
  track_id?: string | null;
  playlist_id?: string | null;
  data: Record<string, unknown>;
  created_at?: string | null;
}

export interface ApiProblem {
  type?: string;
  title?: string;
  status?: number;
  detail?: string;
  instance?: string | null;
  code?: string;
  request_id?: string | null;
}

export interface ApiErrorShape {
  status: number;
  code: string;
  title: string;
  detail: string;
  request_id?: string | null;
  retry_after_secs?: number | null;
}

export interface AuthUser {
  id: string;
  username: string;
  display_name: string;
  email?: string | null;
  role: 'user' | 'admin' | string;
  is_active?: boolean;
  created_at?: string | null;
}

export interface TokenResponse {
  access_token: string;
  refresh_token: string;
  token_type: string;
  expires_in: number;
  user?: AuthUser | null;
}

export interface ConnectResponse {
  server_name: string;
  version: string;
  registration_enabled: boolean;
  spotify_enabled: boolean;
  password_ok: boolean;
}

export interface ProfileUser {
  id: string;
  username: string;
  display_name: string;
  email?: string | null;
  role: string;
}

export interface Profile {
  id: string;
  base_url: string;
  server_name: string;
  server_version?: string | null;
  user?: ProfileUser | null;
  role: string;
  last_used_at?: string | null;
  remember_instance_password: boolean;
}

export interface SessionView {
  authenticated: boolean;
  profile: Profile | null;
  user: AuthUser | null;
  error: ApiErrorShape | null;
}

export interface ListResponse<T> {
  items: T[];
  next_cursor?: string | null;
}

export interface SearchResults {
  tracks: Track[];
  albums: Album[];
  artists: Artist[];
}

export interface RemoteTrack {
  title: string;
  artist: string;
  album: string;
  duration: number;
  isrc: string;
  cover: string;
  source: string;
  deezer_id?: number | null;
}

export interface Album {
  id: string;
  title: string;
  artist_id?: string | null;
  artist?: string | null;
  release_year?: number | null;
  release_date?: string | null;
  album_type: string;
  cover_url?: string | null;
  track_count: number;
}

export interface Artist {
  id: string;
  name: string;
  image_url?: string | null;
  album_count: number;
  track_count: number;
}

export interface TrackDetail extends Track {
  audio: AudioVariant[];
}

export interface Playlist {
  id: string;
  name: string;
  description: string;
  is_public: boolean;
  source: string;
  spotify_playlist_id?: string | null;
  sync_enabled: boolean;
  track_count: number;
  ready_count: number;
  last_synced_at?: string | null;
  created_at: string;
  updated_at: string;
}

export interface PlaylistDetail extends Playlist {
  etag: string;
}

export interface PlaylistTrack extends Track {
  position: number;
  spotify_uri?: string | null;
  removed_on_spotify_at?: string | null;
}

export interface PlaylistTracks {
  items: PlaylistTrack[];
  etag: string;
}

export interface AddTracksResult {
  added: string[];
  skipped: string[];
  job_ids: string[];
}

export interface SpotifyStatus {
  /** Account linked for this user. */
  linked: boolean;
  /** Older alias kept by the server; equals `linked`. */
  connected?: boolean;
  /** Server has a client id and secret configured. */
  configured: boolean;
  enabled?: boolean;
  spotify_user_id?: string;
  display_name?: string | null;
  email?: string | null;
  scopes?: string[];
  token_expires_at?: string;
}

export interface SpotifyPlaylist {
  id: string;
  name: string;
  description?: string | null;
  owner?: string | null;
  track_count?: number | null;
  snapshot_id?: string | null;
  image?: string | null;
}

export interface SpotifyImportResult {
  playlist_id: string;
  job_id: string;
}

export interface Preview {
  id: string;
  track_id: string;
  title: string;
  artist?: string | null;
  audio_file_id?: string | null;
  status: 'queued' | 'ready' | 'failed' | 'promoted' | 'expired';
  expires_at: string;
  promoted_at?: string | null;
  created_at: string;
}

export interface HistoryEntry {
  id: number;
  track_id: string;
  title: string;
  artist?: string | null;
  played_at: string;
  position_ms?: number | null;
  completed: boolean;
}

export interface Job {
  id: string;
  kind: string;
  status: string;
  phase?: string | null;
  progress?: number | null;
  message?: string | null;
  track_id?: string | null;
  playlist_id?: string | null;
  created_at: string;
  updated_at?: string | null;
  attempts?: number | null;
  max_attempts?: number | null;
  error?: string | null;
  last_error?: string | null;
  payload?: Record<string, unknown>;
  run_after?: string | null;
  finished_at?: string | null;
}

export interface CoverInfo {
  path: string;
  hash: string;
  width: number;
  height: number;
  accent: string;
  accent_muted: string;
  surface_tint: string;
  is_dark: boolean;
}

export interface QueueItem {
  track_id: string;
  title: string;
  artist: string;
  album: string;
  cover_ref?: string | null;
  duration_ms: number;
  source: 'track' | 'preview';
  audio_file_id?: string | null;
  preview_id?: string | null;
  quality?: string | null;
  is_favorite: boolean;
}

export type LyricsStatus = 'available' | 'queued' | 'missing' | 'instrumental';

export interface TrackLyrics {
  track_id: string;
  status: LyricsStatus;
  synced: boolean;
  provider: string | null;
  lrc: string | null;
  plain: string | null;
  score: number | null;
  fetched_at: string | null;
  job_id: string | null;
}

export type RepeatMode = 'off' | 'all' | 'one';

export interface PlayerSnapshot {
  queue: QueueItem[];
  order: number[];
  current: number | null;
  playing: boolean;
  buffering: boolean;
  position_ms: number;
  duration_ms: number | null;
  volume: number;
  shuffle: boolean;
  repeat: RepeatMode;
  quality: string;
}

export interface PlayerPosition {
  position_ms: number;
  duration_ms: number | null;
  buffered_ms: number;
}

export interface Preferences {
  theme: 'system' | 'light' | 'dark';
  motion: 'full' | 'reduced' | 'system';
  density: 'comfortable' | 'compact';
  quality: 'best' | 'lossless' | 'hires' | 'cd';
  gapless: boolean;
  crossfade_ms: number;
  scrobble: boolean;
  cover_cache_bytes: number;
  playlist_shuffle: Record<string, boolean>;
  active_profile?: string | null;
  last_search: string[];
}

export interface AppInfo {
  version: string;
  identifier: string;
  platform: string;
  arch: string;
  tauri_version: string;
  data_dir: string;
  config_dir: string;
  cache_dir: string;
  logs_dir: string;
}

export interface Diagnostics {
  info: AppInfo;
  profile_id?: string | null;
  server_url?: string | null;
  server_version?: string | null;
  role?: string | null;
  covers_bytes: number;
  covers_limit_bytes: number;
  media_backend?: string;
  last_event_id?: string | null;
}

export interface CacheStats {
  covers_bytes: number;
  covers_path: string;
  covers_limit_bytes: number;
}
