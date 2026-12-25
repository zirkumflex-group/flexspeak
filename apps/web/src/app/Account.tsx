import { type ReactNode, useCallback, useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { type Me, type Problem, call } from '../lib/api';
import { SignIn } from './SignIn';
import { useAnswer } from './useAnswer';

const whoIsThere = () =>
  call<Me>('GET', '/v1/site/me').catch((problem: Problem) => {
    if (problem.status === 401) return null;
    throw problem;
  });

/** Asks who is there, and shows the page only to them. */
export function Account({
  page,
  children,
}: {
  page: 'stats' | 'admin';
  children: (me: Me, out: () => void) => ReactNode;
}) {
  const { answer, problem, again } = useAnswer(whoIsThere);
  /** Whoever signed in on this page, or null once the session is over. */
  const [now, setNow] = useState<Me | null>();
  /** Why signing out failed, which must not look as if it had worked. */
  const [stuck, setStuck] = useState<string>();
  const out = useCallback(() => setNow(null), []);

  const leave = () =>
    call('DELETE', '/v1/site/session').then(
      () => location.assign('/'),
      (problem: Problem) => setStuck(problem.message),
    );

  const me = now === undefined ? answer : now;
  if (stuck) return <Broken words={`You are still signed in. ${stuck}`} again={leave} />;
  if (me === null) return <SignIn onDone={setNow} />;
  if (!me) return problem ? <Broken words={problem.message} again={again} /> : <Waiting />;
  return (
    <>
      <InHeader>
        {me.admin && (
          <a href="/admin/" className="nav-link" aria-current={page === 'admin' ? 'page' : undefined}>
            Everyone
          </a>
        )}
        <button type="button" className="nav-link" onClick={leave}>
          Sign out
        </button>
      </InHeader>
      {children(me, out)}
    </>
  );
}

/** Never on the server: only someone who is signed in gets this far. */
const InHeader = ({ children }: { children: ReactNode }) =>
  createPortal(children, document.getElementById('account')!);

/** What a signed-in page asks for before it shows anything. */
export function Asked<T>({
  ask,
  out,
  children,
}: {
  ask: () => Promise<T>;
  out: () => void;
  children: (answer: T) => ReactNode;
}) {
  const { answer, problem, again } = useAnswer(ask);
  const over = problem?.status === 401;
  useEffect(() => {
    if (over) out();
  }, [over, out]);
  if (answer !== undefined) return children(answer);
  return problem && !over ? <Broken words={problem.message} again={again} /> : <Waiting />;
}

/** Says nothing for the first moment, so a quick answer doesn't flash. */
const Waiting = () => (
  <p className="waiting" role="status">
    One moment
  </p>
);

const Broken = ({ words, again }: { words: string; again: () => void }) => (
  <div className="broken" role="alert">
    <p>{words}</p>
    <button type="button" className="button" onClick={again}>
      Try again
    </button>
  </div>
);
