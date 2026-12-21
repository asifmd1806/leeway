// The commit graph's lanes: which column each commit sits in and the lines each row draws, for commits listed
// children first (as `git log --topo-order` lists them).
//
// A commit takes the lane that expects it (the leftmost, when several do: the others end in its dot), or the first
// free lane. Its first parent carries on down its lane; each further parent (a merge) goes to the lane that already
// expects it, or takes a free one. Every row carries every line that crosses it, so each row draws on its own.

export type Y = 0 | 1 | 2; // the row's top edge, its dot's middle, its bottom edge

export interface Seg {
  from: number;
  fromY: Y;
  to: number;
  toY: Y;
}

export interface GraphRow {
  lane: number;
  segs: Seg[];
  merge: boolean;
}

export function layout(commits: { commit: string; parents: string[] }[]): { rows: GraphRow[]; width: number } {
  const lanes: (string | null)[] = [];
  const rows: GraphRow[] = [];
  let width = 1;
  for (const c of commits) {
    let lane = lanes.indexOf(c.commit);
    const fromAbove = lane >= 0;
    if (lane < 0) {
      lane = lanes.indexOf(null);
      if (lane < 0) {
        lane = lanes.length;
        lanes.push(null);
      }
    }
    const segs: Seg[] = [];
    lanes.forEach((t, j) => {
      if (t === null || j === lane) return;
      if (t === c.commit) {
        segs.push({ from: j, fromY: 0, to: lane, toY: 1 });
        lanes[j] = null;
      } else segs.push({ from: j, fromY: 0, to: j, toY: 2 });
    });
    if (fromAbove) segs.push({ from: lane, fromY: 0, to: lane, toY: 1 });
    const [first, ...rest] = c.parents;
    lanes[lane] = first ?? null;
    if (first) segs.push({ from: lane, fromY: 1, to: lane, toY: 2 });
    for (const p of rest) {
      let k = lanes.indexOf(p);
      if (k < 0) {
        k = lanes.indexOf(null);
        if (k < 0) {
          k = lanes.length;
          lanes.push(p);
        } else lanes[k] = p;
      }
      segs.push({ from: lane, fromY: 1, to: k, toY: 2 });
    }
    width = Math.max(width, lanes.length, lane + 1);
    while (lanes.length && lanes[lanes.length - 1] === null) lanes.pop();
    rows.push({ lane, segs, merge: c.parents.length > 1 });
  }
  return { rows, width };
}
