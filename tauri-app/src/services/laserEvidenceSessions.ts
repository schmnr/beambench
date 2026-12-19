import type { Trace } from './laserEvidence';
import { correlate } from './laserEvidenceCorrelation';
import type { Frame } from './laserEvidenceFrames';

export type ProjectSample = { sha256:string; bytes:number; hex:string; copies:number };
export type Session = { readings?:import('./laserEvidenceSweep').Reading[]; project?:string; setting?:import('./laserEvidenceGuide').Setting; trace:Trace; source:'usb'|'import'|'export'; observed:string };
export const observations = ['unspecified','idle','upload','preview','frame','start','pause','resume','stop','complete','focus','source','work_light','rotary','interlock','camera','board_revision','position','parameters','stateError','disconnected'] as const;

export async function projects(files: Pick<File,'size'|'arrayBuffer'>[]) {
  if (!files.length || files.length > 16 || files.some(f=>!f.size) || files.reduce((n,f)=>n+f.size,0)>2097152) throw Error('size');
  const unique = new Map<string, ProjectSample>();
  const hex = (b:ArrayBuffer) => Array.from(new Uint8Array(b),x=>x.toString(16).padStart(2,'0')).join('');
  for (const f of files) {
    const b = await f.arrayBuffer();
    if (b.byteLength!==f.size) throw Error('changed');
    const sha256 = hex(await crypto.subtle.digest('SHA-256',b));
    const prev = unique.get(sha256);
    if (prev) prev.copies++;
    else unique.set(sha256,{sha256,bytes:f.size,hex:hex(b),copies:1});
  }
  return [...unique.values()];
}

export function projectSummary(items:ProjectSample[],allowed:string[] = []) {
  const ref=items[0];
  return items.map(({sha256,bytes,hex,copies},i)=>{
    let prefix=0, suffix=0;
    const max=Math.min(bytes,ref.bytes);
    while(prefix<max && hex.slice(2*prefix,2*prefix+2)===ref.hex.slice(2*prefix,2*prefix+2)) prefix++;
    while(suffix<max-prefix && hex.slice(2*(bytes-suffix-1),2*(bytes-suffix))===
      ref.hex.slice(2*(ref.bytes-suffix-1),2*(ref.bytes-suffix))) suffix++;
    return {sha256,bytes,copies,commonPrefixBytes:i?prefix:undefined,commonSuffixBytes:i?suffix:undefined,
      hex:allowed.includes(sha256)?hex:undefined};
  });
}

export function addSession(list:Session[],item:Session) {
  const result=[...list,item];
  const frames=result.flatMap(x=>x.trace.frames??[]);
  if(!item.trace.frames?.length || result.length>8 || frames.length>8192 ||
     frames.reduce((n,f)=>n+f.hex.length/2,0)>2097152) throw Error('size');
  return result;
}

const route = (f:Frame)=>[f.endpoint,f.channel,f.stream,f.protocol].join('/');
const signature = (f:Frame)=>route(f)+'/'+f.hex;

