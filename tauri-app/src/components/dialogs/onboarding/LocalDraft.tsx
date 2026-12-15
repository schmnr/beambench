import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import type { Evidence } from '../../../services/laserEvidence';
import type { OnboardingDossierInput } from '../../../types/onboarding';
import { Button } from '../../shared/Button';

type Draft={dossier:OnboardingDossierInput;evidence:Evidence;time:number};
async function localDraft(key:string,operation:'save'|'load'|'delete',draft?:Draft):Promise<Draft|undefined>{
  const db=await new Promise<IDBDatabase>((resolve,reject)=>{
    const r=indexedDB.open('beambench.discovery.v1',1);
    r.onupgradeneeded=()=>r.result.createObjectStore('drafts');
    r.onsuccess=()=>resolve(r.result);
    r.onerror=()=>reject(r.error);
  });
  try {
    return await new Promise((resolve,reject)=>{
      const tx=db.transaction('drafts',operation==='load'?'readonly':'readwrite');
      const store=tx.objectStore('drafts');
      const r=operation==='save'?store.put(draft,key):operation==='delete'?store.delete(key):store.get(key);
      tx.oncomplete=()=>resolve(operation==='load'?r.result:undefined);
      tx.onabort=()=>reject(tx.error);
    });
  }finally {db.close();}
}

export function LocalDraft(){
  const {t}=useTranslation();
  const key=useOnboardingStore(s=>s.triage?.fingerprint?.key);
  const busy=useOnboardingStore(s=>s.busy);
  const [locked,lock]=useState(false);
  const [pending,select]=useState<Draft>();
  const [notice,notify]=useState('');
  const [consent,approve]=useState(false);
  const id=key?'scan/'+key:'manual';
  const perform=async(op:'save'|'load'|'delete')=>{
    const current=useOnboardingStore.getState();
    lock(true);notify('');select(undefined);
    try {
      const row=await localDraft(id,op,op==='save'?{evidence:current.evidence,dossier:current.dossier,time:Date.now()}:undefined);
      if(useOnboardingStore.getState().session!==current.session)return;
      if(op==='load'&&row)select(row);
      else notify(op==='load'?'missing':op);
      approve(false);
    }catch {notify('failed');}
    finally {lock(false);}
  };
  const resume=()=>{
    if(!pending||busy||locked)return;
    useOnboardingStore.setState({evidence:pending.evidence,dossier:pending.dossier,error:null});
    select(undefined);notify('resumed');approve(false);
  };
  const save=()=>void perform('save'),load=()=>void perform('load'),remove=()=>void perform('delete');
  return <details className="space-y-2">
    <summary>{t('dialog.onboarding.evidence.draftTitle')}</summary>
    <p>{t('dialog.onboarding.evidence.draftPrivacy')}</p>
    {!key&&<p>{t('dialog.onboarding.evidence.manualSlot')}</p>}
    <label className="block"><input type="checkbox" disabled={locked||busy} checked={consent} onChange={ev=>approve(ev.target.checked)}/>
      {t('dialog.onboarding.evidence.draftAllow')}</label>
    <Button disabled={locked||busy||!consent} onClick={save}>{t('dialog.onboarding.evidence.draftSave')}</Button>
    <Button disabled={locked||busy} onClick={load}>{t('dialog.onboarding.evidence.draftFind')}</Button>
    <Button disabled={locked||busy||!consent} onClick={remove}>{t('dialog.onboarding.evidence.draftRemove')}</Button>
    {pending && <><p>{t('dialog.onboarding.evidence.draftConfirm',{model:pending.dossier.brand_and_model,when:new Date(pending.time).toLocaleString()})}</p>
      <Button disabled={locked||busy} onClick={resume}>{t('dialog.onboarding.evidence.draftRestore')}</Button></>}
    {notice&&<p role="status">{t('dialog.onboarding.evidence.draftResult_'+notice)}</p>}
  </details>;
}
