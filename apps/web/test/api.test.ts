import { afterEach, describe, expect, it, vi } from 'vitest';
import { Problem, blocked, call } from '../src/lib/api';

const answers = (status: number, body?: unknown) =>
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response(body === undefined ? null : JSON.stringify(body), { status })),
  );

afterEach(() => vi.unstubAllGlobals());

const failure = (promise: Promise<unknown>) =>
  promise.then(
    () => null,
    (problem: Problem) => problem,
  );

describe('a call', () => {
  it('gives back what the backend answers', async () => {
    answers(200, { name: 'Jan' });
    expect(await call('GET', '/v1/site/me')).toEqual({ name: 'Jan' });
    answers(204);
    expect(await call('POST', '/v1/login/start', { email: 'a@example.com' })).toBeUndefined();
    expect(fetch).toHaveBeenCalledWith('/v1/login/start', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: '{"email":"a@example.com"}',
    });
  });

  it('fails in the backend’s words, or in ones of its own', async () => {
    answers(401, { error: 'wrong_code', message: 'That code is wrong.', tries_left: 4 });
    expect(await failure(call('GET', '/'))).toMatchObject({
      message: 'That code is wrong.',
      code: 'wrong_code',
      status: 401,
    });
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response('<h1>Bad gateway</h1>', { status: 502 })),
    );
    expect(await failure(call('GET', '/'))).toMatchObject({
      message: expect.stringContaining('has a problem'),
      status: 502,
    });
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => Promise.reject(new TypeError('offline'))),
    );
    expect(await failure(call('GET', '/'))).toMatchObject({
      message: expect.stringContaining('can’t be reached'),
      status: 0,
    });
  });
});

describe('blocked people', () => {
  const people = { greg: { standing: 'blocked', name: 'Greg' }, mara: { standing: 'friend', name: 'Mara' } };

  it('count only while the app marks people', async () => {
    answers(200, { version: 1, data: { contacts: { on: true, people } } });
    expect(await blocked()).toEqual(new Set(['greg']));
    answers(200, { version: 1, data: { contacts: { on: false, people } } });
    expect(await blocked()).toEqual(new Set());
    answers(200, { version: 1, data: {} });
    expect(await blocked()).toEqual(new Set());
  });

  it('are none without saved settings, but another failure is one', async () => {
    answers(404, { error: 'not_found', message: 'None.' });
    expect(await blocked()).toEqual(new Set());
    answers(429, { error: 'slow_down', message: 'Too often.' });
    expect(await failure(blocked())).toMatchObject({ status: 429 });
  });
});
