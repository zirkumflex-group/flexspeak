import { useCallback, useEffect, useState } from 'react';
import type { Problem } from '../lib/api';

/** What `ask` answers. It is asked again on `again`, and for another `ask`. */
export function useAnswer<T>(ask: () => Promise<T>) {
  const [state, setState] = useState<{ answer?: T; problem?: Problem }>({});
  const [turn, setTurn] = useState(0);
  useEffect(() => {
    let gone = false;
    ask().then(
      (answer) => !gone && setState({ answer }),
      (problem: Problem) => !gone && setState({ problem }),
    );
    return () => {
      gone = true;
    };
  }, [ask, turn]);
  const again = useCallback(() => {
    setState({});
    setTurn((n) => n + 1);
  }, []);
  return { ...state, again };
}
