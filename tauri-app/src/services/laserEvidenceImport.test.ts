import { describe, expect, it } from 'vitest';
import { usbFile, hexLog } from './laserEvidenceFrames';

function example() {
  const bytes = new ArrayBuffer(24+44*2);
  const v = new DataView(bytes);
  v.setUint32(0,0xa1b2c3d4,true);
  v.setUint32(20,249,true);
  for (const i of [24,68]) {
    v.setUint32(i+4,i,true);
    v.setUint32(i+8,28,true);
    v.setUint32(i+12,28,true);
    v.setUint16(i+16,27,true);
    v.setUint8(i+37,i===24?6:136);
    v.setUint8(i+38,3);
    v.setUint32(i+39,1,true);
    v.setUint8(i+43,254);
  }
  return bytes;
}
describe('dedicated recordings', () => {
  it('extracts only USB bulk records and preserves microseconds', () => {
    expect(usbFile(example()).frames).toEqual([
      { direction:'out', endpoint:6, us:0, hex:'fe' },
      { direction:'in', endpoint:136, us:44, hex:'fe' },
    ]);
  });
  it('rejects mixed devices, incomplete data and unrelated captures', () => {
    for (const offset of [68+33,68+39,20,68+26]) {
      const b = example();
      new DataView(b).setUint8(offset,42);
      expect(() => usbFile(b)).toThrow();
    }
    expect(() => usbFile(example().slice(0,-1))).toThrow();
  });
  it('discards extra JSON fields and enforces endpoint and length', () => {
    const row = { direction:'in', endpoint:'0x88', time_ms:5.2, hex:'AF', secret:'private' };
    const r = hexLog([row,{ ...row,time_ms:5.231 }].map((x) => JSON.stringify(x)).join('\n'));
    expect(r.frames?.[1]).toEqual({ direction:'in', endpoint:136, us:31, hex:'af' });
    for (const bad of [{ endpoint:6 }, { length:4 }, { time_ms:null }, { hex:'zz' }]) {
      expect(() => hexLog(JSON.stringify({ ...row,...bad }))).toThrow();
    }
  });
});
