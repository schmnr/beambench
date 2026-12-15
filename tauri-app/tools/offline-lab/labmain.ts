import {discovery} from '../../src/services/laserEvidenceDashboard';
export {discoveryLines} from '../../src/services/laserEvidenceDashboard';
import { emissionStudy } from '../../src/services/laserEvidenceEmission';
export { emissionLines } from '../../src/services/laserEvidenceEmission';
import {measure} from '../../src/services/laserEvidenceMetrics';
export {measure,recordGroups} from '../../src/services/laserEvidenceMetrics';
import { stateStudy } from '../../src/services/laserEvidenceState';
import { pairs,train,offlineStudy,scanPrivacy,sameCapture } from '../../src/services/laserEvidenceOffline';
import { fromFrames } from '../../src/services/laserEvidenceFrames';

export function read(bundle:any){
  if(bundle.schema!=='beam-bench-transfers-v1'||typeof bundle.model!=='string'||!Array.isArray(bundle.recordings)||
     bundle.recordings.length>16 || (bundle.sessions && (!Array.isArray(bundle.sessions)||bundle.sessions.length>8)))throw Error('Invalid bundle');
  const captures=[...bundle.recordings,...(bundle.sessions??[]).map((s,i)=>({action:'session-'+(i+1),source:s.source,frames:s.frames,markers:s.markers,markersLimited:s.markersLimited,readings:s.readings,project:s.project,setting:s.setting}))];
  const extra=bundle.additionalEvidence??[];
  if(!Array.isArray(extra)||extra.length>16)throw Error('Invalid additional recordings');
  const inputs=[...captures,...extra.map((c,i)=>({action:'additional-'+(i+1),source:c.format,frames:c.frames}))];
  for(const c of inputs) {
    if(!c||typeof c.action!=='string'||!Array.isArray(c.frames))throw Error('Invalid recording');
    fromFrames(c.frames);
    for(const f of c.frames){
      for(const k of ['channel','protocol'])if(f[k]!=null&&(typeof f[k]!=='string'||f[k].length>48))throw Error('Invalid channel');
      for(const k of ['endpoint','stream'])if(f[k]!=null&&!Number.isSafeInteger(f[k]))throw Error('Invalid route');
    }
  }
  if(!captures.length)captures.push(...inputs);
  const findings={emission:emissionStudy(inputs,Array.isArray(bundle.configuration)?bundle.configuration:[],Array.isArray(bundle.projects)?bundle.projects:[]),...offlineStudy(captures),stateStudy:stateStudy(captures)};
  const study={...findings,discovery:discovery(inputs,findings,Array.isArray(bundle.configuration)?bundle.configuration:[],bundle.transport,bundle.usb,bundle.analysis?.genericDiscovery===true)};
  if(!captures.length)throw Error('No recordings to inspect');
  const base=captures[study.training]?.frames??[];
  const model=train(base);
  const risks=scanPrivacy(inputs.flatMap(x=>x.frames));
  const areas=(Array.isArray(bundle.coverage?.rows)?bundle.coverage.rows:[]).filter(r=>['missing','partial','review'].includes(r?.state)&&typeof r.area==='string'&&/^[a-zA-Z]{1,40}$/.test(r.area)).map(r=>r.area);
  for(const step of study.discovery.next)if(!areas.includes(step.area))areas.push(step.area);
  const request={schema:'beam-bench-followup-v1',model:bundle.model.trim(),transport:bundle.transport,areas};
  return {inputs,captures,study,base,model,risks,request};
}

export function compare(a:any,b:any){
  if(!a.model.trim()||a.model.trim().toLowerCase()!==b.model?.trim().toLowerCase()||a.transport!==b.transport||
     a.usb?.vendor!==b.usb?.vendor||a.usb?.product!==b.usb?.product)throw Error('Model, transport or USB identifiers do not match');
  const left=read(a),right=read(b);
  const tests=right.captures.map((x,i)=>{
    const duplicate=right.study.quality[i].duplicateOf>=0||left.captures.some(y=>sameCapture(y.frames,x.frames));
    return duplicate?{capture:i,duplicate:true}:{capture:i,...left.model.evaluate(x.frames)};
  });
  return {stateStudy:right.study.stateStudy,sameFirmware:a.firmware&&b.firmware?a.firmware===b.firmware:null,tests,identityVerified:false};
}

