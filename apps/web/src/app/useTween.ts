import { useEffect, useRef, useState } from 'react';

const TIME = 520;

/** `target`, reached from what was shown before, or from 0 if there is another number of them. */
export function useTween(target: number[]) {
  const [calm] = useState(() => matchMedia('(prefers-reduced-motion: reduce)').matches);
  const [shown, setShown] = useState<number[]>([]);
  const last = useRef<number[]>([]);
  useEffect(() => {
    if (calm) return;
    const from = last.current.length === target.length ? last.current : target.map(() => 0);
    const start = performance.now();
    let frame = requestAnimationFrame(function step(now) {
      const t = Math.min(1, Math.max(0, (now - start) / TIME));
      const eased = 1 - (1 - t) ** 4;
      last.current = target.map((value, i) => from[i]! + (value - from[i]!) * eased);
      setShown(last.current);
      if (t < 1) frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  }, [target, calm]);
  if (calm) return target;
  return shown.length === target.length ? shown : target.map(() => 0);
}
