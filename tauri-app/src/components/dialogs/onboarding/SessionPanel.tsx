import {livePlan} from '../../../services/laserEvidenceReview';
import { uploadWindows, type Reading } from '../../../services/laserEvidenceSweep';
import { listen } from '@tauri-apps/api/event';
import { invoke } from '../../../services/invoke';
import { LinkProject, ParameterReview } from './EvidenceGuide';
import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { addSession, inspectSession, observations, projects, sessionIndex } from '../../../services/laserEvidenceSessions';
import { exportData,readRecording } from '../../../services/laserEvidenceFrames';
import { Button } from '../../shared/Button';

const seriesFields=['power','frequency','pulse'] as const;
export function SessionPanel({usb}:{usb:boolean}) {
  const {t}=useTranslation();
  const data=useOnboardingStore(s=>s.evidence);
  const busy=useOnboardingStore(s=>s.busy);
  const capture=useOnboardingStore(s=>s.captureEvidence);
  const update=useOnboardingStore(s=>s.updateEvidence);
  const [reading,read]=useState(false);
  const [failed,fail]=useState(false);
  const [visible,watch]=useState(false);
  const [mask,seen]=useState(0);
  const [observing,observe]=useState(false);
  const [match,setMatch]=useState(false);
  const [normal,setNormal]=useState(false);
  const [stopping,stop]=useState(false);
  const [live,setLive]=useState<number[]>();
  const [running,run]=useState(false);
  const sessions=data.sessions??[];
  const locked=reading||busy||running;
  const stats=useMemo(()=>data.sessions?.map(s=>inspectSession(s.trace,data.idle?.trace.frames))??[],[data.sessions,data.idle]);
  const index=useMemo(()=>sessionIndex(data.sessions??[],data.idle?.trace.frames),[data.sessions,data.idle]);
  const windows=useMemo(()=>data.sessions?.map(s=>uploadWindows({...s.trace,source:s.source,frames:s.trace.frames??[]}))??[],[data.sessions]);
  const advice=livePlan(live,observing?mask:undefined,!!data.idle?.trace.frames?.length||sessions.some(s=>s.observed==='idle'),
    !!data.connect?.trace.frames?.length,!!data.projects?.length);
  const labelWindow=(i:number,start:number,key:'power'|'frequency'|'pulse',value:number)=>{
    const entries=sessions[i].readings??[];
    const row:Reading={...entries.find(r=>r.start===start),start};
    if(Number.isFinite(value))row[key]=value;
    else delete row[key];
    update({sessions:sessions.map((x,j)=>i===j?{...x,readings:[...entries.filter(r=>r.start!==start),row]}:x)});
  };
  const finish=async()=>{
    stop(true);
    try { if(!await invoke<boolean>('onboarding_finish_recording'))stop(false); }
    catch {stop(false);fail(true);}
  };
  const launch=async(long:boolean,series=false)=>{
    setNormal(long);seen(0);observe(visible);watch(false);
    run(true);
    fail(false);
    setLive(undefined);
    let detachVisible:(()=>void)|undefined;
    let detach:(()=>void)|undefined;
    try {
      if(visible)detachVisible=await listen<number>('onboarding-visible',ev=>seen(ev.payload));
      try {detach=await listen<number[]>('onboarding-usb-progress',ev=>setLive(ev.payload));}
      catch { /* Recording works without the optional progress channel. */ }
      await capture('idle',{mode:'rawUsb',...(visible?{visible:true}:{}),session:long?'normal':true,correlate:(match||series)?'first':undefined}); }
    finally {detachVisible?.();detach?.();run(false);stop(false);}
  };
  const load=async(files:File[],raw:boolean,exportsOnly=false)=>{
    if(!files.length)return;
    const initial=useOnboardingStore.getState();
    read(true);fail(false);
    try {
      let next=sessions;
      if (raw) {
        if(files.length+sessions.length>8) throw Error('limit');
        if(exportsOnly&&files.reduce((n,f)=>n+f.size,0)>2097152)throw Error('limit');
        for(const file of files) next=addSession(next,{source:exportsOnly?'export':'import',observed:'unspecified',
          trace:exportsOnly?exportData(await file.arrayBuffer()):await readRecording(file)});
      }
      const patch=raw ? {sessions:next} : {projects:await projects(files)};
      const now=useOnboardingStore.getState();
      if(now.session===initial.session && now.step==='dossier' && !now.busy && now.evidence===data)update(patch);
    } catch {fail(true);}
    finally {read(false);}
  };
  return <details data-evidence-sessions className="space-y-2 rounded-bb-control border border-bb-border p-3">
    <summary className="cursor-pointer font-semibold">{t('dialog.onboarding.evidence.sessionTitle')}</summary>
    <p>{t('dialog.onboarding.evidence.sessionInfo')}</p>
    {usb && <>
      <label className="block"><input type="checkbox" disabled={locked} checked={visible}
        onChange={ev=>watch(ev.target.checked)} />{t('dialog.onboarding.evidence.visibleConsent')}</label>
      {observing&&mask!==7&&<p role="status">{t('dialog.onboarding.evidence.visibleGap',{names:seriesFields.filter((_,i)=>!(mask&(1<<i))).join(', ')})}</p>}
      {observing&&mask===7&&<p>{t('dialog.onboarding.evidence.visibleSeen')}</p>}
      <label className="block"><input type="checkbox" disabled={locked} checked={match}
        onChange={ev=>setMatch(ev.target.checked)} />{t('dialog.onboarding.evidence.sessionMatch')}</label>
      <Button disabled={locked||sessions.length>=8} onClick={()=>void launch(false)}>{t('dialog.onboarding.evidence.sessionRecord')}</Button>
      <Button disabled={locked||sessions.length>=8} onClick={()=>void launch(true)}>{t('dialog.onboarding.evidence.normalUse')}</Button>
      <Button disabled={locked||sessions.length>=8} onClick={()=>void launch(true,true)}>{t('dialog.onboarding.evidence.seriesButton')}</Button>
      <p>{t('dialog.onboarding.evidence.seriesHelp')}</p>
      <p>{t('dialog.onboarding.evidence.normalInfo')}</p>
      {running && live && <p role="status">{t('dialog.onboarding.evidence.liveCounts',{out:live[0],incoming:live[1],kb:Math.ceil(live[2]/1024)})}
        {(!live[0]||!live[1])&&t('dialog.onboarding.evidence.noDuplex')}
        {(live[2]>1572864||live[0]+live[1]>=6000)&&t('dialog.onboarding.evidence.nearLimit')}</p>}
      {running&&live&&<p>{t('dialog.onboarding.evidence.adapt_'+advice)}</p>}
      {running && normal && <Button disabled={stopping} onClick={finish}>{t('dialog.onboarding.evidence.finishOnly')}</Button>}
      {running && !normal && <p role="status">{t('dialog.onboarding.evidence.sessionRunning')}</p>}
    </>}
    <label className="block">{t('dialog.onboarding.evidence.sessionImport')}
      <input type="file" multiple className="block max-w-full" disabled={locked} onChange={ev=>{
        void load(Array.from(ev.target.files??[]),true);ev.target.value='';
      }}/></label>
    <label className="block">{t('dialog.onboarding.evidence.exportSeries')}
      <input type="file" multiple className="block max-w-full" disabled={locked} onChange={ev=>{
        void load(Array.from(ev.target.files??[]),true,true);ev.target.value='';
      }}/></label>
    {sessions.length>1 && <p>{t('dialog.onboarding.evidence.sessionIndex',{count:index.requests.length,matched:index.repeatedEvents.length})}</p>}
    {!!index.duplicates.length && <p>{t('dialog.onboarding.evidence.duplicateTrace')}</p>}
    {sessions.map((s,i)=>{
      const a=stats[i];
      return <div key={i} className="border-t border-bb-border py-2">
        <p>{t('dialog.onboarding.evidence.sessionStats',{n:i+1,requests:a.requests,distinct:a.distinctRequests,
          markers:a.timeline.rows.length})}</p>
        <p>{a.hasBaseline?t('dialog.onboarding.evidence.sessionCompare',{outside:a.outsideIdle,changes:a.changedReplies}):t('dialog.onboarding.evidence.needIdle')}</p>
        {!!windows[i]?.length && <details open>
          <summary>{t('dialog.onboarding.evidence.seriesCount',{count:windows[i].length})}</summary>
          <p>{t('dialog.onboarding.evidence.seriesLabels')}</p>
          {windows[i].map(w=><fieldset key={w.start} className="my-2 space-y-1" disabled={locked}>
            <legend>{t('dialog.onboarding.evidence.seriesWindow',{ms:Math.round(w.us/1000),count:w.end-w.start})}</legend>
            {w.visible.map((v,k)=><p key={k}>{t('dialog.onboarding.evidence.seriesVisible',{name:v.parameter,value:v.value,unit:v.unit})}</p>)}
            {w.settings.map((v,k)=><p key={k}>{t('dialog.onboarding.evidence.seriesLog',{name:v.parameter,value:v.value,unit:v.unit})}</p>)}
            {seriesFields.map(key=><label key={key} className="inline-block mr-2">
              {t('dialog.onboarding.evidence.series_'+key)}
              <input className="block w-24 rounded-bb-control border border-bb-border bg-transparent" type="number"
                min={0} max={key==='power'?100:1e9} step="any" value={s.readings?.find(r=>r.start===w.start)?.[key]??''}
                onChange={ev=>labelWindow(i,w.start,key,ev.target.valueAsNumber)} />
            </label>)}
          </fieldset>)}
        </details>}
        {s.trace.markers && !a.timeline.rows.length && <p>{t('dialog.onboarding.evidence.noActions')}</p>}
        {a.timeline.limited && <p>{t('dialog.onboarding.evidence.cappedActions')}</p>}
        {a.timeline.rows.slice(0,16).map((m,j)=><p key={j}>{t('dialog.onboarding.evidence.actionRow',{
          name:t('dialog.onboarding.evidence.log_'+m.label),ms:m.us/1000,index:m.index??'–',status:t('dialog.onboarding.evidence.match_'+m.status)})}</p>)}
        {!!data.projects?.length && <LinkProject session={s} projects={data.projects} disabled={locked}
          change={patch=>update({sessions:sessions.map((x,j)=>i===j?{...x,...patch}:x)})} />}
        <label>{t('dialog.onboarding.evidence.sessionObserved')}<select value={s.observed} disabled={locked}
          onChange={ev=>update({sessions:sessions.map((x,j)=>i===j?{...x,observed:ev.target.value}:x)})}>
          {observations.map(k=><option value={k} key={k}>{t('dialog.onboarding.evidence.log_'+k)}</option>)}
        </select></label>
        <Button disabled={locked} onClick={()=>update({sessions:sessions.filter((_,j)=>i!==j)})}>{t('dialog.onboarding.evidence.dropSession')}</Button>
      </div>;
    })}
    <label className="block">{t('dialog.onboarding.evidence.selectProjects')}
      <input type="file" multiple disabled={locked} className="block max-w-full" onChange={ev=>{
        void load(Array.from(ev.target.files??[]),false);ev.target.value='';
      }}/></label>
    {!!data.projects?.length && <>
      <p>{t('dialog.onboarding.evidence.projectStats',{n:data.projects.length,files:data.projects.reduce((n,p)=>n+p.copies,0)})}</p>
      {data.projects.map((p,i)=><p key={p.sha256}>{t('dialog.onboarding.evidence.projectItem',{n:i+1,id:p.sha256.slice(0,10),bytes:p.bytes})}</p>)}
      <Button disabled={locked} onClick={()=>update({projects:undefined})}>{t('dialog.onboarding.evidence.dropProjects')}</Button>
    </>}
    {!!sessions.length && !!data.projects?.length && <ParameterReview data={data} />}
    {failed && <p role="alert">{t('dialog.onboarding.evidence.sessionError')}</p>}
  </details>;
}
