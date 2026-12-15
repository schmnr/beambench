import type { Frame } from './laserEvidenceFrames';
import {routeId} from './laserEvidenceFormats';
import {pairs,type Capture} from './laserEvidenceOffline';

const byte=(s:string,i:number)=>parseInt(s.slice(i*2,i*2+2),16);
function checks(hex:string){
  const n=hex.length/2;
  let xor=0,sum=0,crc=65535,ccitt=65535;
  for(let i=0;i<n-1;i++){
    const v=byte(hex,i);
    xor^=v;sum+=v;
    if(i===n-2)break;
    crc^=v;ccitt^=v<<8;
    for(let b=0;b<8;b++){
      crc=(crc>>>1)^((crc&1)?0xa001:0);
      ccitt=((ccitt<<1)^((ccitt&0x8000)?0x1021:0))&65535;
    }
  }
  const tail=byte(hex,n-1),big=byte(hex,n-2)*256+tail,little=tail*256+byte(hex,n-2);
  return {'sum8':(sum&255)===tail,'xor8':xor===tail,'lrc8':((-sum)&255)===tail,
    'CRC16 Modbus LE':crc===little,'CRC16 Modbus BE':crc===big,
    'CRC16 CCITT-FALSE BE':ccitt===big,'CRC16 CCITT-FALSE LE':ccitt===little};
}
function analyze(list:Frame[]){
  const distinct=[...new Set(list.map(f=>f.hex))].slice(0,128);
  const count=distinct.length;
  const lengths=new Set(distinct.map(x=>x.length/2));
  const min=Math.min(...lengths);
  const checksums:string[]=[],sizes:{offset:number;encoding:string;extra:number}[]=[];
  if(count>=8&&min>=4&&new Set(distinct.map(x=>x.slice(-2))).size>=4){
    const rows=distinct.map(checks);
    for(const name of Object.keys(rows[0]) as (keyof typeof rows[0])[])
      if(rows.every(r=>r[name]))checksums.push(name);
  }
  if(count>=6&&lengths.size>=3)for(let offset=0;offset<Math.min(12,min-1);offset++){
    for(const encoding of ['u8','u16le','u16be']){
      const deltas=distinct.map(s=>{
        const a=byte(s,offset),b=byte(s,offset+1);
        return s.length/2-(encoding==='u8'?a:encoding==='u16le'?a+b*256:a*256+b);
      });
      if(deltas[0]>=0&&deltas[0]<=32&&deltas.every(x=>x===deltas[0]))
        sizes.push({offset,encoding,extra:deltas[0]});
    }
  }
  const counters=[];
  if(list.length>=8)for(let i=0;i<Math.min(min,16);i++){
    if(list.every((f,n)=>!n||byte(f.hex,i)===((byte(list[n-1].hex,i)+1)&255)))counters.push(i);
  }
  return {frames:list.length,distinctSampled:count,lengthVariants:lengths.size,checksums,sizes,counters};
}

export function protocolStudy(captures:Capture[]){
  return captures.map(({frames},capture)=>{
    const routes=new Map<string,Frame[]>();
    let skipped=0;
    for(const f of frames){
      const k=f.direction+routeId(f);
      if(f.hex.length>8192||(!routes.has(k)&&routes.size>=32)){skipped++;continue;}
      if(!routes.has(k))routes.set(k,[]);
      routes.get(k)!.push(f);
    }
    const indices=pairs(frames);
    const delays=indices.map(i=>frames[i+1].us-frames[i].us).sort((a,b)=>a-b);
    const requests=new Map<string,Set<string>>();
    for(const i of indices){
      const a=frames[i],b=frames[i+1];
      if(b.hex.length>32)continue;
      const key=routeId(a)+routeId(b)+b.hex;
      if(!requests.has(key))requests.set(key,new Set());
      requests.get(key)!.add(a.hex);
    }
    const ack=[...requests.values()].filter(x=>x.size>=4).map(x=>x.size);
    return {capture,skipped,paired:indices.length,medianReplyUs:delays[Math.floor(delays.length/2)],
      ackCandidates:ack.slice(0,8),routes:[...routes.values()].map(list=>({
        direction:list[0].direction,first:frames.indexOf(list[0]),...analyze(list)
      })),verified:false};
  });
}
