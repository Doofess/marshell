/**
 * The clock behind the pulse of a calling row and rail item (#801). A CSS animation painted every frame of the display, at
 * 175 a second on a fast one, whatever its easing; this one writes `--pulse-at`, 0 at the faint end and 1 at the top, and
 * motion.css mixes the fill from it. It paints only rows in sight, and runs no timer while nothing may move.
 */
export const PAINTS_PER_SECOND = 30;
/** One breath, as `--dur-needs-you` has it. */
export const BREATH_MS = 2000;

type Pulsing = Element & ElementCSSInlineStyle;
type Heard = { addEventListener(type: string, listener: () => void): void };

/** What the clock needs of the window. */
export type PulseHost = {
  document: Heard & { visibilityState: string; documentElement: HTMLElement };
  matchMedia(query: string): Heard & { matches: boolean };
  setInterval(tick: () => void, ms: number): number;
  clearInterval(id: number): void;
  MutationObserver: typeof MutationObserver;
  IntersectionObserver: typeof IntersectionObserver;
};

/** Where a breath is now, easing in and out. Read from the time alone, so every row breathes in step. */
const breath = () => ((1 - Math.cos((2 * Math.PI * (Date.now() % BREATH_MS)) / BREATH_MS)) / 2).toFixed(3);

/** One clock for a window. The function it returns makes an element pulse, until the one that returns is called. */
export function createPulseClock(host: PulseHost): (element: Pulsing) => () => void {
  const rows = new Map<Element, { element: Pulsing; inSight: boolean }>();
  const media = [host.matchMedia("(prefers-reduced-motion: reduce)"), host.matchMedia("(forced-colors: active)")];
  let timer: number | undefined;
  const still = () => host.document.visibilityState === "hidden" || media.some((m) => m.matches) || host.document.documentElement.dataset.motion === "reduce";
  const paint = (element: Pulsing) => {
    const at = breath();
    if (element.style.getPropertyValue("--pulse-at") !== at) element.style.setProperty("--pulse-at", at);
  };
  const tick = () => rows.forEach(({ element, inSight }) => inSight && paint(element));
  /** Starts or stops the timer for what is true now; a row left without it shows the steady fill. */
  const settle = () => {
    const quiet = still();
    if (quiet) rows.forEach(({ element }) => element.style.removeProperty("--pulse-at"));
    const run = !quiet && [...rows.values()].some((row) => row.inSight);
    if (run) {
      tick();
      timer ??= host.setInterval(tick, 1000 / PAINTS_PER_SECOND);
    } else if (timer !== undefined) {
      host.clearInterval(timer);
      timer = undefined;
    }
  };

  const sight = new host.IntersectionObserver((entries) => {
    for (const { target, isIntersecting } of entries) {
      const row = rows.get(target);
      if (row) row.inSight = isIntersecting;
    }
    settle();
  });
  for (const query of media) query.addEventListener("change", settle);
  host.document.addEventListener("visibilitychange", settle);
  new host.MutationObserver(settle).observe(host.document.documentElement, { attributes: true, attributeFilter: ["data-motion"] });

  return (element) => {
    rows.set(element, { element, inSight: false });
    // At once, so a row that starts to pulse never shows the top of the breath for a frame first.
    if (!still()) paint(element);
    sight.observe(element);
    return () => {
      sight.unobserve(element);
      rows.delete(element);
      element.style.removeProperty("--pulse-at");
      settle();
    };
  };
}

let clock: ((element: Pulsing) => () => void) | undefined;

/**
 * The `ref` of a row or rail item while it pulses. One function, so React neither detaches nor attaches it between renders. It
 * returns how to stop, so React never calls it with null.
 */
export const pulseRef = (element: HTMLElement | null): (() => void) | undefined => (element ? (clock ??= createPulseClock(window))(element) : undefined);
