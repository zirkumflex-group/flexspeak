import type { UsageDay } from './usage.ts';

/** The calls the signed-in pages make. The backend serves them on this site's own address, and
 * knows the visitor by a cookie no script can read (packages/backend/src/site.rs). */

export interface Me {
  id: number;
  name: string;
  needs_name: boolean;
  email: string;
  admin: boolean;
}

export type Rarity = 'common' | 'uncommon' | 'rare' | 'mythic' | 'legendary';

export interface Can {
  id: number;
  flavour: string;
  /** Unix seconds. */
  at: number;
  rarity: Rarity;
}

export interface Usage {
  agreement?: { agreed_at: number };
  days: UsageDay[];
}

export interface OverviewDay {
  day: string;
  signups: number;
  downloads: number;
  cans: number;
  people: number;
  /** Missing on a day with fewer than `together` people. */
  totals?: Record<string, number>;
}

export interface Kind {
  what: string;
  code?: string;
  runs: number;
  computers: number;
  build?: number;
}

export interface Overview {
  at: number;
  /** Fewer people than this are never added up. */
  together: number;
  accounts: { all: number; counted: number; day: number; week: number; month: number };
  /** The last day whose usage data is all in. */
  counted_to: string;
  days: OverviewDay[];
  /** Seconds on a server by weekday, Monday first, and by hour. */
  week?: number[][];
  reports: {
    days: { day: string; crashed: number; vanished: number; troubled: number }[];
    crashes: Kind[];
    problems: Kind[];
  };
  release?: { tag: string; build: number };
}

/** What went wrong, in words for the visitor. */
export class Problem extends Error {
  readonly code: string;
  readonly status: number;

  constructor(message: string, code = '', status = 0) {
    super(message);
    this.code = code;
    this.status = status;
  }
}

export async function call<T = void>(
  method: 'GET' | 'POST' | 'DELETE',
  path: string,
  body?: unknown,
): Promise<T> {
  let answer: Response;
  try {
    answer = await fetch(path, {
      method,
      ...(body === undefined
        ? {}
        : { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
    });
  } catch {
    throw new Problem('Flexspeak’s server can’t be reached. Check your connection and try again.');
  }
  if (answer.status === 204) return undefined as T;
  const json = await answer.json().catch(() => null);
  if (answer.ok && json) return json;
  throw new Problem(
    json?.message ?? 'Flexspeak’s server has a problem right now. Try again in a minute.',
    json?.error,
    answer.status,
  );
}

/** Whom the account has blocked in the app, or nobody if it doesn't mark people. */
export async function blocked(): Promise<ReadonlySet<string>> {
  try {
    const { data } = await call<{
      data: { contacts?: { on: boolean; people: Record<string, { standing: string }> } };
    }>('GET', '/v1/settings');
    if (!data.contacts?.on) return new Set();
    return new Set(
      Object.entries(data.contacts.people).flatMap(([uid, { standing }]) =>
        standing === 'blocked' ? [uid] : [],
      ),
    );
  } catch (problem) {
    if (problem instanceof Problem && problem.status === 404) return new Set();
    throw problem;
  }
}
