import type { JobEvent } from '$lib/api/types';

/** Live job activity from SSE. Keyed by job id, newest first. */
class ActivityStore {
  events = $state<Record<string, JobEvent>>({});
  online = $state(true);
  sse = $state(false);

  get list(): JobEvent[] {
    return Object.values(this.events).sort((a, b) => b.id - a.id);
  }

  get active(): JobEvent[] {
    return this.list.filter((event) => !isTerminal(event.state));
  }

  get recent(): JobEvent[] {
    return this.list.filter((event) => isTerminal(event.state)).slice(0, 12);
  }

  get activeCount(): number {
    return this.active.length;
  }

  apply(event: JobEvent): void {
    const previous = this.events[event.job_id];
    if (previous && previous.id > event.id) return;
    this.events = { ...this.events, [event.job_id]: event };
    if (event.state === 'succeeded' || event.state === 'failed' || event.state === 'cancelled') {
      // Keep terminal events for the recent list but bound memory.
      const entries = Object.entries(this.events);
      if (entries.length > 200) {
        const trimmed = entries.sort((a, b) => b[1].id - a[1].id).slice(0, 120);
        this.events = Object.fromEntries(trimmed);
      }
    }
  }

  clear(): void {
    this.events = {};
  }
}

export function isTerminal(state: string): boolean {
  return state === 'succeeded' || state === 'failed' || state === 'cancelled';
}

export const activity = new ActivityStore();
