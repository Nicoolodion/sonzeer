import { player as playerApi } from '$lib/api/client';
import type { Preview, QueueItem, Track } from '$lib/api/types';

export function toQueueItem(track: Track): QueueItem {
  return {
    track_id: track.id,
    title: track.title,
    artist: track.artist ?? '',
    album: track.album ?? '',
    cover_ref: null,
    duration_ms: track.duration_ms ?? 0,
    source: 'track',
    audio_file_id: null,
    preview_id: null,
    quality: track.best_quality ?? null,
    is_favorite: track.is_favorite
  };
}

export function previewQueueItem(track: Track, preview: Preview): QueueItem {
  return {
    track_id: track.id,
    title: track.title,
    artist: track.artist ?? '',
    album: track.album ?? '',
    cover_ref: null,
    duration_ms: track.duration_ms ?? 0,
    source: 'preview',
    audio_file_id: preview.audio_file_id ?? null,
    preview_id: preview.id,
    quality: null,
    is_favorite: track.is_favorite
  };
}

export async function playTracks(tracks: Track[], startIndex = 0): Promise<void> {
  const items = tracks.map(toQueueItem);
  await playerApi.setQueue(items, Math.max(0, startIndex), true);
}

export async function playTrack(track: Track): Promise<void> {
  await playTracks([track], 0);
}

export async function playPlaylistTracks(tracks: QueueItem[], startIndex = 0): Promise<void> {
  await playerApi.setQueue(tracks, Math.max(0, startIndex), true);
}

export function addToQueue(track: Track): Promise<void> {
  return playerApi.enqueue(toQueueItem(track));
}
