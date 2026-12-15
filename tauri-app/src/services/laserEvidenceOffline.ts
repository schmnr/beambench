import type { Frame } from './laserEvidenceFrames';

export type Capture={action:string;frames:Frame[]};
const route=(f:Frame)=>JSON.stringify([f.protocol,f.endpoint,f.channel,f.stream]);
const id=(f:Frame)=>route(f)+f.hex;
const bytes=(f:Frame)=>f.hex.length/2;
const byte=(hex:string,i:number)=>parseInt(hex.slice(i*2,i*2+2),16);
const tag=(f:Frame,i:number)=>f.hex.slice(2*i,2*i+4);

export function pairs(frames:Frame[]){
  const result:number[]=[];
  for(let i=0;i+1<frames.length;i++){
    const a=frames[i],b=frames[i+1];
    const endpoints=/^[0-7][0-9a-f]$/i.test(a.channel??'')&&/^[89a-f][0-9a-f]$/i.test(b.channel??'');
    if(a.direction==='out'&&b.direction==='in'&&a.protocol===b.protocol&&a.stream===b.stream&&
      (a.channel===b.channel||endpoints)&&b.us>=a.us&&b.us-a.us<=250000)result.push(i);
  }
  return result;
}

export function sameCapture(a:Frame[],b:Frame[]){
  return a.length===b.length&&a.every((x,i)=>x.direction===b[i].direction&&x.us-a[0].us===b[i].us-b[0].us&&id(x)===id(b[i]));
}

function infer(frames:Frame[],indices:number[]){
  const distinct=[...new Set(frames.map(f=>f.hex))].slice(0,512);
  const freqs=new Map<string,number>();
  for(const x of distinct)freqs.set(x.slice(0,4),(freqs.get(x.slice(0,4))??0)+1);
  const top=[...freqs].sort((a,b)=>b[1]-a[1])[0];
  if(!top||top[1]<8||top[1]<distinct.length*0.8)return;
  const prefix=top[0],group=distinct.filter(x=>x.startsWith(prefix));
  const min=Math.min(...group.map(x=>x.length/2));
  if(min<8)return;
  const lengths=[];
  if(new Set(group.map(x=>x.length)).size>=3)for(let i=2;i<Math.min(12,min-1);i++){
    if(group.every(x=>byte(x,i)===x.length/2))lengths.push({offset:i,width:1,endian:'byte'});
    for(const endian of ['big','little']){
      if(group.every(x=>(endian==='big'?256*byte(x,i)+byte(x,i+1):256*byte(x,i+1)+byte(x,i))===x.length/2))
        lengths.push({offset:i,width:2,endian});
    }
  }
  const echoes=[];
  const seen=new Set<string>();
  const unique=indices.filter(i=>{
    const k=frames[i].hex+'|'+frames[i+1].hex;
    if(seen.has(k)||!frames[i].hex.startsWith(prefix)||!frames[i+1].hex.startsWith(prefix))return false;
    seen.add(k);return true;
  });
  for(let i=2;i<Math.min(12,min-1);i++){
    const hits=unique.filter(j=>tag(frames[j],i)===tag(frames[j+1],i));
    const values=new Set(hits.map(j=>tag(frames[j],i))).size;
    if(values>=3&&hits.length>=unique.length*0.8)echoes.push({offset:i,values,hits:hits.length,distinctPairs:unique.length});
  }
  echoes.sort((a,b)=>b.hits-a.hits||b.values-a.values);
  const trailers=[];
  if(new Set(group.map(x=>x.slice(-2))).size>=4)
    for(let a=0;a<Math.min(12,min-2);a++)for(let b=a+1;b<Math.min(12,min-1);b++)for(let n=0;n<=Math.min(8,min-b-2);n++){
      if(group.every(x=>{
        let sum=byte(x,a)+byte(x,b);
        for(let i=2;i<=n+1;i++)sum+=byte(x,x.length/2-i);
        return (sum&255)===byte(x,x.length/2-1);
      }))trailers.push({a,b,precedingBytes:n});
    }
  return {prefix,distinctConsidered:distinct.length,matching:group.length,lengths,echoes,trailers:trailers.slice(0,16),verified:false};
}

