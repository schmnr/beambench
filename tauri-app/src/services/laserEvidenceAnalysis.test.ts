import { grids, addSamples, sampleFeature, polling } from './laserEvidenceDiscovery';
import { describe, expect, it } from 'vitest';
import { compareBundle, plan, traceStats } from './laserEvidenceAnalysis';
import { driverBundle, hexLog, type Frame } from './laserEvidenceFrames';
import { supportReport, type Evidence } from './laserEvidence';
import type { OnboardingDossierInput } from '../types/onboarding';

const d: OnboardingDossierInput = { brand_and_model: 'A', motion_kind: 'unknown', willing_to_test: false, laser_sources: '',
  notes: 'private note', peripherals: { camera: false, rotary: false, homing: false, autofocus: false, air_assist: false, door_interlock: false } };
const e: Evidence = { transport: 'serial', connect: { share: [], source: 'hexLog', trace: hexLog('1 TX 00ff\n2 RX 01\n3 TX 00ff\n6 RX 01') } };
const before = JSON.stringify(driverBundle(e, d, null, false, ['connect']));

describe('driver review', () => {
  it('keeps reported specifications in the private bundle even without recordings', () => {
    const data = { ownerSpecs: { pulseLimits: '  Example limit  ', focusOffsets: ' ', extra: 'secret' } };
    const bundle = driverBundle(data, d, null, false, []);
    expect(bundle.ownerReported).toEqual({ pulseLimits: 'Example limit' });
    expect(bundle.recordings).toEqual([]);
    expect(JSON.stringify(supportReport(data, null, false))).not.toContain('Example limit');
    expect(JSON.stringify(driverBundle({}, d, null, false, []))).not.toContain('ownerReported');
  });
  it('groups repeated traffic and measures adjacent response timing', () => {
    const report = plan(e,d,null,'serial');
    expect(report.traces[0].adjacentPairs).toEqual([{ sentIndex: 0, replyIndex: 1, count: 2, minUs: 1000, maxUs: 3000 }]);
    expect(report.distinctTransfers).toBe(2);
    expect(report.verifiedSupport).toBe(false);
    expect(report.next).toContain('idle');
    expect(report.next).not.toContain('camera');
  });
  it('requires repeated matching exchanges for the binary family suggestion', () => {
    const frames: Frame[] = [
      { direction: 'out', us: 0, hex: 'feff00148000aa05' + '00'.repeat(11) + 'af' },
      { direction: 'in', us: 0, hex: 'feff00288001aa05' + '00'.repeat(31) + 'af' },
    ];
    expect(traceStats(frames).candidates).toEqual([]);
    expect(traceStats([...frames,...frames]).candidates).toEqual(['BSL']);
    expect(traceStats([{ ...frames[0], stream: 1 }, { ...frames[1], stream: 2 }]).adjacentPairs).toEqual([]);
  });
  it('looks for banners only in responses', () => {
    const hex = '4772626c20312e3168';
    expect(traceStats([{ direction: 'out', us: 0, hex }]).candidates).toEqual([]);
    expect(traceStats([{ direction: 'in', us: 0, hex }]).candidates).toEqual(['GRBL']);
  });
  it('keeps settings and attached data out of feedback', () => {
    const sample: Evidence = { ...e, configuration: [{kind: 'settings',fields: { widthMm: 3456, heightMm: 4567 }, unresolved: []}],
      supplements: [{feature: 'controls',format: 'log', frames: [{ direction: 'in',us: 1,hex: 'aabbcc' }]}],
      outcomes: { faults: 'documented' } };
    const bundle = driverBundle(sample,d,null,false,['connect']);
    expect(bundle.analysis.next).not.toContain('dimensions');
    expect(bundle.analysis.next).not.toContain('controls');
    expect(bundle.analysis.additional[0].newPatterns).toBe(1);
    expect(JSON.stringify(bundle)).not.toContain('private note');
    const feedback = JSON.stringify(supportReport(sample,null,false));
    expect(feedback).toContain('documented');
    expect(feedback).not.toMatch(/3456|4567|aabbcc|00ff|frames|configuration/);
  });
  it('does not leak excluded recordings through analysis', () => {
    const v = driverBundle(e,d,null,false,[]);
    expect(v.recordings).toHaveLength(0);
    expect(v.analysis.distinctTransfers).toBe(0);
    expect(v.analysis.traces).toEqual([]);
  });
  it('handles different devices, changed payloads and missing comparisons', () => {
    expect(compareBundle(before,e,'serial',null,'A').baseline).toBe('matching');
    expect(compareBundle(before,e,'serial',null,'B').baseline).toBe('differentDevice');
    expect(compareBundle(before.replace(/00ff/g,'0011'),e,'serial',null,'A').baseline).toBe('changed');
    expect(compareBundle(before,{},'serial',null,'A').baseline).toBe('inconclusive');
    expect(() => compareBundle('{"invalid":true}',e,'serial',null,'A')).toThrow();
  });
});

describe('generic discovery', () => {
  it('keeps private bytes local until specific permission and omits them from support', () => {
    const data: Evidence = { ...e, unknown:true, configuration:[{kind:'settings',unresolved:[],fields:{
      binaryCandidates:[{sha256:'one',privateBase64:'PRIVATE'},{sha256:'two',privateBase64:'OTHER'}],
    }}] };
    expect(JSON.stringify(driverBundle(data,d,null,false,[]))).not.toContain('PRIVATE');
    const result = JSON.stringify(driverBundle(data,d,null,false,[],['one']));
    expect(result).toContain('PRIVATE');
    expect(result).not.toContain('OTHER');
    expect(JSON.stringify(supportReport(data,null,false))).not.toContain('binaryCandidates');
  });
  it('recognizes a repeated suffix without attributing a driver or operation', () => {
    const frames = Array.from({length:10},(_,i):Frame => ({us:i,direction:i%2?'in':'out',hex:i%2?'feff00288001aa05'+'00'.repeat(31)+'af':'feff00148000aa05'+'00'.repeat(11)+'af'}));
    expect(traceStats(frames).statusPairs).toBe(5);
    expect(traceStats(frames,true).statusPairs).toBe(0);
    expect(polling(frames)).toBe(5);
    expect(polling(frames.slice(1))).toBe(4);
    expect(polling(frames.slice(0,5))).toBe(0);
  });
  it('classifies locally and preserves different examples of one feature', () => {
    const item = {feature: sampleFeature('lens-grid.bin'),format:'export' as const,frames:[{us:0,hex:'ff',direction:'out' as const}]};
    expect(item.feature).toBe('coordinates');
    expect(addSamples([item],[item,{...item,frames:[{...item.frames[0],hex:'ef'}]}])).toHaveLength(2);
    expect(() => addSamples([],Array.from({length:17},(_,i) => ({...item,frames:[{...item.frames[0],us:i}]})))).toThrow();
  });
});

describe('generic correction grids', () => {
  it('requires complete rows and accepts unaligned little or big endian data', () => {
    for (const little of [false,true]) {
      const b = new Uint8Array(5+9*16);
      const v = new DataView(b.buffer);
      for (let k=0;k<9;k++) {
        const x=k%3-1, y=Math.floor(k/3)-1;
        [x,y,x+0.1,y-0.2].forEach((z,j) => v.setFloat32(5+16*k+j*4,z,little));
      }
      expect(grids(b)).toMatchObject([{side:3,offset:5,span:[2,2]}]);
      expect(grids(b.slice(0,-1))).toEqual([]);
      v.setFloat32(5+4*16,NaN,little);
      expect(grids(b)).toEqual([]);
    }
  });
});
