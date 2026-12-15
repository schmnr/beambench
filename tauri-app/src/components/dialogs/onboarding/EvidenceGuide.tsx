import { LocalDraft } from './LocalDraft';
import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { compareSettings, coverage, projectHint, settingHints, parameters, units, type Parameter } from '../../../services/laserEvidenceGuide';
import type { Action, Evidence, Transport } from '../../../services/laserEvidence';
import type { ProjectSample, Session } from '../../../services/laserEvidenceSessions';
import { Button } from '../../shared/Button';

export function EvidenceGuide({transport,choose}:{transport:Transport;choose:(a:Action)=>void}){
  const {t}=useTranslation();
  const e=useOnboardingStore(s=>s.evidence);
  const d=useOnboardingStore(s=>s.dossier);
  const busy=useOnboardingStore(s=>s.busy);
  const [skip,setSkip]=useState<string[]>([]);
  const report=useMemo(()=>coverage(e,d,transport),[e,d,transport]);
  const [filter,request]=useState<{model:string;transport:string;areas:string[]}>();
  const requested=filter?.model===d.brand_and_model.trim()&&filter.transport===transport?filter.areas:undefined;
  const [error,fail]=useState(false);
  const follow=async(file:File)=>{
    fail(false);
    try {
      if(file.size>16384)throw Error();
      const data=JSON.parse(await file.text());
      if(data.schema!=='beam-bench-followup-v1'||data.transport!==transport||!d.brand_and_model.trim()||
        data.model!==d.brand_and_model.trim()||!Array.isArray(data.areas))throw Error();
      const areas=report.rows.filter(r=>data.areas.includes(r.area)).map(r=>r.area);
      if(!areas.length)throw Error();
      request({model:data.model,transport,areas});setSkip([]);
    }catch {fail(true);}
  };
  const pending=report.rows.filter(r=>(!requested||requested.includes(r.area))&&!skip.includes(r.area)&&r.state!=='collected'&&r.state!=='unavailable');
  const next=(pending.find(r=>r.state==='review')??pending[0])?.area;
  const title=(k:string)=>t('dialog.onboarding.evidence.area_'+k);
  const path=(k:string)=>['idle','connect','settings','firmware','validation','projects'].includes(k)?k:
    ['camera','focus','rotary','sources','interlock'].includes(k)?'accessory':
    ['power','geometry','frequency','pulse','speed'].includes(k)?'parameter':'sessions';
  const go=(k:string)=>{
    const dest=path(k);
    if(dest==='connect'||dest==='idle') choose(dest);
    const part=['connect','idle'].includes(dest)?'actions':['firmware','validation'].includes(dest)?'more':
      ['settings','accessory'].includes(dest)?'checks':'sessions';
    const el=document.querySelector<HTMLElement>('[data-evidence-'+part+']');
    if(el instanceof HTMLDetailsElement)el.open=true;
    el?.scrollIntoView?.({block:'center'});
  };
  return <div className="space-y-2 rounded-bb-control border border-bb-border p-3">
    <LocalDraft />
    {requested && <p>{t('dialog.onboarding.evidence.followupActive')}
      <Button onClick={()=>request(undefined)}>{t('dialog.onboarding.evidence.followupClear')}</Button></p>}
    <strong>{t('dialog.onboarding.evidence.guideProgress',{n:report.collected,total:report.rows.filter(x=>x.state!=='unavailable').length})}</strong>
    {next && <>
      <p>{t('dialog.onboarding.evidence.guideNext',{name:title(next)})}</p>
      <p>{t('dialog.onboarding.evidence.route_'+path(next))}</p>
      <Button disabled={busy} onClick={()=>go(next)}>{t('dialog.onboarding.evidence.goEvidence')}</Button>
      <Button disabled={busy} onClick={()=>setSkip([...skip,next])}>{t('dialog.onboarding.evidence.deferEvidence')}</Button>
    </>}
    {!!skip.length && <Button disabled={busy} onClick={()=>setSkip([])}>{t('dialog.onboarding.evidence.restoreEvidence')}</Button>}
    <details><summary>{t('dialog.onboarding.evidence.checkCoverage')}</summary>
      <label>{t('dialog.onboarding.evidence.followupLoad')}
        <input type="file" accept=".json" disabled={busy} onChange={ev=>{
          const file=ev.target.files?.[0];ev.target.value='';if(file)void follow(file);
        }}/></label>
      {error && <p role="alert">{t('dialog.onboarding.evidence.followupError')}</p>}
      {report.rows.map(r=><p key={r.area}>{title(r.area)} · {t('dialog.onboarding.evidence.stage_'+r.state)}</p>)}
      <p>{t('dialog.onboarding.evidence.coverageLimit')}</p>
    </details>
  </div>;
}