export function train(frames:Frame[]){
  const indices=pairs(frames);
  const format=infer(frames,indices);
  const cases=new Map<string,{request:number;replies:Map<string,{index:number;count:number}>}>();
  for(const i of indices){
    const k=id(frames[i]),r=id(frames[i+1]);
    if(!cases.has(k))cases.set(k,{request:i,replies:new Map()});
    const replies=cases.get(k)!.replies;
    if(!replies.has(r))replies.set(r,{index:i+1,count:0});
    replies.get(r)!.count++;
  }
  const fixtures=[...cases.values()].map(c=>{
    const replies=[...c.replies.values()].sort((a,b)=>b.count-a.count);
    const first=frames[replies[0].index];
    const variableOffsets=new Set<number>();
    const sameShape=replies.every(r=>bytes(frames[r.index])===bytes(first)&&route(frames[r.index])===route(first));
    if(sameShape)for(const r of replies.slice(1)){
      const other=frames[r.index];
      for(let i=0;i<bytes(first)&&variableOffsets.size<65;i++)if(byte(first.hex,i)!==byte(other.hex,i))variableOffsets.add(i);
    }
    return {request:c.request,replies,sameShape,variableOffsets:[...variableOffsets].slice(0,64),limited:variableOffsets.size>64};
  });
  const lookup=new Map(fixtures.map(c=>[id(frames[c.request]),c]));
  // Only the immediately preceding completed request is visible at prediction time.
  const indicesSet=new Set(indices);
  const contexts=new Map<string,Map<string,{index:number;count:number;conflict:boolean}>>();
  for(const i of indices){
    if(i<2||frames[i-2].direction!=='out'||frames[i-1].direction!=='in'||!indicesSet.has(i-2))continue;
    const k=id(frames[i]),prior=id(frames[i-2]);
    if(!contexts.has(k))contexts.set(k,new Map());
    const map=contexts.get(k)!;
    const entry=map.get(prior);
    if(!entry)map.set(prior,{index:i+1,count:1,conflict:false});
    else {
      entry.count++;
      if(id(frames[entry.index])!==id(frames[i+1]))entry.conflict=true;
    }
  }
  function predict(request:Frame,previous?:Frame){
    if(request.direction!=='out')return;
    const item=lookup.get(id(request));
    if(!item)return;
    const context=previous?.direction==='out'?contexts.get(id(request))?.get(id(previous)):undefined;
    const use=item.replies.length>1&&context&&!context.conflict?context:undefined;
    return {item,reply:frames[use?.index??item.replies[0].index],ambiguous:item.replies.length>1,
      contextCount:use?.count??0};
  }
  function evaluate(test:Frame[]){
    if(sameCapture(frames,test))return {duplicate:true as const};
    const measured=pairs(test);
    const paired=new Set(measured);
    let strictExact=0,unresolved=0,contextExact=0,overrides=0,recovered=0,introduced=0,singletons=0;
    const differences=new Map<string,{request:number;offset:number;count:number;first:number;last:number;mask:number;trainingVariable:boolean}>();
    let differencesLimited=false;
    const byRequest=new Map<number,number>();
    let recognized=0,exact=0,knownReply=0,shape=0,uncertain=0,echoed=0;
    const failures:{index:number;reason:string;offsets?:number[]}[]=[];
    const different=new Set<string>(),matched=new Set<string>();
    for(const i of measured){
      const a=test[i],b=test[i+1],p=predict(a);
      different.add(id(a));
      const offset=format?.echoes[0]?.offset;
      if(offset!==undefined&&bytes(a)>=offset+2&&bytes(b)>=offset+2&&tag(a,offset)===tag(b,offset))echoed++;
      if(!p){if(failures.length<64)failures.push({index:i,reason:'unseenRequest'});continue;}
      matched.add(id(a));recognized++;
      if(p.ambiguous)uncertain++;
      byRequest.set(p.item.request,(byRequest.get(p.item.request)??0)+1);
      const candidate=paired.has(i-2)?predict(a,test[i-2])!:p;
      const success=id(b)===id(candidate.reply);
      if(success)contextExact++;
      if(candidate.ambiguous&&!candidate.contextCount)unresolved++;
      else if(success)strictExact++;
      if(id(candidate.reply)!==id(p.reply)){
        overrides++;
        if(candidate.contextCount===1)singletons++;
        if(success)recovered++;
        if(id(b)===id(p.reply))introduced++;
      }
      if(!success&&route(b)===route(candidate.reply)&&bytes(b)===bytes(candidate.reply)){
        for(let j=0;j<bytes(b);j++){
          const mask=byte(b.hex,j)^byte(candidate.reply.hex,j);
          if(!mask)continue;
          const key=p.item.request+'/'+j;
          let diff=differences.get(key);
          if(!diff){
            if(differences.size>=64){differencesLimited=true;continue;}
            diff={request:p.item.request,offset:j,count:0,first:i,last:i,mask:0,trainingVariable:p.item.variableOffsets.includes(j)};
            differences.set(key,diff);
          }
          diff.count++;diff.last=i;diff.mask|=mask;
        }
      }
      if(p.item.sameShape&&bytes(b)===bytes(p.reply)&&route(b)===route(p.reply))shape++;
      if(cases.get(id(a))!.replies.has(id(b)))knownReply++;
      if(id(b)===id(p.reply))exact++;
      else if(failures.length<64){
        const offsets:number[]=[];
        if(bytes(b)===bytes(p.reply))for(let j=0;j<bytes(b)&&offsets.length<32;j++)
          if(byte(b.hex,j)!==byte(p.reply.hex,j))offsets.push(j);
        failures.push({index:i,reason:'differentReply',offsets});
      }
    }
    return {duplicate:false as const,pairs:measured.length,unpaired:test.length-2*measured.length,
      distinct:different.size,distinctKnown:matched.size,recognized,exact,knownReply,shape,uncertain,echoed,failures,
      strictExact,unresolved,contextExact,overrides,recovered,introduced,singletons,differencesLimited,
      differences:[...differences.values()].map(d=>({...d,observations:byRequest.get(d.request)}))};
  }
  return {format,fixtures,predict,evaluate,pairs:indices.length};
}

