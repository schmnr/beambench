import type { ControllerModel } from '../types/machine';
import type { Capture } from './laserEvidenceOffline';
import {inspectText} from './laserEvidenceFormats';

const banners:Record<Exclude<ControllerModel,'unknown'>,RegExp>={
  grbl:/\bgrbl\b/i,fluid_nc:/\bfluidnc\b/i,grbl_hal:/\bgrblhal\b/i,
  laser_pecker:/\blaser\s*pecker\b/i,xtool_d1:/\bxtool[ -]d1\b(?![ -]pro)/i,
  xtool_d1_pro:/\bxtool[ -]d1[ -]pro\b/i,xtool_m1:/\bxtool[ -]m1\b/i,xtool_v2:/\bxtool[ -]v2\b/i,
  marlin:/\bmarlin\b/i,snapmaker:/\bsnapmaker\b/i,smoothieware:/\bsmoothieware\b/i,
  ruida:/\bruida\b/i,lihuiyu_m2_nano:/\b(lihuiyu|m2[ -]?nano)\b/i,trocen:/\btrocen\b/i,
  topwisdom:/\btopwisdom\b/i,ezcad2:/\bezcad2\b(?![ -]lite)/i,ezcad2_lite:/\bezcad2[ -]lite\b/i,
  jcz_lmc:/\b(jcz|lmc[v0-9]+)\b/i,bsl:/\bbsl\b/i,aliencell_wifi:/\baliencell\b/i,
};
const ids:Record<string,string>={'1a86:5512':'lihuiyu_m2_nano','9588:9899':'jcz_lmc','9588:9980':'jcz_lmc','04b4:1004':'bsl'};
export function compareControllers(inputs:Capture[],usb?:{vendor:number;product:number}){
  const pair=usb&&[usb.vendor,usb.product].every(Number.isInteger)?
    [usb.vendor,usb.product].map(n=>n.toString(16).padStart(4,'0')).join(':'):'';
  const samples=inputs.map(c=>c.frames.filter(f=>f.direction==='in').slice(0,128).map(f=>
    new TextDecoder().decode(bytes(f.hex.slice(0,512)))).join('\n'));
  return Object.entries(banners).map(([model,re])=>{
    const recordings=samples.flatMap((s,i)=>re.test(s)?[i+1]:[]);
    const device=ids[pair]===model;
    return {model,recordings,device,confidence:device&&recordings.length?'corroborated hint':device||recordings.length?'candidate':'no evidence'};
  });
}
function bytes(hex:string){
  const a=new Uint8Array(hex.length/2);
  for(let i=0;i<a.length;i++)a[i]=parseInt(hex.slice(i*2,i*2+2),16);
  return a;
}
export function formatHint(hex:string){
  const h=hex.slice(0,12).toLowerCase();
  if(h.startsWith('1f8b08'))return 'gzip';
  if(/^78(01|5e|9c|da)/.test(h))return 'zlib';
  if(h.startsWith('504b0304'))return 'ZIP';
  if(h.startsWith('fd377a585a00'))return 'XZ';
  if(h.startsWith('28b52ffd'))return 'Zstandard';
  if(h.startsWith('04224d18'))return 'LZ4';
  if(hex.length<14||hex.length>131072)return;
  const a=bytes(hex);
  for(let offset=0;offset<=4;offset++)for(const order of ['u8','u16le','u16be']){
    const width=order==='u8'?1:2;
    const header=offset+width;
    for(const extra of [0,header]){
      let i=0,count=0;
      const sizes=new Set<number>();
      while(i+header<=a.length&&count<512){
        const x=a[i+offset],y=a[i+offset+1];
        const size=(width===1?x:order==='u16le'?x+y*256:x*256+y)+extra;
        if(size<=header||i+size>a.length)break;
        count++;sizes.add(size);i+=size;
      }
      if(i===a.length&&count>=3&&sizes.size>1)return count+' records, '+order+' length at '+offset+' plus '+extra;
    }
  }
}
export function layouts(inputs:Capture[]){
  return inputs.flatMap((c,i)=>c.frames.slice(0,128).flatMap((f,j)=>{
    const hint=formatHint(f.hex);
    return hint?[{capture:i+1,frame:j+1,hint}]:[];
  }).slice(0,16));
}
export async function compressedSummary(hex:string){
  const hint=formatHint(hex);
  if((hint!=='gzip'&&hint!=='zlib')||hex.length>262144)return 'Unsupported container or input limit';
  try{
    const reader=new Blob([bytes(hex)]).stream().pipeThrough(new DecompressionStream(hint==='gzip'?'gzip':'deflate')).getReader();
    const buffer=new Uint8Array(262144);
    let length=0;
    for(;;){
      const {done,value}=await reader.read();
      if(done)break;
      if(length+value.length>buffer.length){await reader.cancel();return 'Expanded data limit exceeded';}
      buffer.set(value,length);length+=value.length;
    }
    const fields=inspectText(new TextDecoder().decode(buffer.subarray(0,length))).settings;
    return length+' expanded bytes, '+fields.length+' setting clues '+fields.slice(0,16).map(s=>s.parameter+' '+s.value+' '+s.unit).join(', ');
  }catch{return 'Unreadable, incomplete or unsupported stream';}
}

export function livePlan(counts:number[]|undefined,visible:number|undefined,idle:boolean,connect:boolean,projects:boolean){
  const [sent=0,received=0,size=0]=counts??[];
  if(size>1572864||sent+received>=6000)return 'limit';
  if(!sent||!received)return 'route';
  if(visible!==undefined&&visible!==7)return 'settings';
  return !idle?'idle':!connect?'connect':!projects?'projects':'review';
}
