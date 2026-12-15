import { expect,it } from 'vitest';
import { stateStudy } from './laserEvidenceState';
import { hexLog } from './laserEvidenceFrames';

const recording=(rows:string[])=>({action:'test',frames:hexLog(rows.map((row,i)=>i+','+row).join('\n')).frames!});
it('groups replies by request and size, including transitions back to the initial value',()=>{
  const c=recording(['out,01','in,aa01','out,02','in,aa07','out,01','in,aa03','out,01','in,aa01','out,01','in,090909']);
  const result=stateStudy([c,c]);
  expect(result[0].series).toHaveLength(1);
  expect(result[0].series[0]).toMatchObject({size:2,samples:3,transitions:2,discrete:[1],fields:[{mask:2,flips:2}]});
  expect(result[1].duplicateOf).toBe(0);
});
it('recognizes self-sized records and short tails only after learning a repeated layout',()=>{
  const item='112206004455';
  const c=recording(['out,ab'+item.repeat(3)+'ee','in,01','out,ac'+item+'ee','in,02']);
  const result=stateStudy([c,{...c,frames:c.frames.map((f,i)=>({...f,us:f.us+i}))}]);
  expect(result[0].layouts[0]).toMatchObject({start:1,width:6,tail:1,total:4,distinct:1});
  expect(result[1].layouts[0].sameAs).toBe(0);
  expect(stateStudy([recording(['out,aa'+item+'ff'])])[0].layouts).toHaveLength(0);
});
it('detects numeric carry boundaries without treating the high byte as a discrete event',()=>{
  const values=Array.from({length:33},(_,i)=>240+i).concat([256,255,254]);
  const c=recording(values.flatMap(n=>['out,01','in,'+n.toString(16).padStart(4,'0')]));
  expect(stateStudy([c])[0].series[0]).toMatchObject({discrete:[],counters:[{start:0,width:2,carries:2}]});
});
