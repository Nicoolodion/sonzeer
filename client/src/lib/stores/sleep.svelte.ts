import { toast } from 'svelte-sonner';

import { player as playerApi } from '$lib/api/client';
import { errorMessage } from '$lib/api/errors';

export type SleepMinutes = 15 | 30 | 45 | 60 | 90;
export type SleepMode = 'off' | 'end-of-track' | SleepMinutes;

export const SLEEP_MINUTES: SleepMinutes[] = [15, 30, 45, 60, 90];

/** Pause playback after a countdown or at the next track change. */
class SleepStore {
  mode = $state<SleepMode>('off');
  remaining = $state(0);

  private timer: ReturnType<typeof setInterval> | null = null;
  private expiresAt = 0;

  get active(): boolean {
    return this.mode !== 'off';
  }

  setMinutes(minutes: SleepMinutes): void {
    this.stopTimer();
    this.mode = minutes;
    this.expiresAt = Date.now() + minutes * 60_000;
    this.remaining = minutes * 60;
    this.timer = setInterval(() => this.tick(), 1000);
  }

  setEndOfTrack(): void {
    this.stopTimer();
    this.mode = 'end-of-track';
    this.remaining = 0;
  }

  stop(): void {
    this.stopTimer();
    this.mode = 'off';
    this.remaining = 0;
  }

  /** Call from the app's `player:track` listener. */
  handleTrackChange(): void {
    if (this.mode === 'end-of-track') void this.expire();
  }

  private tick(): void {
    this.remaining = Math.max(0, Math.ceil((this.expiresAt - Date.now()) / 1000));
    if (this.remaining <= 0) void this.expire();
  }

  private async expire(): Promise<void> {
    this.stopTimer();
    this.mode = 'off';
    this.remaining = 0;
    try {
      await playerApi.pause();
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  private stopTimer(): void {
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }
}

export const sleep = new SleepStore();