// Simulate one exchange at a time. An unseen request breaks the context chain.
export function createSession(bundle:any){
  const {model}=read(bundle);
  let previous:any;
  return {
    reset(){ previous=undefined; },
    exchange(frame:any){
      if(!frame||frame.direction!=='out'||typeof frame.hex!=='string'||!frame.hex.length||
         frame.hex.length>4194304||frame.hex.length%2||/[^0-9a-f]/i.test(frame.hex)){
        previous=undefined;
        throw Error('Expected an outbound hex payload');
      }
      const current={...frame,hex:frame.hex.toLowerCase()};
      const result=model.predict(current,previous);
      previous=result?current:undefined;
      if(!result)return {known:false};
      const {hex,endpoint,stream,channel,protocol}=result.reply;
      return {known:true,hex,endpoint,stream,channel,protocol,ambiguous:result.ambiguous,
        contextCount:result.contextCount};
    },
  };
}

export function checkPlans(captures:any[],plan:any){
  if(plan?.schema!=='beam-bench-plan-v1'||!Array.isArray(plan.comparisons)||!plan.comparisons.length||plan.comparisons.length>8)
    throw Error('Expected 1 to 8 plan comparisons');
  return plan.comparisons.map((r:any)=>{
    if(!r||![r.reference,r.test].every(i=>Number.isInteger(i)&&captures[i])||typeof r.label!=='string'||r.label.length>80)
      throw Error('Invalid recording index or label');
    const a=captures[r.reference].frames,b=captures[r.test].frames;
    if(sameCapture(a,b))throw Error('Use separate recordings for reference and test');
    return {label:r.label,reference:r.reference,test:r.test,expected:r.expectedMm,...measure(a,b,r)};
  });
}

const DRIVER_TEMPLATE="// BeamBench offline driver skeleton. PRIVATE: includes recorded request and reply bytes.\n// Run: node offline-driver.cjs\n// Frames use [protocol, endpoint, channel, stream, hex]. No device transport is included.\n// Review the evidence before implementing any hardware integration separately.\n'use strict';\nconst evidence = /*DATA*/;\nconst key = frame => JSON.stringify(frame);\nconst fixtures = new Map(), contexts = new Map();\nconst training = evidence.recordings[evidence.training]?.pairs || [];\nfunction remember(map, id, response) {\n  if (!map.has(id)) map.set(id,new Map());\n  map.get(id).set(key(response), response);\n}\nlet prior;\nfor (const [request,reply,adjacent] of training) {\n  const id=key(request);\n  remember(fixtures,id,reply);\n  if (adjacent && prior) remember(contexts,key([prior,id]),reply);\n  prior=id;\n}\nfunction createController() {\n  let previous;\n  return {\n    reset(){previous=undefined;},\n    exchange(request) {\n      const id=key(request);\n      const all=fixtures.get(id);\n      const conditional=previous && contexts.get(key([previous,id]));\n      previous=all?id:undefined;\n      if (!all) return {state:'unknown'};\n      const choices=conditional?.size===1?conditional:all;\n      if (choices.size!==1) return {state:'ambiguous',variants:choices.size};\n      return {state:'observed',frame:[...choices.values().next().value],contextual:all.size>1};\n    }\n  };\n}\nclass OfflineDriver {\n  constructor(controller=createController()){this.controller=controller;}\n  reset(){this.controller.reset();}\n  decode(frame){\n    if(!Array.isArray(frame)||frame.length!==5||typeof frame[4]!=='string'||!/^([a-f0-9]{2})+$/i.test(frame[4]))\n      throw Error('Invalid fixture frame');\n    return {protocol:frame[0],endpoint:frame[1],channel:frame[2],stream:frame[3],bytes:Buffer.from(frame[4],'hex')};\n  }\n  replay(index){\n    if(!Number.isInteger(index)||!training[index])throw Error('Missing recorded request');\n    const result=this.controller.exchange(training[index][0]);\n    return result.state==='observed'?this.decode(result.frame):result;\n  }\n  execute(){throw Error('Hardware execution is disabled');}\n}\nfunction regression(){\n  const controller=createController();\n  const report={fixtures:fixtures.size,trainingPairs:training.length,tests:[],hardwareReady:false};\n  for (const r of evidence.recordings){\n    if (r.excluded||r.sample===evidence.training||!r.pairs.length)continue;\n    const row={sample:r.sample,pairs:r.pairs.length,unpaired:r.unpaired,exact:0,unknown:0,ambiguous:0,different:0};\n    controller.reset();\n    for (const [req,reply,adjacent] of r.pairs){\n      if(!adjacent)controller.reset();\n      const result=controller.exchange(req);\n      if(result.state!=='observed')row[result.state]++;\n      else if(key(result.frame)===key(reply))row.exact++;\n      else row.different++;\n    }\n    report.tests.push(row);\n  }\n  report.complete=report.tests.length>0&&report.tests.every(r=>r.exact===r.pairs&&!r.unpaired);\n  return report;\n}\nmodule.exports={createController,OfflineDriver,evidence,regression};\nif(require.main===module){\n  const assert=require('node:assert/strict');\n  assert.throws(()=>new OfflineDriver().execute(),/disabled/);\n  assert.equal(createController().exchange([]).state,'unknown');\n  const result=regression();\n  console.log(JSON.stringify(result,null,2));\n  if(process.argv.includes('--strict')&&!result.complete)process.exitCode=1;\n}\n";
// Standalone, local-only CommonJS adapter. No hardware or network dependencies.
export function driverSource(bundle:any){
  const {base,study,captures}=read(bundle);
  const compact=(f:any)=>[f.protocol??null,f.endpoint??null,f.channel??null,f.stream??null,f.hex.toLowerCase()];
  const recordings=captures.map((c,i)=>{
    const indices=pairs(c.frames);
    const retain=i===study.training||study.quality[i].duplicateOf<0;
    return {sample:i,excluded:!retain,unpaired:c.frames.length-indices.length*2,
      pairs:retain?indices.map(j=>[compact(c.frames[j]),compact(c.frames[j+1]),indicesAdjacent(j,c.frames)]):[]};
  });
  function indicesAdjacent(j:number,frames:any[]){
    return j>=2&&frames[j-2].direction==='out'&&frames[j-1].direction==='in'&&pairs(frames.slice(j-2,j)).length===1;
  }
  const data={training:study.training,recordings,observedFrames:base.length,
    conversions:study.emission.rules,protocols:study.discovery.protocols,remaining:study.discovery.next,
    summaries:study.discovery.cards};
  return DRIVER_TEMPLATE.replace('/*DATA*/',()=>JSON.stringify(data));
}

