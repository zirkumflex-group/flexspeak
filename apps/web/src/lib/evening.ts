import type { Stage } from './stage';

/** Takes the pinned window through its steps as the page scrolls. */
export function evening(section: HTMLElement, stage: Stage) {
  const pin = section.querySelector<HTMLElement>('.pin')!;
  const steps = [...section.querySelectorAll<HTMLElement>('ol > li')];
  const wide = matchMedia('(min-width: 900px) and (min-height: 560px)');
  let asked = false;

  /** How far the page can scroll while the window stays, and where that begins. */
  const way = () => {
    const top =
      section.getBoundingClientRect().top + scrollY - Number.parseFloat(getComputedStyle(pin).top || '0');
    return { top, length: section.offsetHeight - pin.offsetHeight };
  };

  const update = () => {
    asked = false;
    if (!wide.matches) {
      stage.show(0);
      return;
    }
    const { top, length } = way();
    const at = Math.min(0.9999, Math.max(0, (scrollY - top) / length)) * steps.length;
    const step = Math.floor(at);
    stage.show(step);
    steps.forEach((item, i) => {
      item.classList.toggle('on', i === step);
      item.style.setProperty('--done', String(Math.min(1, Math.max(0, at - i))));
      const button = item.querySelector('button')!;
      if (i === step) button.setAttribute('aria-current', 'step');
      else button.removeAttribute('aria-current');
    });
  };

  const ask = () => {
    if (!asked) requestAnimationFrame(update);
    asked = true;
  };

  steps.forEach((item, i) =>
    item.querySelector('button')!.addEventListener('click', () => {
      if (!wide.matches) return;
      const { top, length } = way();
      const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
      scrollTo({ top: top + ((i + 0.12) * length) / steps.length, behavior: calm ? 'auto' : 'smooth' });
    }),
  );

  section.classList.add('moves');
  addEventListener('scroll', ask, { passive: true });
  addEventListener('resize', ask);
  update();
}
