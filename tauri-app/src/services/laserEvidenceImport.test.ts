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
  it('reads one usbmon interface from pcapng and rejects a second interface', () => {
    const bytes = new ArrayBuffer(148);
    const v = new DataView(bytes);
    const set = (at: number, value: number) => v.setUint32(at, value, true);
    set(0, 0x0a0d0d0a); set(4, 28); set(8, 0x1a2b3c4d); set(24, 28);
    set(28, 1); set(32, 20); set(36, 220); set(44, 20);
    set(48, 6); set(52, 100); set(68, 1 + 64); set(72, 65); set(144, 100);
    const h = 76;
    v.setUint8(h + 8, 67); v.setUint8(h + 9, 1); v.setUint8(h + 10, 0x81);
    set(h + 32, 1); set(h + 36, 1); v.setUint8(h + 64, 0xab);
    expect(usbFile(bytes).frames).toEqual([{ direction: 'in', endpoint: 129, us: 0, hex: 'ab' }]);
    set(56, 1);
    expect(() => usbFile(bytes)).toThrow();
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
