import { describe, expect, it } from 'vitest';
import { exportData, fromFrames, hexLog, variety } from './laserEvidenceFrames';
import { supportReport } from './laserEvidence';

describe('private recordings', () => {
  it('preserves binary bytes and timing in both directions', () => {
    const trace = hexLog('ms,direction,hex,channel\n1000,TX,00ff,fa01\n1007,RX,a0 32 31,fa02');
    expect(trace).toMatchObject({ count: 2, inbound: 1, elapsed: 7, bytes: 5 });
    expect(trace.frames?.[1]).toEqual({ direction: 'in', us: 7000, hex: 'a03231', channel: 'fa02' });
    const report = supportReport({ idle: { source: 'hexLog', trace, share: [0, 1] } }, null, false);
    expect(JSON.stringify(report)).not.toMatch(/00ff|a03231|fa01|frames/);
  });
  it('accepts inline direction markers', () => {
    expect(hexLog('1 TX 00 02\n2 RX: FF').bytes).toBe(3);
  });
  it('keeps zero bytes in exports', () => {
    expect(exportData(new Uint8Array([0,255,0,42]).buffer).frames?.[0].hex).toBe('00ff002a');
  });
  it.each(['1 TX 0', '1 TX xx', '2 TX 00\n1 RX 22', '1 TX aa,secret', '2 rx ff\nsecret', ''])('rejects invalid rows %s', (row) => {
    expect(() => hexLog(row)).toThrow();
  });
  it('counts distinct bytes and directions independently of timestamps', () => {
    expect(variety(hexLog('1 TX 00\n2 RX 00\n3 TX 00').frames!)).toBe(2);
  });
  it('rejects oversize traces', () => {
    expect(() => fromFrames(Array(8193).fill({ direction: 'out', us: 0, hex: '01' }))).toThrow();
  });
});
