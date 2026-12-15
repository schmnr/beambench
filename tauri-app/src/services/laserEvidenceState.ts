import { structuredDocument } from './laserEvidenceFormats';
import { describeRecords } from './laserEvidenceMetrics';
import type { Frame } from './laserEvidenceFrames';
import { pairs, sameCapture, type Capture } from './laserEvidenceOffline';

const route=(f:Frame)=>JSON.stringify([f.protocol,f.stream,f.channel,f.endpoint]);
const at=(s:string,i:number)=>Number.parseInt(s.slice(i*2,i*2+2),16);
const word=(s:string,i:number)=>at(s,i)*256+at(s,i+1);
type Block={frame:number;start:number;width:number;tail:number;count:number;kind:string};

// A candidate record starts with two stable bytes followed by its own byte length.
// Require three copies to learn a layout. Only then accept a short final packet.
function blocks(frames:Frame[]){
  const learned=new Map<string,Block>();
  const found:Block[]=[];
  for(const [frame,f] of frames.entries()){
    const n=f.hex.length/2;
    if(f.direction!=='out'||n<12||structuredDocument(f.hex))continue;
    for(let start=0;start<=Math.min(16,n-12);start++){
      const width=at(f.hex,start+2);
      if(width<4||width>128||n-start<3*width)continue;
      const tail=(n-start)%width;
      if(tail>8)continue;
      const kind=f.hex.slice(start*2,start*2+6);
      const count=(n-start-tail)/width;
      let valid=true;
      for(let i=1;i<count;i++)if(!f.hex.startsWith(kind,2*(start+i*width))){valid=false;break;}
      if(valid){
        const key=[route(f),start,width,tail,kind].join('/');
        if(!learned.has(key)&&learned.size<32)learned.set(key,{frame,start,width,tail,count,kind});
        break;
      }
    }
  }
  const groups=new Map<string,Block[]>();
  for(const [frame,f] of frames.entries()){
    if(f.direction!=='out')continue;
    for(const [key,layout] of learned){
      if(route(frames[layout.frame])!==route(f))continue;
      const {start,width,tail,kind}=layout;
      const count=(f.hex.length/2-start-tail)/width;
      if(!Number.isInteger(count)||count<1)continue;
      let valid=true;
      for(let j=0;j<count;j++)if(!f.hex.startsWith(kind,2*(start+j*width))){valid=false;break;}
      if(!valid)continue;
      const b={...layout,frame,count};
      if(!groups.has(key))groups.set(key,[]);
      groups.get(key)!.push(b);found.push(b);break;
    }
  }
  return {groups,found};
}

function records(frames:Frame[],group:Block[]){
  const {width,start,tail}=group[0];
  const items:string[]=[];
  for(const b of group){
    const hex=frames[b.frame].hex;
    for(let j=0;j<b.count;j++){
      const pos=2*(b.start+j*b.width);
      items.push(hex.slice(pos,pos+2*width));
    }
  }
  const varying:number[]=[];
  for(let j=0;j<width;j++)if(items.some(x=>at(x,j)!==at(items[0],j)))varying.push(j);
  const half=items.length/2;
  const changed=Number.isInteger(half)?varying.filter(j=>items.slice(0,half).some((x,i)=>at(x,j)!==at(items[i+half],j))):[];
  const fields=[];
  for(let j=1;j<width-1&&fields.length<8;j++){
    if(!varying.includes(j)||!varying.includes(j+1)||varying.includes(j-1)||varying.includes(j+2))continue;
    const values=items.map(x=>word(x,j));
    if(new Set(values).size<8)continue;
    fields.push({offset:j,min:values.reduce((a,b)=>Math.min(a,b)),max:values.reduce((a,b)=>Math.max(a,b))});
  }
  const possibleAxes=fields.length===2&&changed.length===4&&fields.every(f=>changed.includes(f.offset)&&changed.includes(f.offset+1))
    ?fields.map(f=>f.offset):undefined;
  return {width,start,tail,total:items.length,distinct:new Set(items).size,varying,changedAcrossHalves:changed,fields,possibleAxes,
    packetCount:group.length,packets:group.slice(0,512).map(b=>({frame:b.frame,count:b.count})),limited:group.length>512};
}

