import { expect,it } from 'vitest';
import { coverage,compareSettings,projectHint,settingHints } from './laserEvidenceGuide';
import { hexLog, driverBundle } from './laserEvidenceFrames';
import { supportReport, type Evidence } from './laserEvidence';

const d={brand_and_model:'Test',motion_kind:'unknown' as const,willing_to_test:false,laser_sources:'',notes:'',
  peripherals:{camera:false,rotary:false,homing:false,autofocus:false,air_assist:false,door_interlock:false}};
function study():Evidence{
  return {
    sessions:['a','b'].map((project,i)=>({project,setting:{parameter:'speed',unit:'mm/s',value:i+1},source:'import',
      observed:'unspecified',trace:hexLog('0,out,abc'+i+'\n1,in,11')})),
    projects:['a','b'].map((sha256,i)=>({sha256,hex:'ab0'+i,bytes:2,copies:1})),
  };
}
it('reports both project and message offsets without asserting a meaning',()=>{
  const e=study();
  expect(compareSettings(e)[0]).toMatchObject({verified:false,project:{offsets:[1]},changed:[{offsets:[1]}]});
  expect(coverage(e,d,'usb').rows).toContainEqual({area:'speed',state:'collected'});
  expect(coverage(e,d,'usb').next).toBe('idle');
  expect(coverage(e,d,'file').rows.some(r=>r.area==='idle')).toBe(false);
  expect(coverage({...e,validation:'regression'},d,'usb').next).toBe('validation');
});
it('rejects incompatible units, missing links, shifted messages and identical projects',()=>{
  const e=study(),b=e.sessions![1];
  b.setting!.unit='mm/min';
  expect(compareSettings(e)).toHaveLength(0);
  b.setting!.unit='mm/s';
  b.trace=hexLog('0,out,ab');
  expect(compareSettings(e)[0].aligned).toBe(false);
  b.project='a';
  expect(compareSettings(e)).toHaveLength(0);
  b.project='missing';
  expect(compareSettings(e)).toHaveLength(0);
});
it('removes links, settings and comparison results if project summaries are excluded',()=>{
  const e=study();
  const exported=driverBundle({...e,projects:undefined},d,null,false,[]);
  expect(exported.sessions?.[0].setting).toBeUndefined();
  expect(exported.sessions?.[0].project).toBeUndefined();
  expect(exported.parameterComparisons).toBeUndefined();
  expect(JSON.stringify(supportReport(e,null,false))).not.toMatch(/mm\/s|parameterComparisons|abc0/);
});

it('suggests a unique embedded project and numeric fields only with known units',()=>{
  const text=JSON.stringify({name:'private',settings:{speed_mm_per_sec:12,power:4}});
  const hex=Array.from(new TextEncoder().encode(text),x=>x.toString(16).padStart(2,'0')).join('');
  const item={sha256:'id',bytes:hex.length/2,copies:1,hex};
  const s={source:'import' as const,observed:'unspecified',trace:hexLog('0,out,00'+hex+'ff')};
  expect(projectHint(s,[item])).toBe(item);
  expect(projectHint(s,[item,item])).toBeUndefined();
  expect(settingHints(item)).toEqual([{parameter:'speed',unit:'mm/s',value:12}]);
});

it('tracks frame and work_light coverage while keeping verifiedSupport false',()=>{
  const galvoDossier={...d,motion_kind:'galvo' as const};
  const ev:Evidence={
    captureMode:'followup',
    followupFeatures:['work_light','frame'],
    sessions:[
      {source:'usb',observed:'frame',trace:hexLog('0,out,feff0014\n1,in,feff0028')},
      {source:'usb',observed:'work_light',trace:hexLog('0,out,01020304\n1,in,05060708')},
    ],
  };
  const cov=coverage(ev,galvoDossier,'usb');
  expect(cov.verified).toBe(false);
  expect(cov.rows).toContainEqual({area:'frame',state:'collected'});
  expect(cov.rows).toContainEqual({area:'work_light',state:'collected'});
  const report=supportReport(ev,null,false);
  expect(report.captureMode).toBe('followup');
  expect(report.followupFeatures).toEqual(['work_light','frame']);
  expect(report.verifiedSupport).toBe(false);
});
