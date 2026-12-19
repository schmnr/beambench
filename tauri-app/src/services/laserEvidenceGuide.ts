import { uploadWindows } from './laserEvidenceSweep';
import { decodeText, inspectText } from './laserEvidenceFormats';
import type { Evidence, Transport } from './laserEvidence';
import type { Frame } from './laserEvidenceFrames';
import type { Session, ProjectSample } from './laserEvidenceSessions';
import type { OnboardingDossierInput } from '../types/onboarding';
import { correlate } from './laserEvidenceCorrelation';

export const parameters=['width','height','x','y','power','speed','frequency','pulse','passes','source'] as const;
export type Parameter=typeof parameters[number];
export type Setting={parameter:Parameter;value:number;unit:string};
export const units:Record<Parameter,string[]>={
  width:['mm','in'],height:['mm','in'],x:['mm','in'],y:['mm','in'],power:['%','W'],
  speed:['mm/s','mm/min'],frequency:['kHz','Hz'],pulse:['ns','µs'],passes:['count'],source:['index']
};

function diff(a:string,b:string){
  const offsets:number[]=[];
  let count=0;
  for(let i=0;i<Math.min(a.length,b.length);i+=2) if(a.slice(i,i+2)!==b.slice(i,i+2)){
    if(offsets.length<64)offsets.push(i/2);
    count++;
  }
  return {offsets,count,truncated:count>offsets.length,lengthDelta:(b.length-a.length)/2};
}
const shape=(f:Frame)=>[f.channel,f.stream,f.endpoint,f.protocol,f.hex.length].join('/');
const key=(f:Frame)=>shape(f)+'/'+f.hex;
export function linkedProject(s:Session,e:Evidence){
  return e.projects?.find(p=>p.sha256===s.project);
}

// Compare like-for-like outbound sequences only. Never realign by guessing past insertions.
export function compareSettings(e:Evidence){
  const background=new Set(e.idle?.trace.frames?.filter(f=>f.direction==='out').map(key));
  const linked=(e.sessions??[]).flatMap((s,i)=>{
    const p=linkedProject(s,e),v=s.setting;
    if(!p||!v||!Number.isFinite(v.value)||!units[v.parameter]?.includes(v.unit))return [];
    const out=(s.trace.frames??[]).map((f,index)=>({f,index})).filter(({f})=>f.direction==='out'&&!background.has(key(f)));
    return [{p,v,i,out}];
  });
  return linked.flatMap((a,i)=>linked.slice(i+1).flatMap(b=>{
    if(a.v.parameter!==b.v.parameter||a.v.unit!==b.v.unit||a.v.value===b.v.value||a.p.sha256===b.p.sha256)return [];
    const aligned=a.out.length>0 && a.out.length===b.out.length && a.out.every(({f},j)=>shape(f)===shape(b.out[j].f));
    const changed=[];
    let messages=0;
    if(aligned) for(const [j,x] of a.out.entries()){
      const y=b.out[j];
      if(x.f.hex===y.f.hex)continue;
      messages++;
      if(changed.length<32)changed.push({left:x.index,right:y.index,...diff(x.f.hex,y.f.hex)});
    }
    return [{left:a.i,right:b.i,parameter:a.v.parameter,unit:a.v.unit,values:[a.v.value,b.v.value],
      project:diff(a.p.hex,b.p.hex),aligned,messages:aligned?messages:null,changed,truncated:messages>changed.length,verified:false}];
  }));
}

