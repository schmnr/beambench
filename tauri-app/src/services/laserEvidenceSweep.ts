import { alternateWindows } from './laserEvidenceFormats';
import type { Frame } from './laserEvidenceFrames';
import type { Marker } from './laserEvidenceCorrelation';
import type { Setting } from './laserEvidenceGuide';
import {recordGroups} from './laserEvidenceMetrics';

export type Reading={start:number;power?:number;frequency?:number;pulse?:number};
export type SweepInput={source?:string;frames:Frame[];markers?:Marker[];markersLimited?:boolean;readings?:Reading[]};
export function cleanSetting(x:unknown):Setting|undefined{
  if(!x||typeof x!=='object')return;
  const {parameter,unit,value}=x as Setting;
  if(!Number.isFinite(value)||value<0||value>1e9)return;
  if((parameter==='power'&&unit==='%'&&value<=100)||
     (parameter==='frequency'&&(unit==='Hz'||unit==='kHz')&&value>0)||
     (parameter==='pulse'&&(unit==='ns'||unit==='µs')))
    return {parameter,unit,value};
}
export function uploadWindows(input:SweepInput){
  const {frames}=input;
  const times=Array.isArray(input.markers)&&!input.markersLimited&&input.markers.length<=2112?
    input.markers.filter(m=>m&&Number.isSafeInteger(m.us)&&m.label==='parameters'):[];
  const counts=new Map<number,number>();
  for(const g of recordGroups(frames))for(const r of g.rows)counts.set(r.frame,(counts.get(r.frame)??0)+1);
  const indices=[...counts.keys()].sort((a,b)=>a-b);
  const spans:{start:number;last:number}[]=[];
  for(const i of indices){
    const prev=spans[spans.length-1];
    if(!prev||(counts.get(i)!>=3&&frames[i].us-frames[prev.last].us>=500000)||
      times.some(m=>m.us>frames[prev.last].us&&m.us<=frames[i].us&&cleanSetting(m.setting)))
      spans.push({start:i,last:i});
    else prev.last=i;
  }
  const structured=spans.length>0;
  if(!structured)spans.push(...alternateWindows(frames,times.filter(m=>cleanSetting(m.setting)).map(m=>m.us)));
  const file=input.source==='export'&&frames.length===1&&frames[0].direction==='out';
  if(!spans.length&&file)spans.push({start:0,last:0});
  return spans.slice(0,64).map(({start,last},i)=>{
    const us=frames[start].us;
    const after=i?frames[spans[i-1].last].us:-Infinity;
    const recent=times.filter(m=>m.us>after&&m.us<=us&&us-m.us<=500000);
    const settings:Setting[]=[];
    if(recent.every(m=>cleanSetting(m.setting)))for(const m of recent)settings.push(cleanSetting(m.setting)!);
    const visible:Setting[]=[];
    if(!input.markersLimited&&Array.isArray(input.markers)&&input.markers.length<=2112){
      const candidates=input.markers.filter(m=>m?.label==='visible'&&Number.isSafeInteger(m.us)&&m.us<=us&&us-m.us<=500000);
      for(const m of candidates){
        const v=cleanSetting(m.setting);
        if(!v||settings.some(x=>x.parameter===v.parameter)||visible.some(x=>x.parameter===v.parameter))continue;
        if(candidates.some(x=>x.setting?.parameter===v.parameter&&(x.setting.value!==v.value||x.setting.unit!==v.unit)))continue;
        visible.push(v);
      }
    }
    const manual:Setting[]=[];
    if(Array.isArray(input.readings))for(const r of input.readings.slice(0,64)){
      if(!r||r.start!==start)continue;
      for(const [parameter,unit] of [['power','%'],['frequency','kHz'],['pulse','µs']]){
        const s=cleanSetting({parameter,unit,value:r[parameter as keyof Reading]});
        if(s)manual.push(s);
      }
    }
    const next=spans[i+1]?.start??frames.length;
    let end=last+1;
    while(end<next&&frames[end].direction==='in'&&frames[end].us-frames[last].us<=250000)end++;
    return {start,end,us,structured,file,settings,visible,manual,limited:spans.length>64};
  });
}