function states(frames:Frame[],found:Block[]){
  const groups=new Map<string,number[]>();
  for(const i of pairs(frames)){
    const a=frames[i],b=frames[i+1];
    if(b.hex.length>2048)continue;
    const key=[route(a),a.hex,route(b),b.hex.length].join('/');
    if(!groups.has(key))groups.set(key,[]);
    groups.get(key)!.push(i);
  }
  return [...groups.values()].filter(g=>g.length>=3).sort((a,b)=>b.length-a.length).slice(0,8).map(g=>{
    const size=frames[g[0]+1].hex.length/2;
    const fields=[];
    for(let j=0;j<size;j++){
      const counts=new Map<number,number>();
      let flips=0,mask=0,previous=-1;
      for(const i of g){
        const n=at(frames[i+1].hex,j);
        counts.set(n,(counts.get(n)??0)+1);
        if(previous>=0&&n!==previous){flips++;mask|=previous^n;}
        previous=n;
      }
      if(flips)fields.push({offset:j,flips,mask,distinct:counts.size});
    }
    // Neighbouring variable bytes can be parts of one counter. Require a carry or
    // borrow and smaller steps than treating the low byte as a separate field.
    const counters=[];
    const numeric=new Set<number>();
    for(const x of fields){
      if(x.distinct<16||x.offset===0||numeric.has(x.offset))continue;
      let start=x.offset;
      while(start>0&&x.offset-start<3&&fields.some(v=>v.offset===start-1))start--;
      if(start===x.offset)continue;
      const values=g.map(i=>{
        let n=0;
        for(let j=start;j<=x.offset;j++)n=n*256+at(frames[i+1].hex,j);
        return n;
      });
      let carries=0,maxStep=0,lowStep=0,returns=0;
      for(let i=1;i<values.length;i++){
        const a=values[i-1],b=values[i];
        if(b===values[0]&&Math.abs(a-b)>=128){returns++;continue;}
        if(Math.floor(a/256)!==Math.floor(b/256))carries++;
        maxStep=Math.max(maxStep,Math.abs(a-b));
        lowStep=Math.max(lowStep,Math.abs(a%256-b%256));
      }
      if((carries>=2||(carries===1&&returns===1&&x.distinct>=128))&&maxStep<lowStep&&maxStep<128){
        for(let j=start;j<=x.offset;j++)numeric.add(j);
        counters.push({start,width:x.offset-start+1,carries,returns,maxStep,min:Math.min(...values),max:Math.max(...values),first:values[0],last:values[values.length-1]});
      }
    }
    const discrete=fields.filter(x=>x.distinct<=8&&!numeric.has(x.offset)).slice(0,8).map(x=>x.offset);
    const runs:{first:number;last:number;values:number[];samples:number;priorBlock?:number}[]=[];
    let block=-1,transitions=0;
    let previous:number[]|undefined;
    for(const i of g){
      while(block+1<found.length&&found[block+1].frame<i)block++;
      const values=discrete.map(j=>at(frames[i+1].hex,j));
      if(!previous||previous.some((v,j)=>values[j]!==v)){
        if(previous)transitions++;
        if(runs.length<128)runs.push({first:i,last:i,values,samples:1,priorBlock:found[block]?.frame});
        previous=values;
      }else if(transitions<128){
        const last=runs[runs.length-1];last.last=i;last.samples++;
      }
    }
    return {request:g[0],size,samples:g.length,counters,fields:fields.slice(0,64),discrete,transitions,runs,
      limited:fields.length>64||transitions>=128||fields.filter(x=>x.distinct<=8).length>8};
  });
}

export function stateStudy(captures:Capture[]){
  const prior=new Map<string,{capture:number;group:Block[]}[]>();
  return captures.map(({frames},capture)=>{
    const duplicateOf=captures.findIndex((x,i)=>i<capture&&sameCapture(frames,x.frames));
    if(duplicateOf>=0)return {capture,duplicateOf,series:[],layouts:[],streams:[]};
    const {groups,found}=blocks(frames);
    const layouts=[...groups].map(([k,group])=>{
      const peers=prior.get(k)??[];
      const sameAs=peers.find(p=>p.group.length===group.length&&group.every((b,i)=>
        frames[b.frame].hex===captures[p.capture].frames[p.group[i].frame].hex))?.capture;
      peers.push({capture,group});prior.set(k,peers);
      return {...records(frames,group),sameAs};
    });
    return {capture,duplicateOf,series:states(frames,found),layouts,streams:describeRecords(frames)};
  });
}
