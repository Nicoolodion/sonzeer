import type { JobEvent } from '$lib/api/types';

/**
 * A job event enriched with stable ordering information.
 *
 * The server assigns a new, increasing id to every event a job emits, so
 * sorting by `id` makes two active jobs trade places each time either one
 * reports progress. `startedAt` is captured once per job (and reset when a
 * finished job is retried) so the in-progress list keeps a stable order.
 */
export interface ActivityEntry extends JobEvent {
  startedAt: number;
  finishedAt: number | null;
}

function eventTime(event: JobEvent): number {
  const parsed = event.created_at ? Date.parse(event.created_at) : Number.NaN;
  return Number.isNaN(parsed) ? Date.now() : parsed;
}

/** Live job activity from SSE. Keyed by job id, ordered by job start. */
class ActivityStore {
  events = $state<Record<string, ActivityEntry>>({});
  online = $state(true);
  sse = $state(false);

  get list(): ActivityEntry[] {
    return Object.values(this.events).sort((a, b) => b.id - a.id);
  }

  get active(): ActivityEntry[] {
    return Object.values(this.events)
      .filter((event) => !isTerminal(event.state))
      .sort((a, b) => b.startedAt - a.startedAt || a.job_id.localeCompare(b.job_id));
  }

  get recent(): ActivityEntry[] {
    return Object.values(this.events)
      .filter((event) => isTerminal(event.state))
      .sort(
        (a, b) =>
          (b.finishedAt ?? b.startedAt) - (a.finishedAt ?? a.startedAt) ||
          a.job_id.localeCompare(b.job_id)
      )
      .slice(0, 12);
  }

  get activeCount(): number {
    return this.active.length;
  }

  apply(event: JobEvent): void {
    const previous = this.events[event.job_id];
    if (previous && previous.id > event.id) return;

    const terminal = isTerminal(event.state);
    // A job that moves from finished back to running (retry) starts over.
    const restarted = !!previous && isTerminal(previous.state) && !terminal;
    const startedAt = !previous || restarted ? eventTime(event) : previous.startedAt;
    const finishedAt = terminal
      ? ((previous && isTerminal(previous.state) ? previous.finishedAt : null) ?? eventTime(event))
      : null;

    this.events = {
      ...this.events,
      [event.job_id]: { ...event, startedAt, finishedAt }
    };

    if (terminal) this.trim();
  }

  /** Remove finished jobs, keeping the in-progress entries untouched. */
  clearFinished(): void {
    this.events = Object.fromEntries(
      Object.entries(this.events).filter(([, event]) => !isTerminal(event.state))
    );
  }

  clear(): void {
    this.events = {};
  }

  private trim(): void {
    const entries = Object.values(this.events);
    if (entries.length <= 200) return;
    const active = entries.filter((event) => !isTerminal(event.state));
    const finished = entries
      .filter((event) => isTerminal(event.state))
      .sort((a, b) => (b.finishedAt ?? 0) - (a.finishedAt ?? 0))
      .slice(0, Math.max(40, 120 - active.length));
    this.events = Object.fromEntries(
      [...active, ...finished].map((event) => [event.job_id, event])
    );
  }
}

export function isTerminal(state: string): boolean {
  return state === 'succeeded' || state === 'failed' || state === 'cancelled';
}

export const activity = new ActivityStore();