export function offlineStudy(captures:Capture[]){
  const quality=captures.map((c,i)=>{
    const out=c.frames.filter(f=>f.direction==='out').length;
    const count=pairs(c.frames).length;
    const duplicateOf=captures.findIndex((r,j)=>j<i&&sameCapture(r.frames,c.frames));
    return {action:c.action,out,incoming:c.frames.length-out,pairs:count,unpaired:c.frames.length-2*count,duplicateOf};
  });
  const base=quality.findIndex(q=>q.action==='connect'&&q.pairs>0);
  const training=base>=0?base:quality.findIndex(q=>q.pairs>0);
  if(training<0)return {quality,training,verified:false};
  const model=train(captures[training].frames);
  const tests=captures.flatMap((c,i)=>i===training||quality[i].duplicateOf>=0?[]:[{capture:i,...model.evaluate(c.frames)}]);
  return {quality,training,format:model.format,fixtures:model.fixtures,tests,verified:false};
}

export function scanPrivacy(frames:Frame[]){
  const flags=new Set<string>();
  for(const f of frames){
    let text='';
    for(let i=0;i<Math.min(f.hex.length/2,4096);i++){
      const v=byte(f.hex,i);
      text+=v>=32&&v<=126?String.fromCharCode(v):' ';
    }
    if(text.includes('@')&&/[a-z0-9._+-]{1,80}@[a-z0-9.-]{1,200}\.[a-z]{2,}/i.test(text))flags.add('email');
    if(/([a-z]:[\\/]|\/Users\/|\/home\/)/i.test(text))flags.add('path');
    if(/(pass(word)?|token|ssid|serial|api[_ -]?key|authorization)\s*[:=]/i.test(text))flags.add('identifier');
    if(f.hex.length>8192)flags.add('partial');
  }
  return [...flags];
}
