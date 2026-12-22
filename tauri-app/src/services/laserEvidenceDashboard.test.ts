import {it,expect} from 'vitest';
import {discovery} from './laserEvidenceDashboard';
import {offlineStudy,type Capture} from './laserEvidenceOffline';
import {emissionStudy} from './laserEvidenceEmission';
import {protocolStudy} from './laserEvidenceProtocol';
import type {Frame} from './laserEvidenceFrames';

const h=(n:number)=>n.toString(16).padStart(2,'0');
function sequence(){
  const frames:Frame[]=[];
  for(let i=0;i<12;i++){
    const bytes=[0x80,i+248&255,6+i%3,0x44,i*3,...Array(i%3).fill(1)];
    frames.push({direction:'out',us:i*1000,hex:bytes.map(h).join('')+h(bytes.reduce((a,b)=>a+b,0)&255)},
      {direction:'in',us:i*1000+30,hex:'06'});
  }
  return frames;
}
function study(samples:Capture[]){
  return discovery(samples,{...offlineStudy(samples),emission:emissionStudy(samples)});
}
it('detects routes, wraparound, length, checksum and common reply candidates',()=>{
  const frames=sequence();
  const d=protocolStudy([{action:'idle',frames}])[0];
  expect(d.routes[0].checksums).toContain('sum8');
  expect(d.routes[0].sizes).toContainEqual({offset:2,encoding:'u8',extra:0});
  expect(d.routes[0].counters).toContain(1);
  expect(d.ackCandidates).toEqual([12]);
  frames[4].hex=frames[4].hex.slice(0,-2)+'00';
  expect(protocolStudy([{action:'idle',frames}])[0].routes[0].checksums).not.toContain('sum8');
});
it('prioritizes missing recordings and never promotes duplicate captures',()=>{
  const a={action:'connect',frames:sequence()};
  const first=study([a,a]);
  expect(first.next[0].area).toBe('idle');
  expect(first.cards.find(c=>c.name==='Separate tests')?.state).toBe('missing');
  const more=study([a,{action:'idle',frames:a.frames.slice(2)}]);
  expect(more.next.some(step=>step.area==='idle')).toBe(false);
  expect(more.hardwareReady).toBe(false);
});
it('separates inconsistent repeated bytes from label differences',()=>{
  const data=[10,10,20,30,40].map((power,i)=>({action:'sample',source:'export',
    frames:[{direction:'out' as const,us:0,hex:'aabb'+h(power)+h(i)}],readings:[{start:0,power}]}));
  const c=study(data).comparisons[0];
  expect(c.unstable).toBe(1);
  expect(c.changes).toEqual([{packet:0,offset:2,distinct:4,stableOnRepeats:true}]);
  data[2].frames[0].hex+='11';
  expect(study(data).comparisons[0].aligned).toBe(false);
});

it('distinguishes a likely reply from one supported by unique evidence',()=>{
  const frames:Frame[]=['aa','bb','aa','cc'].map((hex,i)=>({hex,direction:i%2?'in':'out',us:i}));
  const d=study([{action:'connect',frames},{action:'idle',frames:frames.slice(0,3)}]);
  expect(d.score).toEqual({strict:0,total:1,exact:1,unresolved:1,unpaired:1});
  expect(d.next[0].area).toBe('sessions');
});

import {compareControllers,formatHint,compressedSummary} from './laserEvidenceReview';
it('checks all model labels, keeping USB hints separate from reply identity',()=>{
  const samples=compareControllers([{action:'idle',frames:[{direction:'in',hex:'4772626c20312e31',us:0}]}],{vendor:0x04b4,product:0x1004});
  expect(samples).toHaveLength(20);
  expect(samples.filter(c=>c.recordings.length).map(c=>c.model)).toEqual(['grbl']);
  expect(samples.filter(c=>c.device).map(c=>c.model)).toEqual(['bsl']);
});
it('requires full record consumption and bounds malformed streams',async()=>{
  expect(formatHint('03aabb04aabbcc03aabb')).toMatch(/3 records/);
  expect(formatHint('03aabb04aabbcc03aabbff')).toBeUndefined();
  expect(formatHint('28b52ffd')).toBe('Zstandard');
  expect(await compressedSummary('1f8b0800')).toMatch(/Unreadable/);
});

import {livePlan} from './laserEvidenceReview';
it('reorders the next step as evidence arrives',()=>{
  const counts=[12,10,140];
  expect(livePlan([1,0,10],0,false,false,false)).toBe('route');
  expect(livePlan(counts,1,false,false,false)).toBe('settings');
  expect(livePlan(counts,7,false,false,false)).toBe('idle');
  expect(livePlan(counts,7,true,false,false)).toBe('connect');
  expect(livePlan(counts,undefined,true,true,true)).toBe('review');
  expect(livePlan([5000,4000,0],undefined,true,true,true)).toBe('limit');
});

it('omits catalogue matches from both USB identity and banners in blind discovery', () => {
  const samples: Capture[] = [{ action: 'idle', frames: [{ direction: 'in', hex: '4772626c20312e31', us: 0 }] }];
  const d = discovery(samples, { ...offlineStudy(samples), emission: emissionStudy(samples) },
    [], 'usb', { vendor: 0x04b4, product: 0x1004 }, true);
  expect(d.controllers).toEqual([]);
  expect(d.cards.some(c => c.name === 'Controller catalogue')).toBe(false);
  expect(d.protocols).toHaveLength(1);
});
