import { structuredDocument } from './laserEvidenceFormats';
import type { Frame } from './laserEvidenceFrames';
type Row={frame:number;offset:number;width:number;kind:string;hex:string};
const u8=(s:string,i:number)=>Number.parseInt(s.slice(2*i,2*i+2),16);
const u16=(s:string,i:number)=>u8(s,i)*256+u8(s,i+1);
const route=(f:Frame)=>JSON.stringify([f.endpoint,f.channel,f.protocol,f.stream]);
type Point=[number,number];

// Require an exact record walk from a common header to a common trailer.
// Learn a boundary from repeated self-sized records before accepting short packets.
function walk(hex:string,frame:number,start:number,tail:number){
  const end=hex.length/2-tail;
  const rows:Row[]=[];
  let pos=start;
  while(pos<end){
    const width=u8(hex,pos+2);
    if(!Number.isInteger(width)||width<4||pos+width>end)return [];
    rows.push({frame,offset:pos,width,kind:hex.slice(pos*2,pos*2+4),hex:hex.slice(pos*2,(pos+width)*2)});
    pos+=width;
  }
  return rows;
}
export function recordGroups(frames:Frame[]){
  const routes=new Map<string,number[]>();
  frames.forEach((f,i)=>{
    if(f.direction!=='out')return;
    const k=route(f);
    if(!routes.has(k)&&routes.size<64)routes.set(k,[]);
    routes.get(k)?.push(i);
  });
  return [...routes.values()].flatMap(indices=>{
    const seen=new Set<string>();
    const sample=indices.filter(i=>{
      const h=frames[i].hex;
      if(h.length<24||h.length>8192||seen.has(h)||structuredDocument(h))return false;
      seen.add(h);return true;
    }).sort((a,b)=>frames[b].hex.length-frames[a].hex.length).slice(0,12);
    let best:{start:number;tail:number;score:number;prefix:string}|undefined;
    for(let start=0;start<=16;start++)for(let tail=0;tail<=8;tail++){
      let score=0,strong=false;
      const prefixes=new Set<string>();
      for(const i of sample){
        const h=frames[i].hex,rows=walk(h,i,start,tail);
        if(!rows.length)continue;
        const counts=new Map<string,number>();
        for(const r of rows){
          const k=r.kind+'/'+r.width,n=(counts.get(k)??0)+1;
          counts.set(k,n);
          if(n>=3)strong=true;
        }
        prefixes.add(h.slice(0,Math.min(2,start)*2));
        score+=rows.length+4;
      }
      if(strong&&prefixes.size===1&&score>(best?.score??0))best={start,tail,score,prefix:[...prefixes][0]};
    }
    if(!best)return [];
    const {start,tail,prefix}=best;
    const rows:Row[]=[];
    let rejected=0,packets=0;
    for(const i of indices){
      const h=frames[i].hex;
      const records=h.startsWith(prefix)&&!structuredDocument(h)?walk(h,i,start,tail):[];
      if(!records.length){rejected++;continue;}
      packets++;
      for(const r of records)rows.push(r);
    }
    const counts=new Map<string,number>();
    for(const r of rows){
      const key=r.kind+'/'+r.width;
      counts.set(key,(counts.get(key)??0)+1);
    }
    return [{start,tail,packets,rejected,rows,types:[...counts.entries()].slice(0,64)}];
  });
}

export function describeRecords(frames:Frame[]){
  return recordGroups(frames).map(({start,tail,packets,rejected,types,rows})=>({
    first:rows[0].frame,start,tail,packets,rejected,types,total:rows.length,verified:false
  }));
}