import {discoveryLines} from '../../src/services/laserEvidenceDashboard';
import {compressedSummary} from '../../src/services/laserEvidenceReview';
import {eventNames,correlate} from '../../src/services/laserEvidenceCorrelation';
export async function specification(a:ReturnType<typeof read>){
  const d=a.study.discovery;
  const lines=['# Driver evidence specification','',
    'Offline observations only. Command meanings, calibration and physical behavior require independent verification. References use one-based recording and frame numbers. Byte offsets start at zero.',
    '',...d.cards.map(x=>'- '+x.name+' ('+x.state+') — '+x.value),'','## Identity and framing','',...discoveryLines(d).map(x=>'- '+x)];
  for(const c of d.containers.filter(x=>['gzip','zlib'].includes(x.hint)).slice(0,8)){
    lines.push('- Recording '+c.capture+' frame '+c.frame+' — '+await compressedSummary(a.inputs[c.capture-1].frames[c.frame-1].hex));
  }
  lines.push('','## Request dictionary','',
    'Each entry points to the exact bytes in the original bundle. Confidence describes observed replies only. A repeated reply does not establish command meaning.',
    '','|ID|Recording / frame|Bytes|Reply frames (count)|Evidence|Variable reply offsets|','|---|---|---|---|---|---|');
  (a.study.fixtures??[]).forEach((x,i)=>{
    const replies=x.replies.map(r=>(r.index+1)+' ('+r.count+')');
    lines.push('|Q'+(i+1)+'|'+(a.study.training+1)+' / '+(x.request+1)+'|'+a.base[x.request].hex.length/2+'|'+replies.join(', ')+'|'+
      (replies.length>1?'ambiguous':x.replies[0].count>1?'repeated':'single')+'|'+(x.sameShape?x.variableOffsets.join(', ')+(x.limited?'…':''):'shape changes')+'|');
  });
  lines.push('','## Manufacturer events','');
  let count=0;
  for(const [i,c] of a.captures.entries()){
    if(!Array.isArray(c.markers))continue;
    const markers=c.markers.filter(m=>eventNames.has(m?.label)&&Number.isSafeInteger(m.us)&&Number.isSafeInteger(m.precisionUs)).slice(0,512);
    for(const r of correlate({frames:c.frames,markers}).rows){
      lines.push('- '+r.label+' — recording '+(i+1)+(r.index==null?'':', frame '+(r.index+1)+', offset '+r.offsetUs+' µs')+' ('+r.status+(c.markersLimited?', partial':'')+')');
      count++;
    }
  }
  if(!count)lines.push('No timestamped action labels. Command semantics unknown.');
  lines.push('','## Setting conversions','');
  for(const r of a.study.emission.rules){
    lines.push('- '+r.label+' candidate — '+r.encoding+', '+(r.le?'little':'big')+' endian, offset '+r.offset+
      ', '+(r.inverse?'inverse':'direct')+' scale '+r.scale+', '+r.training+' training samples, held-out sample '+(r.heldOut+1)+
      ' predicted '+r.predicted+' vs observed '+r.observed);
  }
  if(!a.study.emission.rules.length)lines.push('No conversion passed a held-out comparison.');
  lines.push('','## Missing capabilities and next tests','',...a.request.areas.map(x=>'- '+x),...d.next.map(x=>'- '+x.task));
  return lines.join('\n')+'\n';
}
