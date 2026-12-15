import {it,expect} from 'vitest';
import {decodeText,inspectText,textEvidence} from './laserEvidenceFormats';
import {emissionStudy} from './laserEvidenceEmission';
import {driverBundle,fromFrames} from './laserEvidenceFrames';
import type {OnboardingDossierInput} from '../types/onboarding';
import type {Frame} from './laserEvidenceFrames';

const hex=(s:string)=>Array.from(new TextEncoder().encode(s),n=>n.toString(16).padStart(2,'0')).join('');
const out=(s:string,us=0):Frame=>({direction:'out',us,hex:hex(s)});
it.each([
  '{"layers":[{"laser_power_pct":23,"freq_kHz":40,"pulse_duration":{"unit":"ns","value":125}}]}',
  '<job powerPercent="23"><frequency unit="kHz">40</frequency><pulseWidthNs Value="125"/></job>',
  '[Layer]\npower=23%\nfrequency=40kHz\npulse width=125 ns',
  'power (%),frequency_kHz,pulse_ns\n23,40,125'
])('reads explicit settings from independent project formats',s=>{
  expect(emissionStudy([{frames:[out(s)]}]).jobs[0].values).toEqual([23,40,.125]);
});
it('does not resolve conflicting layers, read entities, or assume percentage from unitless power',()=>{
  const multi=inspectText('{"layers":[{"power_pct":12},{"power_pct":21}],"name":"SECRET"}');
  expect(multi.conflicts).toEqual(['power']);
  expect(JSON.stringify(multi)).not.toContain('SECRET');
  expect(inspectText('<!DOCTYPE job><job power_pct="33"/>').settings).toEqual([]);
  expect(inspectText('power=20').settings).toEqual([]);
  expect(decodeText('fffe41004200')).toBe('AB');
});
it('joins split text on a single stream and ignores inbound text and unrelated streams',()=>{
  const a={...out('frequency='),stream:1},b={...out('500 Hz'),stream:1};
  expect(textEvidence([a,b])[0].settings[0].value).toBe(500);
  expect(textEvidence([a,{...b,stream:2}])).toEqual([]);
  expect(textEvidence([a,{...b,direction:'in'}])).toEqual([]);
});
it('keeps numeric S words raw until independently paired with percentages',()=>{
  const samples=[10,20,30,40].map(power=>({frames:[out('G1 X2 S'+power*10)],readings:[{start:0,power}]}));
  const result=emissionStudy(samples);
  expect(result.rules).toContainEqual(expect.objectContaining({label:'power',encoding:'numeric S',scale:10}));
  expect(emissionStudy(samples.map(({frames})=>({frames}))).rules).toEqual([]);
});
it.each(['uint8','uint16','uint32','float32'])('learns anonymous %s packet fields using independent labels',encoding=>{
  const frames=[5,10,15,20].map((x,i)=>{
    const buf=new ArrayBuffer(8),d=new DataView(buf);
    d.setUint16(0,0x9173);
    if(encoding==='uint8')d.setUint8(2,x*3);
    if(encoding==='uint16')d.setUint16(2,x*123,true);
    if(encoding==='uint32')d.setUint32(2,x*123456,true);
    if(encoding==='float32')d.setFloat32(2,x*0.125,true);
    return {direction:'out' as const,us:i*1000000,hex:Array.from(new Uint8Array(buf),n=>n.toString(16).padStart(2,'0')).join('')};
  });
  const readings=[5,10,15,20].map((power,start)=>({power,start}));
  const m=emissionStudy([{frames,readings}]);
  expect(m.rules.some(r=>r.encoding===encoding&&r.offset===2)).toBe(true);
  expect(emissionStudy([{frames}]).rules).toEqual([]);
  expect(emissionStudy([{frames:frames.map(f=>({...f,hex:frames[0].hex})),readings}]).rules).toEqual([]);
});
it('keeps unrelated observations unknown and supports non-USB sessions and supplemental exports',()=>{
  expect(emissionStudy([{frames:[out('xyz')]}]).jobs[0].format).toBe('unrecognized');
  for(const transport of ['serial','file','network','bluetooth','other'] as const){
    const b=driverBundle({transport,unknown:true,sessions:[{trace:fromFrames([out('power=20%')]),observed:'unspecified',source:'import'}],
      supplements:[{feature:'jobFormat',format:'export',frames:[out('frequency=40kHz')]}]},
      {brand_and_model:'Unknown',motion_kind:'unknown'} as OnboardingDossierInput,null,false,[]);
    expect(b.development.emission.jobs.map(j=>j.values)).toEqual([[20,undefined,undefined],[undefined,40,undefined]]);
  }
});

it('summarizes status lines without promoting device replies to labels',()=>{
  const frames=[{...out('ok\n$10=3\n<Idle|FS:0,0>\nALARM:2\npower=20%'),direction:'in' as const}];
  const study=emissionStudy([{frames}]);
  expect(study.replies[0]).toMatchObject({acknowledgements:1,errors:1,status:1,parameters:1});
  expect(study.jobs[0].values.every(x=>x===undefined)).toBe(true);
});

it('does not treat repeated XML bytes as binary timer or level fields',()=>{
  const frames=[out('<project><maxPower Value="30"/><image data="'+'A'.repeat(2860)+'"/></project>')];
  const study=emissionStudy([{frames,source:'export'}]);
  expect(study.jobs[0]).toMatchObject({format:'XML',levels:[],timers:[]});
  expect(study.jobs[0].text[0].raw).toEqual([{field:'maxpower',values:[30]}]);
});
