import { routeId,textEvidence,replySummary } from './laserEvidenceFormats';
import { uploadWindows,type SweepInput } from './laserEvidenceSweep';
import type { Frame } from './laserEvidenceFrames';
import { recordGroups } from './laserEvidenceMetrics';
import { settingHints, type Setting } from './laserEvidenceGuide';
import type { ProjectSample } from './laserEvidenceSessions';

type Sample=SweepInput & {project?:string;setting?:Setting};
type Meta={fields:Record<string,unknown>};
type Row={scalar?:number;hex:string;frame:number;kind:string;width:number};
const fields=['laserPower','laserFreq','pulseWidth','mopaPulse'] as const;
const labels=['power','frequency','pulse'] as const;
function presets(config:Meta[]){
  return config.slice(0,32).flatMap(c=>{
    const evidence=c?.fields?.penEvidence;
    if(!Array.isArray(evidence))return [];
    return evidence.slice(0,8).flatMap(p=>{
      const rows=p?.groups?.saved;
      if(!Array.isArray(rows)||!rows.length)return [];
      const values=fields.map(key=>[...new Set<number>(rows.slice(0,256).map(r=>r?.[key])
        .filter(n=>Number.isFinite(n)&&n>=0&&n<=1e9))].sort((a,b)=>a-b));
      return [{slots:Math.min(rows.length,256),power:values[0],frequency:values[1],pulse:values[2],mopa:values[3]}];
    });
  });
}
function word(r:Row,i:number,le:boolean){
  const h=r.hex.slice(i*2,i*2+4);
  return parseInt(le?h.slice(2)+h.slice(0,2):h,16);
}
// Single-occurrence records are candidates for per-job parameters, never proof.
function unique(frames:Frame[]){
  const rows=new Map<string,Row|null>();
  for(const g of recordGroups(frames))for(const r of g.rows){
    const f=frames[r.frame];
    const k=JSON.stringify([f.endpoint,f.channel,f.stream,f.protocol,r.kind,r.width]);
    if(rows.has(k))rows.set(k,null);
    else if(rows.size<128)rows.set(k,r);
  }
  return [...rows].flatMap(([key,r])=>r?[{key,r}]:[]);
}
function candidates(frames:Frame[],text:ReturnType<typeof textEvidence>){
  if(text.length){
    const raw=text.flatMap(t=>t.raw.filter(x=>x.field==='s'));
    const out=frames.filter(f=>f.direction==='out');
    if(raw.length!==1||raw[0].values.length!==1||new Set(out.map(routeId)).size!==1)return [];
    return [{key:'S'+routeId(out[0]),r:{frame:0,kind:'S',width:0,hex:'',scalar:raw[0].values[0]} as Row}];
  }
  const records=unique(frames);
  if(records.length)return records;
  const rows=new Map<string,Row|null>();
  frames.forEach((f,frame)=>{
    if(f.direction!=='out'||f.hex.length<4||f.hex.length>8192)return;
    const width=f.hex.length/2,key='packet'+routeId(f)+'/'+width;
    if(rows.has(key))rows.set(key,null);
    else if(rows.size<32)rows.set(key,{width,frame,kind:'packet',hex:f.hex});
  });
  return [...rows].flatMap(([key,r])=>r?[{key,r}]:[]);
}
function* columns(group:Row[]){
  const first=group[0];
  if(first.kind==='S'){
    yield {offset:0,le:false,encoding:'numeric S',y:group.map(r=>r.scalar!),tolerance:1e-6};
    return;
  }
  const buffers=group.map(r=>{
    const data=new Uint8Array(Math.min(128,r.width));
    for(let i=0;i<data.length;i++)data[i]=parseInt(r.hex.slice(i*2,i*2+2),16);
    return new DataView(data.buffer);
  });
  const bound=buffers[0].byteLength;
  for(let offset=first.kind==='packet'?0:3;offset<bound;offset++){
    for(const encoding of ['uint16','uint8','uint32','float32']){
      const size=encoding==='uint8'?1:encoding==='uint16'?2:4;
      if(offset+size>bound)continue;
      for(const le of size===1?[false]:[false,true]){
        const y=buffers.map(d=>size===1?d.getUint8(offset):size===2?d.getUint16(offset,le):
          encoding==='uint32'?d.getUint32(offset,le):d.getFloat32(offset,le));
        if(!y.every(n=>Number.isFinite(n)&&n>=0&&(n===0||n>=1e-7)&&n<=4294967295))continue;
        if(encoding==='float32'&&Math.max(...y)>1e8)continue;
        yield {offset,le,encoding,y,tolerance:encoding==='float32'?0:1};
      }
    }
  }
}
function hypotheses(rows:ReturnType<typeof unique>,freq:number|undefined){
  const levels=[],timers=[];
  for(const {r} of rows){
    if(r.kind==='packet'||r.kind==='S')continue;
    for(const le of [false,true]){
      const words=[];
      for(let offset=4;offset+1<r.width;offset+=2){
        const value=word(r,offset,le);
        const field={frame:r.frame,tag:r.kind,offset,le,value};
        if(value<=255)continue;
        words.push(field);
        if((value & (value-1))===0)continue; // A single set bit is also a plausible flag.
        for(const bits of [10,12,14,16]){
          const max=2**bits-1;
          const percent=Math.round(100*value/max);
          if(percent>0&&percent<100&&Math.abs(value-max*percent/100)<1&&levels.length<24)
            levels.push({...field,bits,percent});
        }
      }
      // Trial assumption: a common unitless preset is kHz and the timer uses whole MHz.
      if(!freq||words.length>8)continue;
      for(const period of words)for(const high of words){
        if(period.offset>=high.offset)continue;
        const clockMHz=Math.round(period.value*freq/1000);
        if(high.value<period.value&&clockMHz>=1&&clockMHz<=200&&Math.abs(period.value-clockMHz*1000/freq)<1&&timers.length<24)
          timers.push({period,high,assumedKHz:freq,clockMHz,highUs:high.value/clockMHz,dutyPercent:100*high.value/period.value});
      }
    }
  }
  return {levels,timers};
}
function normalize(s:Setting){
  if(!Number.isFinite(s.value)||s.value<0)return;
  if(s.parameter==='power'&&s.unit==='%'&&s.value<=100)return s.value;
  if(s.parameter==='frequency'&&s.value>0)return s.unit==='Hz'?s.value/1000:s.unit==='kHz'?s.value:undefined;
  if(s.parameter==='pulse')return s.unit==='ns'?s.value/1000:s.unit==='µs'?s.value:undefined;
}
export function emissionStudy(samples:Sample[],config:Meta[]=[],projects:ProjectSample[]=[]){
  const profiles=presets(config);
  const frequencies=new Set(profiles.flatMap(p=>p.frequency));
  const freq=frequencies.size===1?[...frequencies][0]:undefined;
  const hints=new Map(projects.slice(0,16).flatMap(p=>p&&typeof p.hex==='string'&&p.hex.length<=524288&&
    p.bytes*2===p.hex.length&&typeof p.sha256==='string'&&p.sha256?[[p.sha256,settingHints(p)] as const]:[]));
  const jobs=samples.flatMap((s,capture)=>{
    const spans=uploadWindows(s);
    const single=spans.length<=1;
    return (spans.length?spans:[undefined]).map((span,n)=>{
      const frames=span?s.frames.slice(span.start,span.end):s.frames;
      const text=textEvidence(frames);
      const rows=candidates(frames,text);
      const format=text.length?text.map(t=>t.format).join(' / '):span?.structured?'self-sized records':
        span?.file?'opaque file, layout unknown':span?'possible packet group':'unrecognized';
      const nearby=span?s.frames.slice(n?spans[n-1].end:0,span.end).filter(f=>
        f.direction==='out'&&f.us>=span.us-500000&&f.us<=span.us):[];
      const embedded=projects.slice(0,16).filter(p=>p&&hints.has(p.sha256)&&p.bytes>=32&&
        typeof p.hex==='string'&&nearby.some(f=>f.hex===p.hex));
      const explicit=single&&typeof s.project==='string'&&s.project?s.project:undefined;
      const linked=explicit??(embedded.length===1?embedded[0].sha256:undefined);
      const conflict=embedded.length>1||(explicit&&embedded.length===1&&explicit!==embedded[0].sha256);
      const settings=conflict?[]:[...(linked?hints.get(linked)??[]:[]),...(explicit&&s.setting?[s.setting]:[]),
        ...text.flatMap(t=>t.settings),...(span?.settings??[]),...(span?.visible??[]),...(span?.manual??[])];
      const values=labels.map(k=>{
        const a=new Set(settings.filter(t=>t.parameter===k).map(normalize));
        return a.size===1&&!text.some(t=>t.conflicts.includes(k))?[...a][0]:undefined;
      });
      return {capture,span,text,format,project:linked??('window:'+capture+':'+span?.start),rows,values,...hypotheses(rows,freq)};
    });
  }).map((j,index)=>({...j,index}));
  // Require variation in the preset library and exclude literals that also occur
  // in another job. This is a search hint only, independent of the unit scale.
  const occurrences=new Map<number,Set<number>>();
  const literals=jobs.map(j=>{
    const entries=[];
    for(const {r} of j.rows.filter(x=>x.r.kind!=='packet'))for(let offset=4;offset+1<r.width;offset+=2)for(const le of [false,true]){
      const value=word(r,offset,le);
      if(value<=1)continue;
      const possible=['power','frequency','pulse','mopa'] as const;
      const names=possible.filter(k=>profiles.some(p=>p[k].length>=2&&p[k].includes(value)));
      if(!names.length)continue;
      if(!occurrences.has(value))occurrences.set(value,new Set());
      occurrences.get(value)!.add(j.index);
      if(entries.length<32)entries.push({value,tag:r.kind,offset,le,names});
    }
    return entries;
  });
  const rules=labels.flatMap((label,i)=>{
    const groups=new Map<string,typeof jobs>();
    for(const j of jobs){
      if(j.values[i]===undefined||!j.rows.length||j.span?.limited)continue;
      const k=JSON.stringify(j.values.filter((_,n)=>n!==i));
      if(!groups.has(k))groups.set(k,[]);
      groups.get(k)!.push(j);
    }
    return [...groups.values()].flatMap(linked=>{
      const levels=new Set(linked.map(j=>j.values[i]));
      if(levels.size<4||new Set(linked.map(j=>j.project)).size!==linked.length)return [];
      const hold=linked[linked.length-1];
      if(linked.slice(0,-1).some(j=>j.values[i]===hold.values[i]))return [];
      const matches=[];
      for(const {key,r} of linked[0].rows){
        const group=linked.map(j=>j.rows.find(x=>x.key===key)?.r);
        if(group.some(x=>!x))continue;
        for(const {offset,le,encoding,y,tolerance} of columns(group as Row[])){
          if(r.kind==='S'&&label!=='power')continue;
          if(new Set(y).size!==levels.size||new Set(y.map((v,n)=>v+'/'+linked[n].values[i])).size!==levels.size)continue;
          for(const inverse of label==='frequency'?[false,true]:[false]){
            const x=linked.map(j=>inverse?1/j.values[i]!:j.values[i]!);
            if(!x.every(Number.isFinite))continue;
            const n=x.length-1;
            const fit=x.slice(0,n).reduce((a,v,k)=>a+v*y[k],0)/x.slice(0,n).reduce((a,v)=>a+v*v,0);
            if(!Number.isFinite(fit)||!(fit>0)||!x.every((v,k)=>Math.abs(fit*v-y[k])<=(tolerance||Math.max(1e-9,y[k]*1e-6))))continue;
            if(matches.length<12)matches.push({label,encoding,tag:r.kind,width:r.width,offset,le,inverse,scale:fit,
              training:n,heldOut:linked[n].index,predicted:fit*x[n],observed:y[n]});
          }
        }
      }
      return matches;
    });
  });
  return {profiles,replies:samples.map(s=>replySummary(s.frames)),jobs:jobs.map(({index,capture,span,text,format,values,levels,timers})=>({index,capture,span,text,format,values,levels,timers,presetMatches:literals[index].filter(x=>occurrences.get(x.value)?.size===1)})),rules,physicalOutputVerified:false};
}
export function emissionLines(study:ReturnType<typeof emissionStudy>){
  const lines=study.profiles.map((p,i)=>`Preset file ${i+1}, ${p.slots} slots · power ${p.power.join(', ')} · frequency ${p.frequency.join(', ')} · pulse width ${p.pulse.join(', ')} · MOPA pulse ${p.mopa.join(', ')} (raw values, units and active mode unknown)`);
  study.replies.forEach((r,i)=>{
    if(r.acknowledgements+r.errors+r.status+r.parameters)
      lines.push('Recording '+(i+1)+' · reply lines · '+r.acknowledgements+' acknowledgements, '+r.status+' status reports, '+r.parameters+' numeric settings, '+r.errors+' errors or alarms.'+(r.limited?' Partial scan.':''));
  });
  for(const [i,key] of labels.entries()){
    const levels=new Set(study.jobs.map(j=>j.values[i]).filter(v=>v!=null));
    if(levels.size)lines.push(key+' · '+levels.size+' distinct labeled values. At least four comparable levels are needed.');
  }
  for(const j of study.jobs){
    const prefix='Sample '+(j.index+1)+' · recording '+(j.capture+1)+(j.span?' at '+(j.span.us/1e6).toFixed(3)+' s':'')+' · ';
    lines.push(prefix+j.format+(j.format==='unrecognized'?' · no recognized upload layout. Keep the recording for review.':''));
    for(const t of j.text){
      for(const v of t.settings)lines.push(prefix+'text field · '+v.parameter+' '+v.value+' '+v.unit);
      for(const x of t.raw)lines.push(prefix+x.field+' · '+x.values.join(', ')+' (raw, units unknown)');
      if(t.conflicts.length)lines.push(prefix+'Multiple values for '+t.conflicts.join(', ')+'. No single value selected.');
    }
    if(j.span?.limited)lines.push('Window limit reached. Excluded from conversion checks.');
    j.values.forEach((v,i)=>{if(v!==undefined&&!j.text.some(t=>t.settings.some(s=>s.parameter===labels[i])))lines.push(prefix+labels[i]+' '+v+' '+['%','kHz','µs'][i]+' from linked settings');});
    for(const x of j.presetMatches)lines.push(prefix+'raw '+x.value+' also occurs in '+x.names.join(' / ')+' presets. Field meaning unconfirmed.');
    for(const t of j.timers)lines.push(prefix+'if '+t.assumedKHz+' kHz and '+t.clockMHz+' MHz, possible high time '+t.highUs.toFixed(4)+' µs and duty '+t.dutyPercent.toFixed(3)+'%. Duty does not establish optical power.');
    for(const l of j.levels)lines.push(prefix+'possible '+l.percent+'% if this is a '+l.bits+'-bit linear level. Coincidences are possible.');
  }
  for(const r of study.rules)lines.push(r.label+' · '+r.encoding+(['uint8','numeric S'].includes(r.encoding)?'':' '+(r.le?'little':'big')+' endian')+' · '+(r.inverse?'inverse':'direct')+' scale '+Number(r.scale.toPrecision(7))+' · '+r.training+' training examples, predicted '+r.predicted.toFixed(2)+' vs '+r.observed+' in sample '+(r.heldOut+1)+' at offset '+r.offset+'.');
  if(!study.rules.length)lines.push('No conversion passed a held-out comparison. Compare four distinct values of one setting while the other known settings stay fixed.');
  return lines;
}
