import {compareControllers,layouts as binaryLayouts} from './laserEvidenceReview';
import type { Capture,offlineStudy } from './laserEvidenceOffline';
import type { emissionStudy } from './laserEvidenceEmission';
import { protocolStudy } from './laserEvidenceProtocol';
import { routeId } from './laserEvidenceFormats';

type Study=ReturnType<typeof offlineStudy>&{emission:ReturnType<typeof emissionStudy>};
const names=['power','frequency','pulse'] as const;
type Inventory={recognizedApp?:boolean;areas?:{area:string;projects:number;settings:number;limited:boolean}[]};
function inventory(config:{fields:Record<string,unknown>}[]){
  const found=config.map(c=>c?.fields?.inventory).find(Boolean) as Inventory|undefined;
  const areas=Array.isArray(found?.areas)?found.areas.filter(x=>x&&
    ['root','projects','jobs','examples','samples','exports','config','settings','profiles'].includes(x.area)&&
    [x.projects,x.settings].every(n=>Number.isInteger(n)&&n>=0&&n<=1024)).slice(0,9)
    .map(({area,projects,settings,limited})=>({area,projects,settings,limited:!!limited})):[];
  return {recognized:found?.recognizedApp===true,areas,records:config.length};
}
function compareLevels(inputs:Capture[],study:Study){
  const jobs=study.emission.jobs;
  return names.map((parameter,i)=>{
    const groups=new Map<string,typeof jobs>();
    for(const j of jobs){
      if(j.values[i]==null||j.span?.limited)continue;
      const key=JSON.stringify(j.values.filter((_,k)=>k!==i));
      if(!groups.has(key))groups.set(key,[]);
      groups.get(key)!.push(j);
    }
    const distinct=(group:typeof jobs)=>new Set(group.map(j=>j.values[i])).size;
    const group=[...groups.values()].sort((a,b)=>distinct(b)-distinct(a))[0]??[];
    const levels=distinct(group);
    const matches=study.emission.rules.filter(r=>r.label===parameter);
    const changes:{packet:number;offset:number;distinct:number;stableOnRepeats:boolean}[]=[];
    const rows=group.map(j=>{
      const frames=inputs[j.capture].frames;
      return (j.span?frames.slice(j.span.start,j.span.end):frames).filter(f=>f.direction==='out');
    });
    const aligned=levels>=2&&!!rows[0]?.length&&rows.every(row=>row.length===rows[0].length&&row.every((f,n)=>
      f.hex.length===rows[0][n].hex.length&&routeId(f)===routeId(rows[0][n])));
    let varying=0,unstable=0,limited=false;
    if(aligned){
      let budget=65536;
      scan:for(let packet=0;packet<rows[0].length;packet++){
        for(let offset=0;offset<rows[0][packet].hex.length/2;offset++){
          if(--budget<0){limited=true;break scan;}
          const values=rows.map(row=>row[packet].hex.slice(offset*2,offset*2+2));
          const count=new Set(values).size;
          if(count<2)continue;
          varying++;
          const consistent=new Set(values.map((v,k)=>v+'/'+group[k].values[i])).size===levels;
          if(!consistent){unstable++;continue;}
          if(changes.length<64)changes.push({packet,offset,distinct:count,stableOnRepeats:levels<group.length});
        }
      }
    }
    return {parameter,levels,samples:group.map(j=>j.index),aligned,changes,varying,unstable,
      limited:limited||varying-unstable>64,conversions:matches.length,needed:Math.max(0,4-levels)};
  });
}
export function discovery(inputs:Capture[],study:Study,config:{fields:Record<string,unknown>}[]=[],transport?:string,usb?:{vendor:number;product:number},blind=false){
  const software=inventory(config);
  const comparisons=compareLevels(inputs,study);
  const protocols=protocolStudy(inputs);
  const next:{area:string;task:string}[]=[];
  const add=(area:string,task:string)=>next.push({area,task});
  const quality=study.quality.filter(q=>q.duplicateOf<0);
  const paired=quality.reduce((a,b)=>a+b.pairs,0);
  const tests=(study.tests??[]).flatMap(t=>t.duplicate||!t.pairs?[]:[t]);
  const total=tests.reduce((a,b)=>a+b.pairs,0),exact=tests.reduce((a,b)=>a+b.contextExact,0);
  const strict=tests.reduce((a,b)=>a+b.strictExact,0);
  const unresolved=tests.reduce((a,b)=>a+b.unresolved,0);
  const unpaired=tests.reduce((a,b)=>a+b.unpaired,0);
  const variants=study.fixtures?.filter(f=>f.replies.length>1).length??0;
  const unique=study.fixtures?.length??0;
  const layouts=protocols.flatMap(x=>x.routes).filter(r=>r.sizes.length||r.counters.length||r.checksums.length);
  const jobs=study.emission.jobs.filter(j=>j.span);
  const file=transport==='file';
  if(!file){
    if(!quality.some(q=>q.action==='connect'&&q.pairs))add('connect','Add an existing connection recording with both directions.');
    if(!quality.some(q=>q.action==='idle'&&q.pairs))add('idle','Record idle traffic separately to identify background requests.');
    if(paired&&!total&&next.length===0)add('sessions','Add a separate recording for testing. Duplicate captures do not count.');
    if(unpaired)add('sessions','Review unpaired transfers ('+unpaired+'). Look for a complete existing recording including the start and end.');
    if(unresolved)add('sessions','Check the preceding request for ambiguous replies ('+unresolved+'). The simulator declined to guess.');
    if(total&&exact<total)add('sessions','Review '+(total-exact)+' unmatched replies. Compare a repeat of the same observed activity.');
  }
  if(!software.records)add('settings','Choose the manufacturer application folder to search for settings and project locations.');
  if(!jobs.length)add('projects','Import saved job exports or an existing recording with an upload.');
  else for(const c of comparisons){
    if(!c.levels&&c.parameter!=='power'&&!comparisons.some(x=>x.parameter!=='power'&&x.levels))continue;
    if(c.needed)add(c.parameter,'Look for '+c.needed+' more distinct '+c.parameter+' values in existing exports with the other known settings fixed.');
    else if(!c.conversions)add(c.parameter,'Check '+c.parameter+' labels and packet alignment. No conversion predicted the reserved sample.');
    else if(c.conversions>1)add(c.parameter,'Compare another independently labeled '+c.parameter+' value to distinguish '+c.conversions+' candidate encodings.');
  }
  if(!next.length)add('sessions','Review the evidence and compare an independent recording before drawing conclusions.');
  const controllers=blind?[]:compareControllers(inputs,usb);
  const containers=binaryLayouts(inputs);
  const cards=[
    ...blind ? [] : [{name:'Controller catalogue',value:controllers.filter(c=>c.device||c.recordings.length).length+' possible matches across '+controllers.length+' models',state:'candidate'}],
    {name:'Recordings',value:quality.length+' distinct · '+(study.quality.length-quality.length)+' duplicate',state:quality.length?'observed':'missing'},
    {name:'Software',value:(software.recognized?'Recognized application · ':'')+software.records+' configuration source(s)',state:software.records?'observed':'missing'},
    {name:'Protocol',value:layouts.length+' routes with structural clues · '+paired+' request/reply pairs',state:layouts.length?'candidate':paired?'partial':'missing'},
    {name:'Job samples',value:jobs.length+' possible uploads or exports',state:jobs.length?'candidate':'missing'},
    {name:'Offline replay',value:unique+' requests · '+variants+' with multiple replies',state:unique?'observed':'missing'},
    {name:'Separate tests',value:total?strict+' / '+total+' exact without guessing · '+unresolved+' ambiguous · '+unpaired+' unpaired':'No independent pairs',state:total?(strict===total&&!unpaired?'matched':'partial'):'missing'},
    {name:'Prediction with fallback',value:total?exact+' / '+total+' including the most common reply for ambiguous cases':'No comparison available',state:total?'estimate':'missing'},
    {name:'Physical behavior',value:'No hardware control generated',state:'unverified'}
  ];
  return {cards,controllers,containers,software,protocols,comparisons,next,score:{strict,total,exact,unresolved,unpaired},training:study.training,hardwareReady:false};
}

