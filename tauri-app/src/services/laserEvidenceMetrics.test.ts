import { expect,it } from 'vitest';
import { measure,recordGroups,type Reference } from './laserEvidenceMetrics';
import type { Frame } from './laserEvidenceFrames';

const word=(v:number)=>v.toString(16).padStart(4,'0');
const packet=(rows:number[][]):Frame[]=>[{direction:'out',us:0,hex:'eeee0400'+
  rows.map(([x,y,t])=>'12340a00'+word(x)+word(y)+word(t)).join('')}];
const a=packet([[0,0,0],[10,0,0],[10,10,0],[0,10,0]]);
const b=packet([[1,0,1],[3,0,2],[3,3,3]]);
const r:Reference={width:10,axes:[4,6],anchorIndices:[0,1,2,3],anchorMm:[[0,0],[1,0],[1,1],[0,1]],
  expectedMm:[[0.1,0],[0.3,0],[0.3,0.3]],originMm:[0,0],speedMmS:[99999,99999,99999]};
it('walks mixed records and compares separate points and durations',()=>{
  expect(recordGroups(b)[0].types).toEqual([['eeee/4',1],['1234/10',3]]);
  const m=measure(a,b,r);
  expect(m.maxError).toBeLessThan(1e-8);
  expect(m.timing).toEqual([{offset:8,hits:3,segments:3}]);
  expect(m.physicalAccuracyVerified).toBe(false);
});
it('rejects missing points, invalid speed and singular references',()=>{
  expect(()=>measure(a,b,{...r,expectedMm:r.expectedMm.slice(1)})).toThrow();
  expect(()=>measure(a,b,{...r,speedMmS:[1,0,1]})).toThrow();
  expect(()=>measure(a,b,{...r,anchorMm:r.anchorMm.map(()=>[0,0])})).toThrow();
});