export function coverage(e:Evidence,d:OnboardingDossierInput,transport:Transport){
  const sessions=e.sessions??[],pairs=compareSettings(e);
  const sampled=new Set(sessions.flatMap(s=>uploadWindows({...s.trace,source:s.source,frames:s.trace.frames??[],readings:s.readings})
    .flatMap(w=>[...w.settings,...w.visible,...w.manual].map(v=>v.parameter))));
  const duplex=(fs:Frame[]=[])=>fs.some(f=>f.direction==='out')&&fs.some(f=>f.direction==='in');
  const rows:{area:string;state:'missing'|'partial'|'collected'|'review'|'unavailable'}[]=[];
  const add=(area:string,collected:boolean,partial=false,review=false)=>{
    rows.push({area,state:review?'review':collected?'collected':partial?'partial':'missing'});
  };
  if(transport!=='file'){
    const observed=(label:string)=>sessions.some(s=>s.observed===label&&duplex(s.trace.frames));
    add('idle',duplex(e.idle?.trace.frames)||observed('idle'),!!e.idle);
    add('connect',duplex(e.connect?.trace.frames),!!e.connect);
  }
  add('settings',!!e.configuration?.length,!!e.settings);
  add('firmware',!!e.firmware?.trim() || !!e.configuration?.some(c=>c.fields.firmwareVersion),!!e.configuration?.some(c=>c.fields.versionHints));
  add('projects',(e.projects?.length??0)>1,!!e.projects?.length||!!e.trials?.some(t=>t.source==='export'));
  const usable=sessions.filter(s=>duplex(s.trace.frames));
  const events=usable.flatMap(s=>correlate(s.trace,e.idle?.trace.frames).rows.filter(x=>x.status==='candidate'&&x.replyIndex!==undefined).map(x=>x.label));
  const has=(labels:string[])=>sessions.some(s=>labels.includes(s.observed)||s.trace.markers?.some(m=>labels.includes(m.label)));
  if(transport!=='file')add('sessions',usable.length>0,!!sessions.length);
  for(const k of ['geometry','power','speed','frequency','pulse'] as const){
    if((k==='frequency'||k==='pulse') && d.motion_kind!=='galvo' && !sampled.has(k) && !sessions.some(s=>linkedProject(s,e)&&s.setting?.parameter===k))continue;
    const matches=(p:Parameter)=>k==='geometry'?['width','height','x','y'].includes(p):k===p;
    add(k,pairs.some(p=>matches(p.parameter)&&p.aligned&&!!p.messages),[...sampled].some(matches)||sessions.some(s=>linkedProject(s,e)&&s.setting&&matches(s.setting.parameter))||
      (k==='geometry'&&!!e.trials?.some(t=>t.task==='width'||t.task==='position')));
  }
  if(transport!=='file'){
    for(const label of ['upload','start','pause','resume','stop','complete','stateError','disconnected']){
      add(label,events.includes(label),has([label]));
    }
    if(d.motion_kind==='galvo'||e.followupFeatures?.includes('frame')||has(['frame','preview'])||e.supplements?.some(s=>s.feature==='frame')){
      const frameDuplex=usable.some(s=>s.observed==='frame'||s.observed==='preview')||events.includes('preview')||!!e.supplements?.some(s=>s.feature==='frame');
      add('frame',frameDuplex,has(['frame','preview']));
    }
  }
  for(const k of ['camera','focus','rotary','sources','interlock','work_light'] as const){
    const flag={camera:d.peripherals?.camera,focus:d.peripherals?.autofocus,rotary:d.peripherals?.rotary,
      sources:d.motion_kind==='galvo',interlock:d.peripherals?.door_interlock,
      work_light:Boolean(e.followupFeatures?.includes('work_light'))}[k];
    const field={camera:'cameraMatrices',focus:'pointTables',rotary:'rotaryDiameterMm',sources:'sourceProfiles',interlock:'coverSetting',work_light:'workLight'}[k];
    const config=e.configuration?.some(c=>c.fields[field]);
    const owner=e.outcomes?.[k];
    const sessionObserved=usable.some(s=>s.observed===k||(k==='sources'&&s.observed==='source'));
    if(!flag&&!config&&!owner&&!sessionObserved&&!e.supplements?.some(s=>s.feature===k))continue;
    if(owner==='unavailable')rows.push({area:k,state:'unavailable'});
    else add(k,sessionObserved||!!e.supplements?.some(s=>s.feature===k),!!config||owner==='documented'||owner==='matches',owner==='different');
  }
  add('validation',!!e.build&&e.validation==='statusMatches',!!e.validation||!!e.build,['statusDiffers','regression'].includes(e.validation??''));
  const pending=rows.filter(r=>r.state!=='collected'&&r.state!=='unavailable');
  return {rows,next:pending.find(r=>r.state==='review')?.area??pending[0]?.area,
    collected:rows.filter(r=>r.state==='collected').length,verified:false};
}

// Match a complete file contained in an individual outbound payload. Never guess by file order.
export function projectHint(s:Session,items:ProjectSample[]){
  const payloads=s.trace.frames?.filter(f=>f.direction==='out')??[];
  const hits=items.filter(p=>p.bytes>=32 && new Set(p.hex.slice(0,256).match(/../g)).size>=8 &&
    payloads.some(f=>{
      if(f.hex.length<p.hex.length)return false;
      const i=f.hex.indexOf(p.hex);
      return i>=0 && i%2===0;
    }));
  return hits.length===1?hits[0]:undefined;
}

// Ignore ambiguous multi-layer values and never infer a unit from a field name alone.
export function settingHints(item:ProjectSample):Setting[]{
  if(item.bytes>262144||item.hex.length!==item.bytes*2)return [];
  return inspectText(decodeText(item.hex)).settings;
}
