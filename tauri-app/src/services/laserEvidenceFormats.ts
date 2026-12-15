import type {Setting,Parameter} from './laserEvidenceGuide';
import type {Frame} from './laserEvidenceFrames';

const keys:Record<string,[Parameter,string]>={
  widthmm:['width','mm'],heightmm:['height','mm'],xmm:['x','mm'],ymm:['y','mm'],
  powerpercent:['power','%'],powerpct:['power','%'],powerw:['power','W'],
  speedmmpersec:['speed','mm/s'],speedmmpermin:['speed','mm/min'],
  frequencykhz:['frequency','kHz'],frequencyhz:['frequency','Hz'],frequencymhz:['frequency','MHz'],
  pulsens:['pulse','ns'],pulseus:['pulse','µs'],passes:['passes','count']
};
function name(text:string){
  return text.toLowerCase().replace(/[ _()[\]-]/g,'').replace(/[μµ]/g,'u').replace('%','percent')
    .replace(/^laser/,'').replace(/^pulse(width|duration)/,'pulse').replace(/^freq(?=[km]?hz)/,'frequency')
    .replace(/^speedmm\/s$/,'speedmmpersec').replace(/^speedmm\/min$/,'speedmmpermin');
}
export function decodeText(hex:string){
  if(!hex||hex.length>524288||hex.length%2||/[^a-f0-9]/i.test(hex))return '';
  const b=new Uint8Array(hex.length/2);
  for(let i=0;i<b.length;i++)b[i]=parseInt(hex.slice(i*2,i*2+2),16);
  try{
    const enc=hex.startsWith('fffe')?'utf-16le':hex.startsWith('feff')?'utf-16be':'utf-8';
    const text=new TextDecoder(enc,{fatal:true}).decode(b);
    return text.includes('\0')?'':text.trim();
  }catch{return '';}
}

