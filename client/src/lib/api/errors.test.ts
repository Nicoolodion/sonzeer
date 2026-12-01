import { describe, expect, it } from 'vitest';
import { ApiError, errorMessage, fromProblem, normalizeError } from './errors';

describe('ApiError', () => {
  it('keeps stable codes and predicates', () => {
    const error = new ApiError({
      status: 403,
      code: 'not_entitled',
      title: 'Forbidden',
      detail: 'Save it first'
    });
    expect(error.isNotEntitled).toBe(true);
    expect(error.isUnauthorized).toBe(false);
    expect(error.message).toBe('Save it first');
  });

  it('recognizes offline and rate limit', () => {
    expect(new ApiError({ status: 0, code: 'network_error', title: 'x' }).isOffline).toBe(true);
    expect(new ApiError({ status: 429, code: 'rate_limited', title: 'x' }).isRateLimited).toBe(
      true
    );
    expect(
      new ApiError({ status: 401, code: 'invalid_credentials', title: 'x' }).isUnauthorized
    ).toBe(true);
  });
});

describe('fromProblem', () => {
  it('defaults missing fields', () => {
    const error = fromProblem({ code: 'conflict' }, 409);
    expect(error.status).toBe(409);
    expect(error.code).toBe('conflict');
    expect(error.title).toBe('Request failed');
  });
});

describe('normalizeError', () => {
  it('passes ApiError through', () => {
    const original = new ApiError({ code: 'x', title: 'X' });
    expect(normalizeError(original)).toBe(original);
  });

  it('accepts serialized core errors', () => {
    const error = normalizeError({
      status: 404,
      code: 'not_found',
      title: 'Not found',
      detail: 'nope'
    });
    expect(error).toBeInstanceOf(ApiError);
    expect(error.status).toBe(404);
  });

  it('wraps strings and unknown objects', () => {
    expect(normalizeError('boom').detail).toBe('boom');
    expect(normalizeError({ message: 'bad' }).detail).toBe('bad');
    expect(normalizeError(null).code).toBe('unknown_error');
  });
});

describe('errorMessage', () => {
  it('prefers detail then code-specific text', () => {
    expect(errorMessage(new ApiError({ detail: 'd', title: 't' }))).toBe('d');
    expect(errorMessage(new ApiError({ code: 'network_error', title: 'x' }))).toBe(
      'The server could not be reached.'
    );
    expect(errorMessage(new ApiError({ title: 'Nope' }))).toBe('Nope');
  });
});
