import {expect,it} from 'vitest';
import {emissionStudy} from './laserEvidenceEmission';
import type {Setting} from './laserEvidenceGuide';

const frame=(n:number)=>({direction:'out' as const,us:0,hex:'abba0600'+n.toString(16).padStart(4,'0')+'ee110400'.repeat(3)});
function series(parameter:Setting['parameter'],unit:string,values:number[],raw:number[]){
  return values.map((value,i)=>({project:'id'+i,setting:{parameter,unit,value},frames:[frame(raw[i])]}));
}
it('tests power, frequency and pulse independently against a separate fourth recording',()=>{
  for(const samples of [
    series('power','%',[10,20,30,40],[1000,2000,3000,4000]),
    series('frequency','Hz',[10000,20000,40000,50000],[4000,2000,1000,800]),
    series('pulse','ns',[100,200,300,400],[500,1000,1500,2000])
  ]){
    const m=emissionStudy(samples);
    expect(m.rules).toContainEqual(expect.objectContaining({offset:4,le:false,heldOut:3,label:samples[0].setting.parameter}));
    expect(m.physicalOutputVerified).toBe(false);
    expect(emissionStudy(samples.slice(0,3)).rules).toEqual([]);
    samples[3].frames=[frame(17)];
    expect(emissionStudy(samples).rules).toEqual([]);
  }
});
it('extracts simultaneous units only for linked projects and rejects confounding',()=>{
  const samples=series('power','%',[10,20,30,40],[1000,2000,3000,4000]);
  const projects=samples.map(({project,setting})=>{
    const text=JSON.stringify({settings:{power_percent:setting.value,frequency_khz:setting.value,pulse_duration_us:1.5}});
    return {sha256:project,bytes:text.length,hex:Array.from(text,c=>c.charCodeAt(0).toString(16)).join(''),copies:1};
  });
  const m=emissionStudy(samples,[],projects);
  expect(m.jobs[0].values).toEqual([10,10,1.5]);
  expect(m.rules).toEqual([]);
  expect(emissionStudy([{frames:[frame(2000)]}],[],projects).jobs[0].values.every(x=>x===undefined)).toBe(true);
});
it('leaves ambiguous scales open and requires a shared frequency to estimate timing',()=>{
  const frames=[{...frame(0),hex:'bbbb080007d003e8'+frame(9174).hex}];
  const config=[{fields:{penEvidence:[{groups:{saved:[{laserFreq:20}]}}]}}];
  expect(emissionStudy([{frames}]).jobs[0].timers).toEqual([]);
  const j=emissionStudy([{frames}],config).jobs[0];
  expect(j.timers[0].highUs).toBe(25);
  expect(j.levels.map(x=>x.percent)).toEqual(expect.arrayContaining([14,56]));
});
