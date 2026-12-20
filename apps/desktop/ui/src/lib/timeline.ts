// The Edit panel's timeline sums (components/studio/EditView.tsx): times in microseconds, places in pixels.

export const US = 1_000_000;

// "0:58", "1:02:03", or with tenths ("0:58.4") for the playhead.
export function clock(us: number, tenths = false): string {
  const t = Math.max(0, us) / US;
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  const s = Math.floor(t % 60);
  const pad = (n: number) => String(n).padStart(2, "0");
  const base = h ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
  return tenths ? `${base}.${Math.floor((t * 10) % 10)}` : base;
}

// "16:9" from a frame's size, or "1920×1080" when it is no common shape.
export function shape(width: number, height: number): string {
  if (!width || !height) return "";
  const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a);
  const g = gcd(width, height);
  const [w, h] = [width / g, height / g];
  return w <= 32 && h <= 32 ? `${w}:${h}` : `${width}×${height}`;
}

// The nearest of `marks` within `px` pixels of `time` at `perUs` pixels a microsecond, or `time` when none is.
export function snap(time: number, marks: number[], perUs: number, px = 8): number {
  let best = time;
  let gap = px / perUs;
  for (const m of marks) {
    const d = Math.abs(m - time);
    if (d <= gap) {
      gap = d;
      best = m;
    }
  }
  return best;
}

// How far to move a clip running `start` to `start + length` so one of its edges lands on a mark: the snapped
// offset, or `0` when no mark is near either edge.
export function snapSpan(start: number, length: number, marks: number[], perUs: number, px = 8): number {
  const a = snap(start, marks, perUs, px) - start;
  const b = snap(start + length, marks, perUs, px) - (start + length);
  if (a && b) return Math.abs(a) <= Math.abs(b) ? a : b;
  return a || b;
}

// Ticks for a ruler `width` pixels wide at `perUs` pixels a microsecond: a step of 1, 2, 5, 10, 15, 30 or 60
// seconds (or whole minutes after that) that leaves at least `gap` pixels between labels.
export function tickStep(perUs: number, gap = 70): number {
  const steps = [0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600];
  for (const s of steps) if (s * US * perUs >= gap) return s * US;
  return 3600 * US;
}

// Pixels a microsecond that fit `duration` into `width` pixels, kept between a frame of 60 and an hour.
export function fit(duration: number, width: number): number {
  const d = Math.max(duration, 5 * US);
  return Math.min(Math.max(width / d, width / (3600 * US)), 60 / US);
}

export interface Span {
  id: string;
  lane: string;
  start: number;
  duration: number;
}

// Where a drag of `dragged` by `dt` and `dl` lanes sends each of `picked`: each keeps its length, starts no earlier
// than 0, and changes lane only when the lane `dl` away has the same kind (else it stays on its own).
export function moved(
  picked: Span[],
  dt: number,
  dl: number,
  lanes: { id: string; kind: string }[],
): { clip: string; lane: string; start: number }[] {
  const lowest = Math.min(...picked.map((p) => p.start));
  const shift = Math.max(dt, -lowest);
  return picked.map((p) => {
    const at = lanes.findIndex((l) => l.id === p.lane);
    const to = lanes[at + dl];
    const lane = dl && to && at >= 0 && to.kind === lanes[at].kind ? to.id : p.lane;
    return { clip: p.id, lane, start: Math.round(p.start + shift) };
  });
}
