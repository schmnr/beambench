import { it,expect } from 'vitest';
import { train, offlineStudy, scanPrivacy } from './laserEvidenceOffline';
import { hexLog } from './laserEvidenceFrames';

const read=(s:string)=>hexLog(s).frames!;
const input=read('0,out,11\n1,in,ab01\n2,out,11\n3,in,ab01\n4,out,11\n5,in,ab02');
it('learns the modal reply and distinguishes ambiguity and novel changes',()=>{
  const sim=train(input);
  expect(sim.fixtures[0].variableOffsets).toEqual([1]);
  expect(sim.predict(input[0])?.reply.hex).toBe('ab01');
  expect(sim.predict({...input[0],endpoint:8})).toBeUndefined();
  expect(sim.predict(input[1])).toBeUndefined();
  const test=read('0,out,11\n1,in,ab02\n2,out,11\n3,in,ab03\n4,out,22\n5,in,cc00');
  expect(sim.evaluate(test)).toMatchObject({pairs:3,recognized:2,exact:0,knownReply:1,shape:2,uncertain:2});
  expect(sim.predict(input[0])?.reply.hex).toBe('ab01');
});
it('rejects duplicate evaluation even with shifted clocks and records unmatched transfers',()=>{
  const other=input.map(f=>({...f,us:f.us+24}));
  const a=offlineStudy([{action:'connect',frames:input},{action:'idle',frames:other},{action:'x',frames:input.slice(0,1)}]);
  expect(a.quality[1].duplicateOf).toBe(0);
  expect(a.tests).toHaveLength(1);
  expect(a.tests?.[0]).toMatchObject({pairs:0,unpaired:1});
  expect(train(read('0,out,12\n300,in,22')).pairs).toBe(0);
});
it('flags sensitive-looking data without returning matching content',()=>{
  const raw='token=example email@host.com /Users/private';
  const hex=Array.from(raw,c=>c.charCodeAt(0).toString(16)).join('');
  const flags=scanPrivacy(read('0,out,'+hex));
  expect(flags.sort()).toEqual(['email','identifier','path']);
  expect(flags.join()).not.toContain('example');
});
it('does not infer framing from identical polls',()=>{
  expect(train(input).format).toBeUndefined();
});

it('uses only preceding paired requests and keeps baseline failures visible',()=>{
  const frames=read('0,out,01\n1,in,aa\n2,out,02\n3,in,cc\n4,out,01\n5,in,bb\n6,out,01\n7,in,aa');
  const sim=train(frames);
  expect(sim.predict(frames[0])?.reply.hex).toBe('aa');
  expect(sim.predict(frames[0],frames[2])).toMatchObject({reply:{hex:'bb'},contextCount:1});
  const test=read('0,out,02\n1,in,cc\n2,out,01\n3,in,bb\n4,out,01');
  expect(sim.evaluate(test)).toMatchObject({pairs:2,unpaired:1,exact:1,contextExact:2,recovered:1,singletons:1});
  test[3].hex='aa';
  expect(sim.evaluate(test)).toMatchObject({contextExact:1,introduced:1,exact:2});
});
it('falls back on conflicting sequences and counts persistent differences beyond the sample limit',()=>{
  const frames=read('0,out,01\n1,in,aa\n2,out,01\n3,in,bb\n4,out,01\n5,in,aa');
  const sim=train(frames);
  expect(sim.predict(frames[0],frames[0])?.contextCount).toBe(0);
  const sample=read(Array.from({length:90},(_,i)=>[2*i+',out,01',2*i+1+',in,2a']).flat().join('\n'));
  expect(sim.evaluate(sample)).toMatchObject({contextExact:0,differences:[{mask:128,offset:0,count:90,observations:90}]});
});
