import { type SyntheticEvent, useCallback, useEffect, useState } from 'react';
import { type Me, Problem, call } from '../lib/api';
import { type Options, ask, explained, owner, usable } from '../lib/passkey';
import { Horizon } from './Horizon';

type Step = { at: 'email' } | { at: 'code' } | { at: 'passkey'; ticket: string };
type Finished = { next: 'passkey'; ticket: string; has_passkey: boolean } | { next: 'signed_in'; me: Me };

/** Where the next thing is to be typed. */
const focus = (field: HTMLInputElement | null) => field?.focus({ preventScroll: true });

/** A code by email, then the account's passkey: the same way in as in the app. */
export function SignIn({ onDone }: { onDone: (me: Me) => void }) {
  const [step, go] = useState<Step>({ at: 'email' });
  const [email, setEmail] = useState('');
  const [code, setCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [sent, setSent] = useState(false);

  const tooLate = useCallback(() => {
    setCode('');
    setProblem('That took too long. Ask for a new code.');
    go({ at: 'email' });
  }, []);

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setProblem(null);
    try {
      await work();
    } catch (error) {
      setProblem(error instanceof Problem ? error.message : 'That didn’t work. Try again.');
      if (error instanceof Problem && error.code === 'expired') {
        setCode('');
        go({ at: 'email' });
      }
    } finally {
      setBusy(false);
    }
  };

  const send = (event?: SyntheticEvent) => {
    event?.preventDefault();
    void run(async () => {
      await call('POST', '/v1/login/start', { email: email.trim() });
      setCode('');
      setSent(step.at === 'code');
      go({ at: 'code' });
    });
  };

  const check = (digits: string) =>
    run(async () => {
      try {
        const answer = await call<Finished>('POST', '/v1/site/login/finish', {
          email: email.trim(),
          code: digits,
        });
        if (answer.next === 'signed_in') onDone(answer.me);
        else go({ at: 'passkey', ticket: answer.ticket });
      } catch (error) {
        setCode('');
        focus(document.querySelector('#code'));
        throw error;
      }
    });

  const type = (text: string) => {
    const digits = text.replace(/\D/g, '').slice(0, 6);
    setCode(digits);
    setSent(false);
    if (digits.length === 6 && !busy) void check(digits);
  };

  return (
    <div className="sign-in">
      {step.at === 'email' && (
        <form onSubmit={send}>
          <h1>Your stats</h1>
          <p>Sign in with the email address of your Flexspeak account. You get a code, no password.</p>
          <label htmlFor="email">Email address</label>
          <div className="line-up">
            <input
              ref={focus}
              id="email"
              type="email"
              required
              autoComplete="email"
              spellCheck={false}
              value={email}
              onChange={(event) => setEmail(event.target.value)}
              aria-describedby="problem"
            />
            <button type="submit" className="button button-main" disabled={busy}>
              {busy ? 'Sending' : 'Send code'}
            </button>
          </div>
        </form>
      )}
      {step.at === 'code' && (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            if (code.length === 6) void check(code);
          }}
        >
          <h1>Check your email</h1>
          <p>
            A code is on its way to <strong>{email.trim()}</strong>. It is good for 10 minutes.
          </p>
          <label htmlFor="code">Six digits</label>
          <div className="line-up">
            <input
              ref={focus}
              id="code"
              className="code"
              inputMode="numeric"
              autoComplete="one-time-code"
              value={code}
              onChange={(event) => type(event.target.value)}
              aria-describedby="problem"
            />
            <button type="submit" className="button button-main" disabled={busy || code.length < 6}>
              {busy ? 'Checking' : 'Sign in'}
            </button>
          </div>
          <p className="instead">
            <button type="button" className="link" onClick={() => send()} disabled={busy}>
              Send another code
            </button>
            <button
              type="button"
              className="link"
              onClick={() => {
                setProblem(null);
                go({ at: 'email' });
              }}
            >
              Use another address
            </button>
            {sent && <span role="status">Sent.</span>}
          </p>
        </form>
      )}
      {step.at === 'passkey' && <Passkey ticket={step.ticket} onDone={onDone} onExpired={tooLate} />}
      <p id="problem" className="problem" role="alert">
        {step.at !== 'passkey' && problem}
      </p>
      <Horizon />
    </div>
  );
}

