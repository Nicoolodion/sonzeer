import type { PlayerPosition, PlayerSnapshot, QueueItem, RepeatMode } from '$lib/api/types';

/** Mirror of the Rust player. Commands go through `api/client.player`. */
class PlayerStore {
  queue = $state<QueueItem[]>([]);
  order = $state<number[]>([]);
  current = $state<number | null>(null);
  playing = $state(false);
  buffering = $state(false);
  position = $state(0);
  duration = $state<number | null>(null);
  buffered = $state(0);
  volume = $state(0.9);
  shuffle = $state(false);
  repeat = $state<RepeatMode>('off');
  quality = $state('best');
  error = $state<string | null>(null);

  get item(): QueueItem | null {
    if (this.current === null) return null;
    return this.queue[this.current] ?? null;
  }

  get progress(): number {
    if (!this.duration) return 0;
    return Math.min(1, this.position / this.duration);
  }

  get upcoming(): QueueItem[] {
    if (this.current === null) return this.queue;
    const currentOrderIndex = this.order.indexOf(this.current);
    const after = currentOrderIndex >= 0 ? this.order.slice(currentOrderIndex + 1) : [];
    return after.map((index) => this.queue[index]).filter(Boolean);
  }

  apply(snapshot: PlayerSnapshot): void {
    this.queue = snapshot.queue;
    this.order = snapshot.order;
    this.current = snapshot.current;
    this.playing = snapshot.playing;
    this.buffering = snapshot.buffering;
    this.position = snapshot.position_ms;
    this.duration = snapshot.duration_ms;
    this.volume = snapshot.volume;
    this.shuffle = snapshot.shuffle;
    this.repeat = snapshot.repeat;
    this.quality = snapshot.quality;
  }

  applyPosition(position: PlayerPosition): void {
    this.position = position.position_ms;
    this.duration = position.duration_ms;
    this.buffered = position.buffered_ms;
  }

  setPlaying(playing: boolean): void {
    this.playing = playing;
  }

  setQueue(payload: {
    items: QueueItem[];
    order: number[];
    current: number | null;
    shuffle: boolean;
    repeat: RepeatMode;
  }): void {
    this.queue = payload.items;
    this.order = payload.order;
    this.current = payload.current;
    this.shuffle = payload.shuffle;
    this.repeat = payload.repeat;
  }

  setFavorite(trackId: string, favorite: boolean): void {
    this.queue = this.queue.map((item) =>
      item.track_id === trackId ? { ...item, is_favorite: favorite } : item
    );
  }

  fail(message: string | null): void {
    this.error = message;
  }

  clear(): void {
    this.queue = [];
    this.order = [];
    this.current = null;
    this.playing = false;
    this.position = 0;
    this.duration = null;
  }
}

export const player = new PlayerStore();