const input='min-w-0 max-w-full rounded-bb-control bg-bb-bg px-2 py-1';
export function LinkProject({session:s,projects,disabled,change}:{session:Session;projects:ProjectSample[];disabled:boolean;change:(patch:Partial<Session>)=>void}){
  const {t}=useTranslation();
  const setting=s.setting;
  const project=projects.find(p=>p.sha256===s.project);
  const hint=useMemo(()=>project?undefined:projectHint(s,projects),[s,project,projects]);
  const fields=useMemo(()=>project?settingHints(project):[],[project]);
  return <div className="space-y-1">
    {hint && <Button disabled={disabled} onClick={()=>change({project:hint.sha256,setting:undefined})}>
      {t('dialog.onboarding.evidence.matchProject',{n:projects.indexOf(hint)+1})}</Button>}
    {fields.map(f=><Button key={f.parameter} disabled={disabled} onClick={()=>change({setting:f})}>
      {t('dialog.onboarding.evidence.useField',{name:t('dialog.onboarding.evidence.param_'+f.parameter),value:f.value,unit:f.unit})}</Button>)}
    <label className="block">{t('dialog.onboarding.evidence.linkProject')}
      <select className={input} disabled={disabled} value={project?.sha256??''}
        onChange={ev=>change({project:ev.target.value||undefined,setting:undefined})}>
        <option value="">{t('dialog.onboarding.evidence.noLink')}</option>
        {projects.map((p,i)=><option key={p.sha256} value={p.sha256}>{t('dialog.onboarding.evidence.projectItem',{n:i+1,bytes:p.bytes,id:p.sha256.slice(0,10)})}</option>)}
      </select></label>
    {project && <label>{t('dialog.onboarding.evidence.settingLabel')}
      <select className={input} disabled={disabled} value={setting?.parameter??''} onChange={ev=>{
        const parameter=ev.target.value as Parameter;
        change({setting:parameter?{parameter,unit:units[parameter][0],value:NaN}:undefined});
      }}>
        <option value="">{t('dialog.onboarding.evidence.noLink')}</option>
        {parameters.map(k=><option value={k} key={k}>{t('dialog.onboarding.evidence.param_'+k)}</option>)}
      </select></label>}
    {project && setting && <>
      <input className={input} disabled={disabled} type="number" step="any" aria-label={t('dialog.onboarding.evidence.settingValue')}
        value={Number.isFinite(setting.value)?setting.value:''} onChange={ev=>change({setting:{...setting,value:ev.target.valueAsNumber}})}/>
      <select className={input} disabled={disabled} value={setting.unit} aria-label={t('dialog.onboarding.evidence.settingUnit')}
        onChange={ev=>change({setting:{...setting,unit:ev.target.value}})}>
        {units[setting.parameter].map(u=><option key={u}>{u}</option>)}
      </select>
    </>}
  </div>;
}
export function ParameterReview({data}:{data:Evidence}){
  const {t}=useTranslation();
  const pairs=useMemo(()=>compareSettings(data),[data]);
  return <div><p>{t('dialog.onboarding.evidence.compareHint')}</p>
    {pairs.map(p=><p key={p.left+'-'+p.right}>{t('dialog.onboarding.evidence.pairSummary',{
      a:p.left+1,b:p.right+1,field:t('dialog.onboarding.evidence.param_'+p.parameter),bytes:p.project.count,delta:p.project.lengthDelta,
      changed:p.aligned?p.messages:t('dialog.onboarding.evidence.unaligned')})}</p>)}</div>;
}
