import { count } from './format.ts';

/** What `GET /v1/site/numbers` gives anyone. A number too small to say anything is missing. */
export interface Numbers {
  people?: number;
  hours?: number;
  cans?: number;
  builds?: number;
  release?: Release;
}

export interface Release {
  tag: string;
  build: number;
  at?: string;
  bytes?: number;
}

/** A piece of a sentence, and whether it is one of its numbers. */
export type Piece = [text: string, number?: true];

/** The numbers there are, as sentences. None if there are none. */
export function sentences({ people, hours, cans, builds }: Numbers): Piece[][] {
  const said: Piece[][] = [];
  if (people && hours)
    said.push([
      [`${count(people)}+`, true],
      [' people have spent '],
      [`${count(hours)}+`, true],
      [' hours on Flexspeak.'],
    ]);
  else if (people) said.push([[`${count(people)}+`, true], [' people use Flexspeak.']]);
  else if (hours) said.push([[`${count(hours)}+`, true], [' hours have been spent on Flexspeak.']]);

  const opened: Piece[] = cans ? [[count(cans), true], [` ${cans === 1 ? 'can' : 'cans'} opened`]] : [];
  const built: Piece[] = builds
    ? [[count(builds), true], [` ${builds === 1 ? 'build' : 'builds'} released since October 2026`]]
    : [];
  if (cans || builds)
    said.push([...opened, ...((cans && builds ? [[' and ']] : []) as Piece[]), ...built, ['.']]);
  return said;
}

const day = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'long' });

/** `Build 181 from 25 December, 43 MB` */
export function about({ build, at, bytes }: Release) {
  const from = at ? ` from ${day.format(new Date(at))}` : '';
  const size = bytes ? `, ${Math.round(bytes / 1e6)} MB` : '';
  return `Build ${build}${from}${size}`;
}
