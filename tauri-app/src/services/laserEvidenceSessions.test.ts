import { expect, it } from 'vitest';
import { addSession, inspectSession, sessionIndex, projectSummary, projects } from './laserEvidenceSessions';
import { driverBundle, hexLog } from './laserEvidenceFrames';
import { supportReport } from './laserEvidence';
const idle=hexLog('0,out,01\n1,in,1111\n2,out,02\n3,in,1122');
const trace=hexLog('0,out,01\n1,in,1122\n2,out,03\n3,in,1133\n500,out,04');
const item={source:'usb' as const,trace,observed:'unspecified'};
it('checks responses per request and splits bursts without guessing their meaning',()=>{
  const a=inspectSession(trace,idle.frames);
  expect(a).toMatchObject({requests:3,outsideIdle:2,changedReplies:1,verified:false});
  expect(a.changes[0]).toMatchObject({offsets:[1],reference:1});
  const repeated=hexLog('0,out,01\n1,in,1122\n2,out,01\n3,in,1122');
  expect(inspectSession(repeated,idle.frames).changes).toMatchObject([{occurrences:2,lastReply:3}]);
  expect(a.bursts).toHaveLength(2);
  expect(inspectSession(trace).outsideIdle).toBeNull();
  expect(inspectSession(idle,idle.frames).changedReplies).toBe(0);
});
it('limits cumulative recording volume',()=>{
  expect(()=>addSession(Array(8).fill(item),item)).toThrow();
  expect(()=>addSession([],{...item,trace:{...trace,frames:[]}})).toThrow();
});
it('keeps projects and sessions out of standard feedback and requires independent project consent',()=>{
  const sample={sha256:'abc',bytes:3,hex:'010203',copies:1};
  const evidence={sessions:[item],projects:[sample],idle:{trace:idle,source:'usbpcap' as const,share:[]}};
  expect(JSON.stringify(supportReport(evidence,null,false))).not.toMatch(/010203|sessions|projects/);
  const d={brand_and_model:'Test',motion_kind:'unknown' as const,willing_to_test:false,laser_sources:'',notes:'',
    peripherals:{camera:false,rotary:false,homing:false,autofocus:false,air_assist:false,door_interlock:false}};
  const data=driverBundle(evidence,d,null,false,[],['abc']);
  expect(data.sessions?.[0].analysis.hasBaseline).toBe(false);
  expect(data.projects?.[0].hex).toBeUndefined();
  expect(driverBundle(evidence,d,null,false,['idle'],[],['abc']).projects?.[0].hex).toBe(sample.hex);
  expect(projectSummary([sample,{...sample,hex:'01ff03'}])[1]).toMatchObject({commonPrefixBytes:1,commonSuffixBytes:1});
});
it('refuses oversized selections before reading files',async()=>{
  await expect(projects([{size:2097153,arrayBuffer:async()=>new ArrayBuffer(0)}])).rejects.toThrow();
});

it('indexes distinct requests across sessions and detects duplicate recordings',()=>{
  const result=sessionIndex([item,item],idle.frames);
  expect(result.duplicates).toEqual([[0,1]]);
  expect(result.requests[0]).toMatchObject({counts:[1,1],idle:true});
  expect(result.requests[1].idle).toBe(false);
});

it('automatically compares matched session events with compatible replies only',()=>{
  const capture=(delay:number)=>({...item,trace:{...hexLog('0,out,aa\n'+delay+',in,bb'),
    markers:[{label:'upload',us:0,precisionUs:1}]}});
  expect(sessionIndex([capture(1),capture(1)]).repeatedEvents).toHaveLength(0);
  expect(sessionIndex([capture(1),capture(2),capture(3)]).repeatedEvents).toMatchObject([
    {label:'upload',session:0,frame:0,matches:[{session:1,frame:0},{session:2,frame:0}]}]);
});
