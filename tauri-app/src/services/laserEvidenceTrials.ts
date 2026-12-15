import { correlate, type Marker } from './laserEvidenceCorrelation';
import type { Frame } from './laserEvidenceFrames';

export const tasks = ['refresh', 'width', 'position', 'waitStop', 'pause', 'recovery', 'focus', 'source', 'accessory'] as const;
export type Task = typeof tasks[number];
export const phases = ['a', 'a2', 'b', 'b2'] as const;
export type Phase = typeof phases[number];
export type Trial = {
  task: Task; phase: Phase; source: 'export' | 'log' | 'usb';
  markers?: Marker[]; markersLimited?: boolean;
  frames: Frame[];
};
export const geometry = (task: Task) => task === 'width' || task === 'position';
export const isControl = (phase: Phase) => phase === 'a' || phase === 'a2';
export const limit = 2 * 1024 * 1024;

export function addTrial(current: Trial[], trial: Trial) {
  const keep = current.filter((t) => t.task !== trial.task || t.phase !== trial.phase);
  if (keep.some((t) => t.task === trial.task && t.source !== trial.source)) throw new Error('source');
  const result = [...keep, trial];
  const frames = result.flatMap((t) => t.frames);
  if (!trial.frames.length || frames.length > 8192 || frames.reduce((n, f) => n + f.hex.length / 2, 0) > limit) throw new Error('size');
  return result;
}

const pattern = (f: Frame) => [f.direction, f.endpoint, f.channel, f.protocol, f.hex].join('/');
const shape = (f: Frame) => [f.direction, f.endpoint, f.channel, f.protocol, f.hex.length].join('/');
const byPattern = (frames: Frame[]) => new Set(frames.map(pattern));

// Keep the exact changed offsets only when both controls agree and both examples agree.
// Unequal lengths cannot be compared by index. No command semantics are inferred.
function changes(a: Frame, a2: Frame, b: Frame, b2: Frame) {
  if ([a2,b,b2].some((f) => shape(f) !== shape(a))) return undefined;
  let stable = 0, variable = 0;
  const offsets: number[] = [];
  for (let i = 0; i < a.hex.length; i += 2) {
    if (a.hex.slice(i,i+2) !== a2.hex.slice(i,i+2) || b.hex.slice(i,i+2) !== b2.hex.slice(i,i+2)) variable++;
    else if (a.hex.slice(i,i+2) !== b.hex.slice(i,i+2)) {
      stable++;
      if (offsets.length < 64) offsets.push(i / 2);
    }
  }
  return { stable, variable, offsets, truncated: stable > offsets.length };
}

export function contrast(trials: Trial[], task: Task, background: Frame[] = []) {
  const known = new Set(background.map((f) => f.direction + '/' + f.hex));
  const get = (phase: Phase) => trials.find((v) => v.task === task && v.phase === phase)?.frames ?? [];
  const a = get('a'), a2 = get('a2'), b = get('b'), b2 = get('b2');
  const missing = phases.filter((phase) => !get(phase).length);
  const controls = byPattern([...a,...a2]);
  const second = byPattern(b2);
  const first = byPattern(b);
  const complete = missing.length === 0;
  const newIds = new Set([...first].filter((key) => !controls.has(key)));
  const repeated = complete ? [...newIds].filter((key) => second.has(key)) : [];
  const reference = new Map<string, number>();
  const repeat = new Map<string, number>();
  b.forEach((f,i) => { if (!reference.has(pattern(f))) reference.set(pattern(f),i); });
  b2.forEach((f,i) => { if (!repeat.has(pattern(f))) repeat.set(pattern(f),i); });
  const classify = (key: string) => {
    const frame = b[reference.get(key)!];
    return known.has(frame.direction + '/' + frame.hex);
  };
  const outsideBackground = repeated.filter((key) => !classify(key));
  const evidence = [...outsideBackground, ...repeated.filter(classify)].slice(0,64).map((key) => {
    const index = reference.get(key)!;
    const frame = b[index];
    return { index, alsoInBackground: known.size ? classify(key) : null, repeatIndex: repeat.get(key)!, us: frame.us, direction: frame.direction, bytes: frame.hex.length / 2 };
  });
  // Compare one representative per shape only if that shape has a single distinct value in each trial.
  function representatives(frames: Frame[]) {
    const map = new Map<string,Frame | null>();
    for (const f of frames) {
      const k = shape(f);
      if (!map.has(k)) map.set(k, f);
      else if (map.get(k)?.hex !== f.hex) map.set(k, null);
    }
    return map;
  }
  const offsets = [];
  let ambiguous = 0;
  if (complete) {
    const [left, again, right, twice] = [a,a2,b,b2].map(representatives);
    for (const [k, frame] of left) {
      const control = again.get(k), changed = right.get(k), repeatedFrame = twice.get(k);
      if (!frame || !control || !changed || !repeatedFrame) { ambiguous++; continue; }
      const result = changes(frame, control, changed, repeatedFrame);
      if (result && (result.stable || result.variable) && offsets.length < 64) {
        offsets.push({ direction: frame.direction, bytes: frame.hex.length / 2, channel: frame.channel,
          endpoint: frame.endpoint, ...result });
      }
    }
  }
  const sizes = phases.map((phase) => get(phase).reduce((n, f) => n + f.hex.length / 2, 0));
  const timelines = (['a','b'] as const).flatMap((phase) => {
    const first = trials.find(t => t.task === task && t.phase === phase);
    const repeat = trials.find(t => t.task === task && t.phase === phase + '2');
    if (!first?.markers && !repeat?.markers) return [];
    return [{ phase, ...correlate({ ...first, repeat }, background) }];
  });
  const comparable = complete && (!geometry(task) || new Set(sizes).size === 1);
  return {
    timelines: timelines.length ? timelines : undefined, task, complete, missing, comparable, sizes,
    plannedGeometryMm: geometry(task) ? {
      page: [60,40], control: { x:10, y:10, width:20, height:10 },
      changed: { x:task === 'position' ? 15 : 10, y:10, width:task === 'width' ? 30 : 20, height:10 },
    } : undefined, counts: phases.map((p) => get(p).length),
    controlPatterns: controls.size, newPatterns: a.length && b.length ? newIds.size : null,
    repeatedPatterns: complete ? repeated.length : null, evidence, offsets, ambiguous,
    outsideBackground: complete && known.size ? outsideBackground.length : null,
    evidenceTruncated: repeated.length > evidence.length,
    independentRepeatsVerified: false, causalMeaningVerified: false,
  };
}

export function studies(trials: Trial[] = [], background: Frame[] = []) {
  return tasks.filter((k) => trials.some((t) => t.task === k)).map((k) => contrast(trials,k,geometry(k) ? [] : background));
}

// Never request a new live operation for archive-only tasks.
export function suggestTrial(rows: Trial[], usb: boolean, skipped: Task[]): Task | undefined {
  const started = [...new Set(rows.map((x) => x.task))];
  const sequence: Task[] = [...started, ...(usb ? ['refresh' as const] : []), 'width', 'position'];
  return sequence.find((k) => !skipped.includes(k)
    && phases.some((p) => !rows.some((x) => x.task === k && x.phase === p)));
}

export function reuseControls(rows: Trial[], task: Task) {
  const other = task === 'width' ? 'position' : 'width';
  const controls = rows.filter((r) => r.task === other && r.source === 'export' && isControl(r.phase));
  if (!geometry(task) || controls.length !== 2 || rows.some((r) => r.task === task)) return rows;
  return controls.reduce((all, r) => addTrial(all, { ...r, task }), rows);
}
