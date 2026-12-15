import {expect,it} from 'vitest';
import {emissionStudy} from './laserEvidenceEmission';
import {hexLog} from './laserEvidenceFrames';
import {uploadWindows} from './laserEvidenceSweep';
import type {Setting} from './laserEvidenceGuide';

const make=(n:number)=>'aa550600'+n.toString(16).padStart(4,'0')+'beef0400'.repeat(3);
const record=(settings:Setting[],nums:number[])=>hexLog(settings.map((setting,i)=>JSON.stringify({
  time_ms:i*750,direction:'out',action:'parameters',setting,hex:make(nums[i])
})).join('\n'));
it('separates time-stamped uploads and reserves an unseen setting',()=>{
  const trace=record([10,20,30,40].map(value=>({parameter:'power',unit:'%',value})),[120,240,360,480]);
  const sample={...trace,frames:trace.frames!};
  expect(uploadWindows(sample)).toHaveLength(4);
  expect(emissionStudy([sample]).rules).toContainEqual(expect.objectContaining({scale:12,heldOut:3,offset:4}));
  expect(emissionStudy([{...sample,markersLimited:true}]).rules).toEqual([]);
  expect(emissionStudy([{...sample,readings:[{start:1,power:22}]}]).rules).toEqual([]);
  expect(emissionStudy([{...sample,markers:[],readings:[10,20,30,40].map((power,start)=>({start,power}))}]).rules.length).toBeGreaterThan(0);
});
it('keeps a delayed tail with its upload and ignores stale events',()=>{
  const frames=[{us:800000,direction:'out' as const,hex:make(111)},{us:2500000,direction:'out' as const,hex:'beef0400'}];
  const spans=uploadWindows({frames,markers:[{us:0,label:'parameters',precisionUs:1,setting:{parameter:'pulse',unit:'ns',value:30}}]});
  expect(spans).toHaveLength(1);
  expect(spans[0]).toMatchObject({start:0,end:2,settings:[]});
});
it('keeps separate series in one file and rejects changed holdouts',()=>{
  const settings:Setting[]=[...[10,20,40,50].map(value=>({parameter:'frequency' as const,unit:'kHz',value})),
    ...[100,200,300,400].map(value=>({parameter:'pulse' as const,unit:'ns',value}))];
  const tr=record(settings,[2000,1000,500,400,20,40,60,80]);
  const sample={...tr,frames:tr.frames!};
  const rules=emissionStudy([sample]).rules;
  expect(rules.some(r=>r.label==='frequency'&&r.inverse)).toBe(true);
  expect(rules.some(r=>r.label==='pulse'&&r.offset===4)).toBe(true);
  sample.frames[7].hex=make(97);
  expect(emissionStudy([sample]).rules.every(r=>r.label!=='pulse')).toBe(true);
});

it('links exact project payloads without relying on file selection order',()=>{
  const projects=[10,20,30,40].map(power_percent=>{
    const text=JSON.stringify({settings:{power_percent}});
    return {hex:Array.from(text,c=>c.charCodeAt(0).toString(16)).join(''),bytes:text.length,copies:1,sha256:String(power_percent)};
  });
  const frames=projects.flatMap((p,i)=>[{hex:p.hex,direction:'out' as const,us:i*900000},
    {hex:make((i+1)*300),direction:'out' as const,us:i*900000+2000}]);
  const data=emissionStudy([{frames}],[],projects.reverse());
  expect(data.jobs.map(j=>j.values[0])).toEqual([10,20,30,40]);
  expect(data.rules.some(r=>r.scale===30)).toBe(true);
});

it('never splits a job on UI polling and rejects conflicts, old samples and future readings',()=>{
  const frames=[{us:700000,direction:'out' as const,hex:make(111)},{us:710000,direction:'out' as const,hex:make(112)}];
  const sample=(us:number,value:number,label='visible')=>({us,label,precisionUs:350000,setting:{parameter:'power' as const,unit:'%' as const,value}});
  const markers=[sample(0,4),sample(400000,24),sample(705000,18)];
  const windows=uploadWindows({frames,markers});
  expect(windows).toHaveLength(1);
  expect(windows[0].visible[0].value).toBe(24);
  expect(uploadWindows({frames,markers:[...markers,sample(600000,2)]})[0].visible).toEqual([]);
  expect(uploadWindows({frames,markers:[...markers,sample(600000,8,'parameters')]})[0].visible).toEqual([]);
});