function points(plan:unknown):plan is Point[]{
  return Array.isArray(plan)&&plan.length<=8192&&plan.every(p=>Array.isArray(p)&&p.length===2&&p.every(x=>Number.isFinite(x)&&Math.abs(x)<1e7));
}
function fit(raw:Point[],mm:Point[]){
  const mean=(a:Point[],i:number)=>a.reduce((sum,p)=>sum+p[i],0)/a.length;
  const x=mean(raw,0),y=mean(raw,1);
  let xx=0,xy=0,yy=0;
  for(const [a,b] of raw){xx+=(a-x)**2;xy+=(a-x)*(b-y);yy+=(b-y)**2;}
  const det=xx*yy-xy*xy;
  if(det<=1e-8*xx*yy||det<=0)throw Error('Reference points must span both dimensions');
  const coefficients=[0,1].map(i=>{
    const z=mean(mm,i);
    let xz=0,yz=0;
    raw.forEach(([a,b],j)=>{xz+=(a-x)*(mm[j][i]-z);yz+=(b-y)*(mm[j][i]-z);});
    return [(xz*yy-yz*xy)/det,(yz*xx-xz*xy)/det,z];
  });
  if(Math.abs(coefficients[0][0]*coefficients[1][1]-coefficients[1][0]*coefficients[0][1])<1e-14)
    throw Error('Reference positions are degenerate');
  return ([a,b]:Point)=>coefficients.map(([u,v,z])=>u*(a-x)+v*(b-y)+z) as Point;
}

export type Reference={
  width:number; axes:Point; anchorIndices:number[]; anchorMm:Point[]; expectedMm:Point[];
  speedMmS?:number[]; originMm?:Point;
};
function series(frames:Frame[],width:number){
  const sets=recordGroups(frames).map(g=>g.rows.filter(r=>r.width===width)).filter(v=>v.length);
  if(sets.length!==1)throw Error('Expected one matching record stream');
  return sets[0];
}
export function measure(reference:Frame[],test:Frame[],r:Reference){
  if(!r||!Number.isInteger(r.width)||r.width<4||r.width>255||!Array.isArray(r.axes)||r.axes.length!==2||
    !r.axes.every(i=>Number.isInteger(i)&&i>=0&&i+1<r.width)||Math.abs(r.axes[0]-r.axes[1])<2||
    !points(r.anchorMm)||!points(r.expectedMm)||!r.expectedMm.length||!Array.isArray(r.anchorIndices)||
    r.anchorIndices.length!==r.anchorMm.length||new Set(r.anchorIndices).size!==r.anchorIndices.length||r.anchorMm.length<4)
    throw Error('Invalid dimensions or anchors');
  const anchors=series(reference,r.width),rows=series(test,r.width);
  if(rows.length!==r.expectedMm.length||!r.anchorIndices.every(i=>Number.isInteger(i)&&anchors[i]))
    throw Error('Plan and record counts do not align');
  const raw=(row:Row):Point=>[u16(row.hex,r.axes[0]),u16(row.hex,r.axes[1])];
  const project=fit(r.anchorIndices.map(i=>raw(anchors[i])),r.anchorMm);
  const computed=rows.map(row=>project(raw(row)));
  const errors=computed.map(([x,y],i)=>Math.hypot(x-r.expectedMm[i][0],y-r.expectedMm[i][1]));
  const span=(a:Point[])=>[0,1].map(j=>Math.max(...a.map(p=>p[j]))-Math.min(...a.map(p=>p[j])));
  const timing=[];
  if(r.speedMmS){
    const speeds=r.speedMmS;
    if(!Array.isArray(speeds)||speeds.length!==rows.length||!speeds.every(v=>Number.isFinite(v)&&v>0)||
      !points([r.originMm]))throw Error('Provide a positive speed per segment and a starting point');
    const durations=r.expectedMm.map(([x,y],i)=>{
      const last=i?r.expectedMm[i-1]:r.originMm!;
      return Math.hypot(x-last[0],y-last[1])*1e6/speeds[i];
    });
    if(new Set(durations.map(Math.floor)).size>=3)for(let j=0;j<r.width-1;j++){
      const hits=rows.filter((row,i)=>u16(row.hex,j)===Math.floor(durations[i])).length;
      if(hits>=rows.length*0.9)timing.push({offset:j,hits,segments:rows.length});
    }
  }
  return {samples:rows.length,referencePoints:r.anchorMm.length,meanError:errors.reduce((a,b)=>a+b,0)/errors.length,
    maxError:Math.max(...errors),expectedSpan:span(r.expectedMm),computedSpan:span(computed),
    timing,computed,errors,physicalAccuracyVerified:false};
}
