import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { invoke } from '../../../services/invoke';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { Button } from '../../shared/Button';

type Selection = { vid: number; pid: number };
const retry = ['cancelled', 'failed', 'driverFailed', 'manager'];
const enable = ['driver', 'service', 'update', ...retry];

export function DiscoverySetup({vid,pid}: Selection) {
  const {t}=useTranslation();
  const busy=useOnboardingStore(s=>s.busy);
  const [state,show]=useState('checking');
  const [revision,refresh]=useState(0);
  const command='onboarding_enable_discovery';
  useEffect(()=>{
    let active=true;
    show('checking');
    invoke<string>(command,{vid,pid,enable:false})
      .then(result=>{if(active)show(result);})
      .catch(()=>{if(active)show('unavailable');});
    return ()=>{active=false;};
  },[vid,pid,revision]);
  const start=async()=>{
    const store=useOnboardingStore;
    const session=store.getState().session;
    if(store.getState().busy||!enable.includes(state))return;
    store.setState({busy:true});
    show('working');
    try {
      const result=await invoke<string>(command,{vid,pid,enable:true,...(state==='update'?{update:true}:{})});
      if(session===store.getState().session)show(result);
    } catch {
      if(session===store.getState().session)show('failed');
    } finally {
      if(session===store.getState().session)store.setState({busy:false});
    }
  };
  if(!state||state==='unsupported')return null;
  const checkable=!['checking','working','ready','restart'].includes(state);
  const actionable=enable.includes(state);
  const label=state==='update'?'refresh':retry.includes(state)?'retry':'enable';
  return <section className="space-y-2 rounded-bb-control border border-bb-border p-3" aria-busy={state==='working'}>
    <strong>{t('dialog.onboarding.discovery.title')}</strong>
    <p role="status">{t('dialog.onboarding.discovery.'+state)}</p>
    {actionable&&<>
      <p className="text-hint">{t('dialog.onboarding.discovery.consent')}</p>
      <Button tone="primary" disabled={busy} onClick={()=>void start()}>
        {t('dialog.onboarding.discovery.'+label)}
      </Button>
    </>}
    {checkable&&!actionable&&
      <Button disabled={busy} onClick={()=>refresh(n=>n+1)}>{t('dialog.onboarding.discovery.recheck')}</Button>}
  </section>;
}