type Poll = { status: 'pending' } | { status: 'done'; me: Me };

const request = (ticket: string, mode?: Options['mode']) =>
  call<Options>('POST', '/v1/passkeys/options', { ticket, mode: mode ?? null });
const poll = (ticket: string) => call<Poll>('POST', '/v1/site/login/poll', { ticket });
const page = (options: Options, ticket: string) => `https://${owner(options)}/passkey#ticket=${ticket}`;

function Passkey({
  ticket,
  onDone,
  onExpired,
}: {
  ticket: string;
  onDone: (me: Me) => void;
  onExpired: () => void;
}) {
  const [options, setOptions] = useState<Options | null>(null);
  /** The backend's own page, for a browser that can't ask here. */
  const [elsewhere, setElsewhere] = useState<string | null>(null);
  const [waiting, setWaiting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const failed = useCallback(
    (error: unknown) => {
      if (error instanceof Problem && error.code === 'expired') onExpired();
      else setProblem(error instanceof Problem ? error.message : explained(error));
    },
    [onExpired],
  );

  useEffect(() => {
    let gone = false;
    request(ticket)
      .then(async (got) => {
        const here = await usable(owner(got));
        if (gone) return;
        setOptions(got);
        if (!here) setElsewhere(page(got, ticket));
      })
      .catch((error) => !gone && failed(error));
    return () => {
      gone = true;
    };
  }, [ticket, failed]);

  useEffect(() => {
    if (!waiting) return;
    const timer = setInterval(async () => {
      try {
        const answer = await poll(ticket);
        if (answer.status === 'done') onDone(answer.me);
      } catch (error) {
        setWaiting(false);
        failed(error);
      }
    }, 2000);
    return () => clearInterval(timer);
  }, [waiting, ticket, onDone, failed]);

  /** The backend's options are good for one try, so another one starts with new ones. */
  const renew = async (mode?: Options['mode']) => {
    try {
      setOptions(await request(ticket, mode));
    } catch (error) {
      failed(error);
    }
  };

  const confirm = async () => {
    if (!options) return renew();
    setBusy(true);
    setProblem(null);
    try {
      const credential = await ask(options);
      await call('POST', '/v1/passkeys/finish', { ticket, credential });
      const answer = await poll(ticket);
      if (answer.status === 'done') onDone(answer.me);
    } catch (error) {
      if ((error as Error)?.name === 'SecurityError') {
        setElsewhere(page(options, ticket));
      } else {
        failed(error);
        await renew(options.mode);
      }
    }
    setBusy(false);
  };

  const create = options?.mode === 'create';
  const button = create ? 'Create passkey' : 'Use passkey';
  return (
    <div>
      <h1>{create ? 'Create a passkey' : 'Now your passkey'}</h1>
      <p>
        {create
          ? 'It signs you in to Flexspeak from now on, with your fingerprint, face or PIN.'
          : 'Your fingerprint, face or PIN, as you use it for Flexspeak.'}
        {elsewhere && ' Your browser does this on a page of its own.'}
      </p>
      {elsewhere ? (
        <a
          className="button button-main"
          href={elsewhere}
          target="_blank"
          rel="noopener"
          onClick={() => setWaiting(true)}
        >
          {button}
        </a>
      ) : (
        <button
          type="button"
          className="button button-main"
          disabled={busy || (!options && !problem)}
          onClick={confirm}
        >
          {button}
        </button>
      )}
      {waiting && <p role="status">Waiting for the other page. This one goes on by itself.</p>}
      {options?.other && !elsewhere && (
        <p className="instead">
          <button type="button" className="link" disabled={busy} onClick={() => renew(options.other)}>
            {options.other === 'create' ? 'I lost it, create a new one' : 'Use the one I have'}
          </button>
        </p>
      )}
      <p className="problem" role="alert">
        {problem}
      </p>
    </div>
  );
}
