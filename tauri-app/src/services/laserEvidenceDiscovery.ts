import type { Settings, Feature, Supplement } from './laserEvidenceAnalysis';
import type { Frame } from './laserEvidenceFrames';

export type Candidate = { role: string; bytes: number; sha256: string; format: string; privateBase64?: string };
export function binaries(settings?: Settings[]): Candidate[] {
  return (settings ?? []).flatMap((r) => Array.isArray(r.fields.binaryCandidates) ? r.fields.binaryCandidates : []);
}

export function privateSettings(settings?: Settings[], allowed: string[] = []) {
  return settings?.map((r) => {
    if (!Array.isArray(r.fields.binaryCandidates)) return r;
    const items = binaries([r]).map(({ privateBase64, ...summary }) =>
      allowed.includes(summary.sha256) ? { ...summary, privateBase64 } : summary);
    return { ...r, fields: { ...r.fields, binaryCandidates: items } };
  });
}

// Names are only local hints. No source path or project title is retained.
export function sampleFeature(name: string): Feature {
  const lower = name.toLowerCase();
  if (/focus|height|lift/.test(lower)) return 'focus';
  if (/source|fiber|diode|power|pulse|frequency/.test(lower)) return 'sources';
  if (/rotary|roller/.test(lower)) return 'rotary';
  if (/calib|position|rectangle|geometry|size|lens|width|grid/.test(lower)) return 'coordinates';
  if (/fault|error|recovery/.test(lower)) return 'faults';
  if (/pause|stop|wait|status|connect|start|idle/.test(lower)) return 'controls';
  return 'jobFormat';
}

export function addSamples(previous: Supplement[], additions: Supplement[]) {
  const combined = [...previous];
  for (const item of additions) {
    const same = (f: Frame, g: Frame) => f.direction === g.direction && f.hex === g.hex
      && f.us === g.us && f.endpoint === g.endpoint && f.channel === g.channel && f.protocol === g.protocol && f.stream === g.stream;
    if (combined.some((r) => r.feature === item.feature && r.format === item.format &&
      r.frames.length === item.frames.length && r.frames.every((f,i) => same(f,item.frames[i])))) continue;
    combined.push(item);
  }
  const frames = combined.flatMap((s) => s.frames);
  if (combined.length > 16 || frames.length > 8192 || frames.reduce((n,f) => n + f.hex.length / 2,0) > 2097152) throw new Error('size');
  return combined;
}

// Identify a stable alternating suffix without assigning an operation or state.
export function polling(frames: Frame[]) {
  let best = 0;
  for (const skip of [0,1]) {
    const end = frames.length - skip;
    let i = end - 2;
    const a = frames[i], b = frames[i+1];
    if (a?.direction !== 'out' || b?.direction !== 'in') continue;
    const match = (f: Frame,g: Frame) => f.hex === g.hex && f.direction === g.direction && f.endpoint === g.endpoint
      && f.stream === g.stream && f.protocol === g.protocol && f.channel === g.channel;
    while (i >= 0 && match(frames[i],a) && match(frames[i+1],b)) i -= 2;
    const count = (end - i - 2) / 2;
    if (count >= 4 && count > best) best = count;
  }
  return best;
}

// Infer only complete, regularly spaced arrays of four float32 values.
// Do not guess units, active profile, correction direction or physical scale.
export function grids(bytes: Uint8Array) {
  const v = new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength);
  const found = [];
  for (const little of [true,false]) {
    const at = (p: number) => v.getFloat32(p,little);
    const near = (a: number,b: number) => Math.abs(a-b) <= Math.max(1,Math.abs(b)) * 0.00001;
    for (let i = 0; i+144 <= bytes.length && found.length < 6; i++) {
      const x = at(i), y = at(i+4), dx = at(i+16)-x;
      if (!(Math.abs(dx) >= 0.001 && Math.abs(dx) <= 100000 && Math.abs(x) < 1e6 && Math.abs(y) < 1e6)
        || !near(at(i+20),y) || !near(at(i+32),x+2*dx) || !near(at(i+36),y)) continue;
      let n = 3;
      while (n <= 65 && i+16*(n+1) <= bytes.length && near(at(i+n*16),x+n*dx) && near(at(i+n*16+4),y)) n++;
      if (n > 65 || i+n*n*16 > bytes.length) continue;
      const dy = at(i+n*16+4)-y;
      if (!(Math.abs(dy) >= 0.001 && Math.abs(dy) <= 100000)) continue;
      const points = [];
      for (let k=0; k<n*n; k++) {
        const p = i+16*k;
        const a = at(p), b = at(p+4), c = at(p+8), d = at(p+12);
        if (!near(a,x+dx*(k%n)) || !near(b,y+dy*Math.floor(k/n)) ||
          !(Math.abs(c)<1e6 && Math.abs(d)<1e6)) break;
        points.push([a,b,c,d]);
      }
      if (points.length !== n*n || !points.some((p) => p[2] !== 0 || p[3] !== 0)) continue;
      found.push({ offset:i, order:little?'little':'big', side:n,
        span:[Math.abs(dx)*(n-1),Math.abs(dy)*(n-1)], points });
      i+=16*n*n-1;
    }
  }
  return found;
}

export function enrichSettings(settings: Settings[]) {
  const seen = new Set<string>();
  return settings.map((s) => {
    const arrays = [];
    for (const candidate of binaries([s])) {
      if (candidate.role !== 'correctionCandidate' || !candidate.privateBase64 || seen.has(candidate.sha256)) continue;
      seen.add(candidate.sha256);
      const bytes = Uint8Array.from(atob(candidate.privateBase64),(v) => v.charCodeAt(0));
      for (const g of grids(bytes)) {
        if (arrays.length < 8 && g.points.length <= 1089) arrays.push({sha256:candidate.sha256,...g});
      }
    }
    return arrays.length ? { ...s, fields:{ ...s.fields, candidateGrids:arrays } } : s;
  });
}
