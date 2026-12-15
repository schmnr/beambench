import type { Frame } from './laserEvidenceFrames';
type Recording = { frames?: Frame[]; markers?: Marker[]; markersLimited?: boolean; repeat?: Recording };
export const eventNames = new Set(['fileRead','fileWrite','stateError','disconnected','open','close','initialize','version','identity','capabilities','otherRead','preview',
  'previewStop','start','upload','pause','resume','stop','complete','status','focus','position','parameters','source']);

export type Marker = { setting?:import('./laserEvidenceGuide').Setting; label:string; us:number; precisionUs:number };
type Match = { label:string; us:number; precisionUs:number; index?:number; replyIndex?:number; offsetUs?:number;
  alternatives:number[]; status:'missing'|'ambiguous'|'background'|'candidate'|'repeated'; repeatIndex?:number };
const signature = (f:Frame) => [f.direction,f.endpoint,f.protocol,f.channel,f.stream,f.hex].join('/');

function associate(trace:Recording, baseline:Set<string>):Match[] {
  const frames=trace.frames??[];
  const markers=(trace.markers??[]).filter(m=>m.label!=='visible');
  const sent=frames.map((f,i)=>({f,i})).filter(({f})=>f.direction==='out');
  return markers.map((m,n)=>{
    const next=markers[n+1];
    const base:Match={label:m.label,us:m.us,precisionUs:m.precisionUs,status:'missing',alternatives:[]};
    const close=sent.filter(({f})=>f.us>=m.us-2000 && f.us<=m.us+50000);
    if(!close.length)return base;
    const ranked=close.sort((a,b)=>Math.abs(a.f.us-m.us)-Math.abs(b.f.us-m.us));
    const {i,f}=ranked[0];
    const delay=f.us-m.us;
    const tolerance=Math.max(500,m.precisionUs);
    const conflict=ranked.filter(({f})=>Math.abs(f.us-m.us)<=Math.abs(delay)+tolerance);
    const reply=frames[i+1];
    const tied=conflict.length>1 || (next && next.us<=f.us) || markers[n-1]?.us===m.us;
    return {...base,index:i,offsetUs:delay,
      alternatives:conflict.slice(1,6).map((x)=>x.i),
      replyIndex:reply?.direction==='in' && reply.us-f.us<=50000 && (reply.channel===f.channel||(/^[0-7][0-9a-f]$/i.test(f.channel??'')&&/^[89a-f][0-9a-f]$/i.test(reply.channel??''))) && reply.stream===f.stream && reply.protocol===f.protocol ? i+1 : undefined,
      status:baseline.has(signature(f))?'background':tied?'ambiguous':'candidate'};
  });
}

export function correlate(trace:Recording,background:Frame[]=[]){
  const baseline=new Set(background.map(signature));
  const rows=associate(trace,baseline);
  const again=trace.repeat?associate(trace.repeat,baseline):[];
  const left=trace.frames??[],right=trace.repeat?.frames??[];
  const duplicate=!!left.length && left.length===right.length && left.every((f,i)=>f.us===right[i].us && signature(f)===signature(right[i]));
  for(const group of [rows,again]){
    const seen=new Map<number,Match>();
    for(const r of group)if(r.index!==undefined){
      const prev=seen.get(r.index);
      if(prev) { r.status='ambiguous';prev.status='ambiguous'; }
      seen.set(r.index,r);
    }
  }
  const used=new Set<number>();
  if(!duplicate)for(const r of rows){
    if(r.status!=='candidate'||r.index===undefined||r.replyIndex===undefined)continue;
    const key=signature(left[r.index]);
    const partner=again.find(x=>x.status==='candidate' && x.label===r.label && x.index!==undefined && !used.has(x.index)
      && x.replyIndex!==undefined && signature(right[x.index])===key
      && right[x.replyIndex].hex.length===left[r.replyIndex!].hex.length && right[x.replyIndex].endpoint===left[r.replyIndex!].endpoint);
    if(partner?.index!==undefined) {
      r.status='repeated';r.repeatIndex=partner.index;used.add(partner.index);
    }
  }
  return { rows,again,duplicate,limited:!!(trace.markersLimited||trace.repeat?.markersLimited),
    repeated:rows.filter(r=>r.status==='repeated').length,causalMeaningVerified:false };
}
