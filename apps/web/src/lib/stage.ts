import { type Art, letters } from '../art/kit';

/** Plays the pictures behind the app's window, and lets what they show light the page. */

const ARTS: Record<string, () => Promise<Art>> = {
  ridge: async () => (await import('../art/ridge')).ridge(),
  drive: async () => (await import('../art/drive')).drive(),
  islands: async () => (await import('../art/islands')).islands(),
  pixels: async () => (await import('../art/pixels')).pixels(),
};

type Place = [number, number, number, number];

const calm = matchMedia('(prefers-reduced-motion: reduce)');

class Stream {
  readonly canvas = document.createElement('canvas');
  #pen = this.canvas.getContext('2d', { alpha: false })!;
  #art: Art | undefined;
  #loading = false;
  place: Place | null = null;

  constructor(readonly box: HTMLElement) {
    this.canvas.setAttribute('aria-hidden', 'true');
    this.canvas.style.cssText = 'opacity:0;transition:opacity .4s';
  }

  /** As many dots as it covers, but no more than a stream would have. */
  fit() {
    if (!this.#art) return;
    const wanted = Math.min(1440, Math.round(this.box.clientWidth * Math.min(devicePixelRatio, 2)));
    const width = Math.max(320, wanted);
    const height = Math.round((width * this.#art.height) / this.#art.width);
    // Not for every pixel while the window is being dragged larger.
    if (this.canvas.height !== 150 && Math.abs(this.canvas.width - width) < 40) return;
    Object.assign(this.canvas, { width, height });
  }

  draw(t: number) {
    const art = this.#art;
    if (!art) {
      if (!this.#loading) void this.#load();
      return;
    }
    const scale = this.canvas.width / art.width;
    this.#pen.setTransform(scale, 0, 0, scale, 0, 0);
    art.draw(this.#pen, art.still + t);
    if (!this.canvas.parentElement) {
      this.box.append(this.canvas);
      requestAnimationFrame(() => (this.canvas.style.opacity = '1'));
    }
  }

  /** The newest frame, or the still picture until there is one. */
  get picture(): CanvasImageSource | null {
    if (this.canvas.parentElement) return this.canvas;
    const still = this.box.querySelector('img');
    return still?.complete && still.naturalWidth > 1 ? still : null;
  }

  async #load() {
    this.#loading = true;
    letters.family = getComputedStyle(document.body).fontFamily;
    this.#art = await ARTS[this.box.dataset.art!]!();
    this.fit();
  }
}

export class Stage {
  readonly #streams: Stream[];
  readonly #shots: HTMLElement[];
  readonly #steps: Place[][];
  readonly #light: HTMLCanvasElement;
  #step = 0;
  #seen = false;
  #frames = 0;

  constructor(readonly root: HTMLElement) {
    this.#steps = JSON.parse(root.dataset.places!);
    this.#streams = [...root.querySelectorAll<HTMLElement>('.stream')].map((box) => new Stream(box));
    this.#shots = [...root.querySelectorAll<HTMLElement>('.shot')];
    this.#light = root.querySelector('.glow')!;
    this.#place();
    new IntersectionObserver(
      ([entry]) => {
        this.#seen = entry!.isIntersecting;
        if (this.#seen) play(this);
      },
      { rootMargin: '80px' },
    ).observe(root);
    new ResizeObserver(() => this.#streams.forEach((stream) => stream.fit())).observe(root);
  }

  get running() {
    return this.#seen && !calm.matches;
  }

  show(step: number) {
    if (step === this.#step) return;
    this.#step = step;
    this.#shots.forEach((shot, i) => shot.classList.toggle('on', i === step));
    this.#place();
    if (calm.matches) this.#shine();
  }

  #place() {
    this.#streams.forEach((stream, i) => {
      const place = this.#steps[this.#step]![i] ?? null;
      stream.place = place;
      stream.box.style.opacity = place ? '1' : '0';
      if (!place) return;
      const [x, y, w, h] = place;
      Object.assign(stream.box.style, { left: `${x}%`, top: `${y}%`, width: `${w}%`, height: `${h}%` });
    });
  }

  draw(t: number) {
    for (const stream of this.#streams) if (stream.place) stream.draw(t);
    if (this.#frames++ % 5 === 0) this.#shine();
  }

  /** The room takes the colours of what is on, very small and then blurred by the page. */
  #shine() {
    const pen = this.#light.getContext('2d')!;
    const { width, height } = this.#light;
    pen.clearRect(0, 0, width, height);
    let lit = false;
    for (const { place, picture } of this.#streams) {
      if (!place || !picture) continue;
      const [x, y, w, h] = place;
      pen.drawImage(picture, (x * width) / 100, (y * height) / 100, (w * width) / 100, (h * height) / 100);
      lit = true;
    }
    if (lit) this.#light.classList.add('on');
  }

  /** For those who asked for less motion: the light of the still pictures. */
  rest() {
    for (const { box } of this.#streams) {
      const still = box.querySelector('img')!;
      if (still.complete) this.#shine();
      else still.addEventListener('load', () => this.#shine(), { once: true });
    }
  }
}

const playing = new Set<Stage>();
let clock = 0;
let last = 0;
let ticking = false;

function play(stage: Stage) {
  if (calm.matches) {
    stage.rest();
    return;
  }
  playing.add(stage);
  if (ticking) return;
  ticking = true;
  last = performance.now();
  requestAnimationFrame(tick);
}

function tick(now: number) {
  for (const stage of playing) if (!stage.running) playing.delete(stage);
  if (!playing.size) {
    ticking = false;
    return;
  }
  requestAnimationFrame(tick);
  // About 60 pictures a second, on faster screens too.
  if (now - last < 13) return;
  clock += Math.min(0.1, (now - last) / 1000);
  last = now;
  for (const stage of playing) stage.draw(clock);
}

/** Every window on the page, in order. */
export const stages = () =>
  [...document.querySelectorAll<HTMLElement>('[data-window]')].map((root) => new Stage(root));
