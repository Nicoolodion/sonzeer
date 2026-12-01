// Typed error mapping: the Rust core already returns a flat ApiError; this
// module only normalizes transport failures and gives the UI predicates.

import type { ApiErrorShape, ApiProblem } from './types';

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly title: string;
  readonly detail: string;
  readonly requestId: string | null;
  readonly retryAfterSecs: number | null;

  constructor(shape: Partial<ApiErrorShape> & { message?: string }) {
    super(shape.detail || shape.title || shape.message || 'Request failed');
    this.name = 'ApiError';
    this.status = shape.status ?? 0;
    this.code = shape.code ?? 'unknown_error';
    this.title = shape.title ?? 'Request failed';
    this.detail = shape.detail ?? '';
    this.requestId = shape.request_id ?? null;
    this.retryAfterSecs = shape.retry_after_secs ?? null;
  }

  get isUnauthorized(): boolean {
    return this.status === 401 || this.code === 'not_authenticated';
  }

  get isRateLimited(): boolean {
    return this.status === 429 || this.code === 'rate_limited';
  }

  get isNotEntitled(): boolean {
    return this.code === 'not_entitled';
  }

  get isOffline(): boolean {
    return this.code === 'network_error';
  }
}

export function fromProblem(problem: ApiProblem, status = 400): ApiError {
  return new ApiError({
    status: problem.status ?? status,
    code: problem.code ?? 'error',
    title: problem.title ?? 'Request failed',
    detail: problem.detail ?? '',
    request_id: problem.request_id ?? null
  });
}

export function normalizeError(error: unknown): ApiError {
  if (error instanceof ApiError) return error;
  if (typeof error === 'string') {
    return new ApiError({ code: 'error', title: 'Request failed', detail: error });
  }
  if (error && typeof error === 'object') {
    const shape = error as ApiErrorShape & { message?: string };
    if (typeof shape.status === 'number' && typeof shape.code === 'string') {
      return new ApiError(shape);
    }
    if (shape.message) {
      return new ApiError({ code: 'error', title: 'Request failed', detail: shape.message });
    }
  }
  return new ApiError({ code: 'unknown_error', title: 'Something went wrong' });
}

export function errorMessage(error: unknown): string {
  const api = normalizeError(error);
  if (api.detail) return api.detail;
  if (api.code === 'network_error') return 'The server could not be reached.';
  return api.title;
}
