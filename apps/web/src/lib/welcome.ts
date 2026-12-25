import { type Numbers, about, sentences } from './numbers.ts';

/** What the front page asks the backend for: the newest build, and how much Flexspeak is used.
 * Without an answer the page is complete as it is. */
export async function welcome() {
  let numbers: Numbers;
  try {
    const answer = await fetch('/v1/site/numbers');
    if (!answer.ok) return;
    numbers = await answer.json();
  } catch {
    return;
  }
  const { release } = numbers;
  if (release) {
    for (const line of document.querySelectorAll('[data-release]'))
      line.textContent = `Free, for 64-bit Windows. ${about(release)}.`;
  }
  const place = document.querySelector<HTMLElement>('[data-numbers]');
  const said = sentences(numbers);
  if (!place || !said.length) return;
  place.querySelector('p')!.replaceChildren(
    ...said.flatMap((sentence, i) => [
      ...(i ? [' '] : []),
      ...sentence.map(([text, number]) => {
        if (!number) return text;
        const strong = document.createElement('strong');
        strong.textContent = text;
        return strong;
      }),
    ]),
  );
  place.hidden = false;
}
