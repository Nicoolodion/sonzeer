import { describe, expect, it } from 'vitest';
import type { Preview, Track } from '$lib/api/types';
import { previewQueueItem, toQueueItem } from './playback';

const track: Track = {
  id: 't1',
  title: 'Schwarz',
  artist: 'Stahlmann',
  album: 'Adamant',
  duration_ms: 190_200,
  entitled: true,
  available: true,
  best_quality: 'cd_lossless',
  is_favorite: false
};

const preview: Preview = {
  id: 'p1',
  track_id: 't1',
  title: 'Schwarz',
  artist: 'Stahlmann',
  audio_file_id: 'a1',
  status: 'ready',
  expires_at: new Date().toISOString(),
  created_at: new Date().toISOString()
};

describe('queue mapping', () => {
  it('maps a library track', () => {
    const item = toQueueItem(track);
    expect(item.source).toBe('track');
    expect(item.track_id).toBe('t1');
    expect(item.duration_ms).toBe(190_200);
    expect(item.preview_id).toBeNull();
    expect(item.is_favorite).toBe(false);
    expect(item.quality).toBe('cd_lossless');
  });

  it('carries the favorite flag into the queue item', () => {
    const item = toQueueItem({ ...track, is_favorite: true });
    expect(item.is_favorite).toBe(true);
  });

  it('maps a preview and keeps its id', () => {
    const item = previewQueueItem(track, preview);
    expect(item.source).toBe('preview');
    expect(item.preview_id).toBe('p1');
    expect(item.audio_file_id).toBe('a1');
  });
});