export function discoveryLines(d:ReturnType<typeof discovery>){
  const rows=d.software.areas.map(a=>a.area+' · '+a.projects+' possible project files · '+a.settings+' settings files'+(a.limited?' (partial scan)':''));
  for(const c of d.controllers)if(c.device||c.recordings.length)rows.push(c.model+' · '+c.confidence+(c.device?' · USB identifier':'')+(c.recordings.length?' · reply banner in '+c.recordings.join(', '):''));
  for(const c of d.containers)rows.push('Recording '+c.capture+' · frame '+c.frame+' · possible '+c.hint);
  for(const c of d.comparisons){
    if(!c.levels)continue;
    const offsets=c.changes.slice(0,10).map(v=>(v.packet+1)+'/'+v.offset).join(', ');
    rows.push(c.parameter+' · '+c.levels+' distinct levels · '+c.conversions+' candidate conversions · '+
      (c.aligned?c.varying+' varying bytes, '+c.unstable+' unstable on repeats'+(offsets?' · packet/offset '+offsets:''):'no aligned comparison'));
  }
  for(const p of d.protocols){
    const prefix='Recording '+(p.capture+1)+' · ';
    if(p.ackCandidates.length)rows.push(prefix+p.ackCandidates.length+' possible common acknowledgements');
    for(const r of p.routes){
      const clues=[...r.checksums,...r.counters.map(x=>'counter at '+x),...r.sizes.map(x=>x.encoding+' length at '+x.offset+' plus '+x.extra)];
      if(clues.length)rows.push(prefix+r.direction+' from frame '+(r.first+1)+' · '+clues.join(', '));
    }
  }
  return rows;
}