// A different response to a familiar request is evidence even when no event was logged.
export function inspectSession(trace:Trace, idle:Frame[]=[]) {
  const frames=trace.frames??[];
  const baseline=new Set(idle.filter(f=>f.direction==='out').map(signature));
  const known=new Map<string,Set<string>>();
  const replies=new Map<string,Frame>();
  const seenChanges=new Map<string,number>();
  const changes:{request:number;reply:number;occurrences:number;lastReply:number;reference:number;offsets:number[];truncated:boolean}[]=[];
  const bursts:{first:number;last:number;requests:number;outgoingBytes:number}[]=[];
  const ids=new Map<string,number>();
  let count=0, changed=0, unseen=0, overflow=false;
  function pair(fs:Frame[],i:number) {
    const a=fs[i], b=fs[i+1];
    // USB exports may encode the directional endpoint as a two-digit channel.
    const endpoints = /^[0-7][0-9a-f]$/i.test(a?.channel??'') && /^[89a-f][0-9a-f]$/i.test(b?.channel??'');
    return a?.direction==='out' && b?.direction==='in' && (a.channel===b.channel || endpoints) && a.stream===b.stream &&
      a.protocol===b.protocol && b.us-a.us<=250000 ? b : undefined;
  }
  for(let i=0;i<idle.length;i++){
    const b=pair(idle,i);
    if(b){
      const k=signature(idle[i]);
      if(!known.has(k)) known.set(k,new Set());
      known.get(k)!.add(signature(b));
      replies.set(signature(idle[i])+'|'+route(b)+'|'+b.hex.length,b);
    }
  }
  let burst:typeof bursts[number]|undefined;
  for(let i=0;i<frames.length;i++){
    const a=frames[i];
    if(a.direction!=='out') continue;
    count++;
    const key=signature(a);
    if(!ids.has(key)) ids.set(key,i);
    const b=pair(frames,i);
    const familiar=baseline.has(key);
    if(!familiar) unseen++;
    if(familiar && b && known.get(key)?.has(signature(b))===false){
      changed++;
      const old=replies.get(key+'|'+route(b)+'|'+b.hex.length);
      const routeKey=key+'|'+route(b)+'|'+b.hex;
      const previous=seenChanges.get(routeKey);
      if(previous!==undefined) {
        changes[previous].occurrences++;
        changes[previous].lastReply=i+1;
      } else if(old && changes.length<64){
        seenChanges.set(routeKey,changes.length);
        const offsets:number[]=[];
        for(let j=0;j<b.hex.length && offsets.length<=64;j+=2)
          if(b.hex.slice(j,j+2)!==old.hex.slice(j,j+2)) offsets.push(j/2);
        changes.push({request:i,reply:i+1,occurrences:1,lastReply:i+1,reference:idle.indexOf(old),offsets:offsets.slice(0,64),truncated:offsets.length>64});
      }
    }
    if(familiar) continue;
    if(!burst || a.us-frames[burst.last].us>250000){
      if(bursts.length===128){overflow=true;continue;}
      burst={first:i,last:i,requests:0,outgoingBytes:0};
      bursts.push(burst);
    }
    burst.last=b?i+1:i;
    burst.requests++;
    burst.outgoingBytes+=a.hex.length/2;
  }
  return {hasBaseline:!!baseline.size,requests:count,distinctRequests:ids.size,
    outsideIdle:baseline.size?unseen:null,changedReplies:baseline.size?changed:null,changes,changesLimited:changed>changes.reduce((n,c)=>n+c.occurrences,0),
    bursts,burstsLimited:overflow,timeline:correlate(trace,idle),verified:false};
}

// Cross-reference every distinct outbound message with sessions in which it occurred.
// The first occurrence is an index into the raw recording, never a command template.
export function sessionIndex(sessions:Session[],idle:Frame[] = []) {
  const background=new Set(idle.filter(f=>f.direction==='out').map(signature));
  const seen=new Map<string,{session:number;frame:number;counts:number[];idle:boolean}>();
  const duplicates:number[][]=[];
  sessions.forEach(({trace},session)=>{
    const frames=trace.frames??[];
    for(let j=0;j<session;j++){
      const prior=sessions[j].trace.frames;
      if(prior && prior.length===frames.length && frames.every((f,k)=>f.us===prior[k].us &&
        f.direction===prior[k].direction && signature(f)===signature(prior[k]))) duplicates.push([j,session]);
    }
    frames.forEach((f,frame)=>{
      if(f.direction!=='out')return;
      const k=signature(f);
      if(!seen.has(k))seen.set(k,{session,frame,counts:Array(sessions.length).fill(0),idle:background.has(k)});
      seen.get(k)!.counts[session]++;
    });
  });
  const eventGroups = new Map<string, {label:string; session:number; frame:number; matches:{session:number;frame:number}[]}>();
  sessions.forEach(({trace},session)=>{
    if(duplicates.some(pair=>pair[1]===session))return;
    const frames=trace.frames??[];
    for(const row of correlate(trace,idle).rows){
      if(row.status!=='candidate' || row.index===undefined || row.replyIndex===undefined) continue;
      const reply=frames[row.replyIndex];
      const k=[row.label,signature(frames[row.index]),route(reply),reply.hex.length].join(':');
      if(!eventGroups.has(k))eventGroups.set(k,{label:row.label,session,frame:row.index,matches:[]});
      else {
        const group=eventGroups.get(k)!;
        if(group.session!==session && !group.matches.some(m=>m.session===session))
          group.matches.push({session,frame:row.index});
      }
    }
  });
  const repeatedEvents=[...eventGroups.values()].filter(g=>g.matches.length);
  return {requests:[...seen.values()],duplicates,repeatedEvents,hasBaseline:!!background.size,verified:false};
}
