import { hexLog } from './laserEvidenceFrames';
import { contrast } from './laserEvidenceTrials';
import { describe, expect, it } from 'vitest';
import type { Trace } from './laserEvidence';
import { correlate } from './laserEvidenceCorrelation';

function sample(delay = 100): Trace {
  return { count: 2, bytes: 2, elapsed: 1, samples: [], inbound: 1,
    markers: [{ label: 'status', us: -50, precisionUs: 1 }],
    frames: [{ direction: 'out', us: 0, hex: '10' }, { direction: 'in', us: delay, hex: '20' }] };
}
describe('manufacturer action association', () => {
  it('requires independent observations and compatible replies', () => {
    const a = sample(), b = sample(200);
    expect(correlate({ ...a, repeat: sample() })).toMatchObject({ duplicate: true, repeated: 0 });
    expect(correlate({ ...a, repeat: b })).toMatchObject({ repeated: 1, causalMeaningVerified: false });
    b.frames![1].hex = '00ff';
    expect(correlate({ ...a, repeat: b }).repeated).toBe(0);
    expect(correlate({ ...a, repeat: sample(60000) }).repeated).toBe(0);
  });
  it('does not promote idle, missing or competing associations', () => {
    const a = sample();
    expect(correlate(a, a.frames).rows[0].status).toBe('background');
    expect(correlate({ ...a, frames: [] }).rows[0].status).toBe('missing');
    a.markers!.push({ label: 'open', us: 5, precisionUs: 1 });
    expect(correlate(a).rows.map(r => r.status)).toEqual(['ambiguous', 'ambiguous']);
  });
  it('accounts for the timestamp resolution and exposes alternatives', () => {
    const a = sample();
    a.frames!.push({ direction: 'out', us: 800, hex: 'ab' });
    a.markers![0].precisionUs = 1000;
    expect(correlate(a).rows[0]).toMatchObject({ status: 'ambiguous', alternatives: [2] });
  });
});

it('imports only recognized actions and compares corresponding trial phases', () => {
  const read = (time: number) => hexLog([
    { time_ms: 3, direction: 'out', hex: '55', action: 'status' },
    { time_ms: time, direction: 'in', hex: '00', action: 'personal text' },
  ].map(x => JSON.stringify(x)).join('\n'));
  const a = read(5), b = read(6);
  expect(JSON.stringify(a)).not.toContain('personal');
  expect(contrast([
    { task:'refresh', phase:'b', source:'log', frames:a.frames!, markers:a.markers },
    { task:'refresh', phase:'b2', source:'log', frames:b.frames!, markers:b.markers },
  ], 'refresh').timelines?.[0]).toMatchObject({ phase:'b', repeated:1 });
});