// Keep recognized numeric fields only. No XML entity processing or content execution.
export function inspectText(text:string){
  const values=new Map<string,Setting>(),raw=new Map<string,Set<number>>();
  let format='unknown',limited=false;
  function take(k:string,v:unknown,suffix=''){
    if(k.length>64||typeof v!=='number'&&typeof v!=='string'||String(v).length>64)return;
    const m=/^\s*(\d+(?:\.\d+)?|\.\d+)\s*([a-zA-Z%µμ/]+)?\s*$/.exec(String(v));
    if(!m||!Number.isFinite(+m[1])||+m[1]>1e9)return;
    const base=name(k),key=name(k+(m[2]??suffix));
    if(Object.prototype.hasOwnProperty.call(keys,key)){
      const [parameter,originalUnit]=keys[key];
      let unit=originalUnit;
      let value=+m[1];
      if(unit==='MHz'){value*=1000;unit='kHz';}
      if((unit==='%'&&value>100)||(parameter==='frequency'&&!value))return;
      if(values.size>=128){limited=true;return;}
      values.set([parameter,value,unit].join('/'),{parameter,unit,value});
    }else if(!suffix&&!m[2]&&/^(?:power|maxpower2?|minpower2?|frequency|freq|pulse|speed|s)$/.test(base)){
      if(!raw.has(base))raw.set(base,new Set());
      if(raw.get(base)!.size<32)raw.get(base)!.add(+m[1]);
    }
  }
  if(text.startsWith('{')||text.startsWith('[')&&/^\[\s*[{[]/.test(text)){
    let nodes=0;
    function visit(x:unknown,depth:number){
      if(!x||typeof x!=='object')return;
      if(depth>10||++nodes>4096){limited=true;return;}
      for(const [k,v] of Object.entries(x)){
        if(v&&typeof v==='object'){
          if('value' in v&&'unit' in v&&typeof v.unit==='string'&&v.unit.length<=12)take(k,v.value,v.unit);
          visit(v,depth+1);
        }else take(k,v);
      }
    }
    try{visit(JSON.parse(text),0);format='JSON';}catch{limited=true;}
  }else if(text.startsWith('<')){
    if(/<!DOCTYPE|<!ENTITY|<!\[CDATA/i.test(text))limited=true;
    else{
      format='XML';
      const xml=text.replace(/<!--[\s\S]*?-->/g,'');
      for(const m of xml.matchAll(/<([A-Za-z_][\w.-]{0,63})([^<>]{0,1024})>([^<>]{0,64})/g)){
        const attrs=new Map<string,string>();
        for(const a of m[2].matchAll(/([\w.-]{1,64})\s*=\s*["']([^"']{1,64})["']/g)){
          attrs.set(a[1].toLowerCase(),a[2]);
          take(a[1],a[2]);
        }
        take(attrs.get('name')??m[1],attrs.get('value')??m[3],attrs.get('unit')??'');
      }
    }
  }else{
    const lines=text.split(/\r?\n/);
    const first=lines[0]?.split(/[,;\t]/).map(x=>x.trim());
    if(first.length>=2&&first.every(k=>Object.prototype.hasOwnProperty.call(keys,name(k)))){
      format='table';
      for(const line of lines.slice(1)){
        const row=line.split(/[,;\t]/);
        if(row.length===first.length)row.forEach((v,i)=>take(first[i],v));
      }
    }else for(const line of lines){
      if(line.length>4096)continue;
      const match=/^\s*(?:set\s+)?([a-zA-Z][\w %()µμ/-]{0,63}?)\s*(?:[:=]|\s)\s*(\d+(?:\.\d+)?\s*[a-zA-Z%µμ/]*)\s*$/i.exec(line);
      if(match)take(match[1],match[2]);
      const block=line.split(';')[0].replace(/\([^()]*\)/g,'').trim();
      if(/^(?:N\d+\s*)?[GM]\d/i.test(block)){
        format='G-code style';
        for(const word of block.matchAll(/S(\d+(?:\.\d+)?)/gi))take('s',word[1]);
      }
    }
    if(format==='unknown'&&(values.size||raw.size))format='key/value';
  }
  const all=limited?[]:[...values.values()];
  const settings=all.filter(s=>all.filter(v=>v.parameter===s.parameter).length===1);
  const conflicts=[...new Set(all.filter(s=>!settings.includes(s)).map(s=>s.parameter))];
  return {format,settings,conflicts,limited,raw:[...raw].map(([field,v])=>({field,values:[...v]}))};
}

export function routeId(f:Frame){
  return JSON.stringify([f.protocol,f.stream,f.endpoint,f.channel]);
}
export function textEvidence(frames:Frame[]){
  const parts=new Map<string,string[]>();
  let length=0;
  for(const f of frames){
    if(f.direction!=='out')continue;
    length+=f.hex.length;
    if(length>524288)return [];
    const route=routeId(f);
    if(!parts.has(route)){
      if(parts.size>=16)return [];
      parts.set(route,[]);
    }
    parts.get(route)!.push(f.hex);
  }
  return [...parts.values()].flatMap(list=>{
    const text=decodeText(list.join(''));
    if(!text)return [];
    const evidence=inspectText(text);
    return evidence.format==='unknown'?[]:[evidence];
  });
}

// Fallback for captures without a self-sized record table. Silence alone is
// insufficient evidence. Require recognizable content, a label or a repeated
// route/size with a stable prefix and multiple distinct bodies.
export function alternateWindows(frames:Frame[],times:number[]){
  const blocks:{start:number;last:number}[]=[];
  for(let i=0;i<frames.length;i++){
    const f=frames[i];
    if(f.direction!=='out')continue;
    const b=blocks[blocks.length-1];
    if(!b||f.us-frames[b.last].us>=500000||times.some(t=>t>frames[b.last].us&&t<=f.us))
      blocks.push({start:i,last:i});
    else b.last=i;
  }
  const shapes=new Map<string,Set<string>>();
  const shape=(f:Frame)=>routeId(f)+'/'+f.hex.length+'/'+f.hex.slice(0,4);
  for(const b of blocks){
    const f=frames[b.start];
    if(b.last!==b.start||f.hex.length<8||f.hex.length>8192)continue;
    const k=shape(f);
    if(!shapes.has(k))shapes.set(k,new Set());
    shapes.get(k)!.add(f.hex);
  }
  return blocks.filter(b=>{
    const f=frames[b.start];
    return times.some(t=>t<=f.us&&f.us-t<=500000)||
      (b.start===b.last&&(shapes.get(shape(f))?.size??0)>=4)||
      textEvidence(frames.slice(b.start,b.last+1)).some(e=>e.settings.length||e.raw.length||e.conflicts.length);
  });
}

// Summarize device replies independently. Never assign a reply to an outgoing setting.
export function replySummary(frames:Frame[]){
  const streams=new Map<string,string[]>();
  let size=0,limited=false;
  for(const f of frames){
    if(f.direction!=='in')continue;
    size+=f.hex.length;
    const key=routeId(f);
    if(size>524288||(!streams.has(key)&&streams.size>=16)){limited=true;break;}
    if(!streams.has(key))streams.set(key,[]);
    streams.get(key)!.push(f.hex);
  }
  let acknowledgements=0,errors=0,status=0,parameters=0;
  for(const parts of streams.values()){
    const text=decodeText(parts.join(''));
    for(const line of text.split(/\r?\n/)){
      if(/^ok$/i.test(line))acknowledgements++;
      if(/^(error|alarm)(:|$)/i.test(line))errors++;
      if(/^<[a-z0-9:]+\|[^<>]+>$/i.test(line))status++;
      if(/^\$\d+=-?\d+(?:\.\d+)?$/i.test(line))parameters++;
    }
  }
  return {acknowledgements,errors,status,parameters,limited};
}

// An embedded image or repeated attribute may accidentally satisfy binary framing.
export function structuredDocument(hex:string){
  if(!/^(?:efbbbf|fffe|feff|20|09|0a|0d|3c|7b|5b)/i.test(hex))return false;
  const prefix=decodeText(hex.slice(0,512));
  return /^(?:<\??[a-zA-Z]|\{\s*"|\[\s*\{)/.test(prefix);
}
