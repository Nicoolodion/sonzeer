import { beforeEach, describe, expect, it } from 'vitest';

import type { JobEvent } from '$lib/api/types';
import { activity } from './activity.svelte';

function event(overrides: Partial<JobEvent> & Pick<JobEvent, 'id' | 'job_id' | 'state'>): JobEvent {
  return {
    user_id: 'u1',
    kind: 'fetch_audio',
    phase: 'working',
    message: '',
    data: {},
    ...overrides
  };
}

const t0 = '2026-12-02T10:00:00.000Z';
const t1 = '2026-12-02T10:00:01.000Z';

describe('activity ordering', () => {
  beforeEach(() => activity.clear());

  it('keeps in-progress jobs stable while progress events arrive', () => {
    activity.apply(event({ id: 1, job_id: 'a', state: 'queued', created_at: t0 }));
    activity.apply(event({ id: 2, job_id: 'b', state: 'queued', created_at: t1 }));
    expect(activity.active.map((entry) => entry.job_id)).toEqual(['b', 'a']);

    // Each job keeps emitting events; the newest job must not trade places.
    activity.apply(event({ id: 5, job_id: 'a', state: 'running', created_at: t1 }));
    expect(activity.active.map((entry) => entry.job_id)).toEqual(['b', 'a']);

    activity.apply(event({ id: 6, job_id: 'b', state: 'running', created_at: t1 }));
    expect(activity.active.map((entry) => entry.job_id)).toEqual(['b', 'a']);
  });

  it('keeps the job start time when later events arrive', () => {
    activity.apply(event({ id: 1, job_id: 'a', state: 'queued', created_at: t0 }));
    activity.apply(event({ id: 2, job_id: 'a', state: 'running', created_at: t1 }));
    expect(activity.active[0].startedAt).toBe(Date.parse(t0));
  });

  it('moves terminal jobs to recent', () => {
    activity.apply(event({ id: 1, job_id: 'a', state: 'queued', created_at: t0 }));
    activity.apply(event({ id: 2, job_id: 'a', state: 'succeeded', created_at: t1 }));

    expect(activity.active).toHaveLength(0);
    expect(activity.recent.map((entry) => entry.job_id)).toEqual(['a']);
    expect(activity.recent[0].finishedAt).toBe(Date.parse(t1));
  });

  it('restarts the start time when a finished job is retried', () => {
    activity.apply(event({ id: 1, job_id: 'a', state: 'queued', created_at: t0 }));
    activity.apply(event({ id: 2, job_id: 'a', state: 'failed', created_at: t1 }));
    activity.apply(event({ id: 3, job_id: 'a', state: 'queued', created_at: t1 }));

    expect(activity.recent).toHaveLength(0);
    expect(activity.active).toHaveLength(1);
    expect(activity.active[0].startedAt).toBe(Date.parse(t1));
  });

  it('ignores out-of-order events for the same job', () => {
    activity.apply(event({ id: 4, job_id: 'a', state: 'running', created_at: t1 }));
    activity.apply(event({ id: 2, job_id: 'a', state: 'queued', created_at: t0 }));
    expect(activity.active[0].id).toBe(4);
  });
});
