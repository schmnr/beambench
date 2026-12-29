import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ask } from '@tauri-apps/plugin-dialog';
import { useTranslation } from 'react-i18next';
import { create } from 'zustand';
import { Button } from '../shared/Button';

export interface LumosView {
  token: string;
  transfer_error?: string | null;
  address: string;
  fiber: boolean;
  frame: boolean;
  confirmed: boolean;
  started: boolean;
  controls: boolean;
  phase: 'uncertain' | 'waiting' | 'starting_frame' | 'framing' | 'running' | 'paused' | 'finished' | 'inactive' | 'stopped';
}

type Action = 'poll' | 'stop' | 'pause' | 'resume' | 'dismiss';
export const useLumos = create<{ view: LumosView | null; notice?: { token: string; message: string } }>(() => ({ view: null }));

export async function restoreLumos() {
  const previous = useLumos.getState().view;
  try {
    const view = await invoke<LumosView | null>('lumos_monitor', { request: { action: 'current' } });
    if (view && useLumos.getState().view === previous) useLumos.setState({ view });
  } catch {
    // Keep any existing monitor visible if the desktop is unavailable.
  }
}

export function LumosMonitor() {
  const view = useLumos((s) => s.view);
  useEffect(() => {
    if ('__TAURI_INTERNALS__' in window) void restoreLumos();
  }, []);
  return view ? <Monitor key={view.token} view={view} /> : null;
}

function Monitor({ view }: { view: LumosView }) {
  const { t } = useTranslation();
  const generation = useRef(0);
  const [pending, setPending] = useState<Action | null>(null);
  const [error, setError] = useState('');
  const { phase, token } = view;
  const notice = useLumos((s) => s.notice?.token === token ? s.notice.message : undefined);
  const transferError = view.transfer_error ?? notice;
  const ended = phase === 'finished' || phase === 'stopped' || phase === 'inactive';
  const labels = {
    uncertain: t('lumos.uncertain', 'Transfer uncertain. Check the machine.'),
    waiting: t('lumos.waiting', 'Waiting for the physical start button.'),
    starting_frame: t('lumos.starting_frame', 'Waiting for framing confirmation.'),
    framing: t('lumos.framing', 'Framing'),
    running: t('lumos.running', 'Running'),
    paused: t('lumos.paused', 'Paused'),
    finished: t('lumos.finished', 'Finished'),
    inactive: t('lumos.inactive', 'Idle. Completion was not confirmed.'),
    stopped: t('lumos.stopped', 'Stopped'),
  };
  useEffect(() => {
    if (pending || error || ended) return;
    let cancelled = false;
    const timer = setTimeout(async () => {
      try {
        const next = await invoke<LumosView | null>('lumos_monitor', { request: { token, action: 'poll' } });
        if (!cancelled && useLumos.getState().view?.token === token) useLumos.setState({ view: next });
      } catch (e) {
        if (!cancelled) setError(String(e));
      }
    }, 1000);
    return () => { cancelled = true; clearTimeout(timer); };
  }, [view, pending, error, ended, token]);

  async function control(action: Exclude<Action, 'poll'>) {
    if (pending && action !== 'stop') return;
    const id = ++generation.current;
    setPending(action);
    try {
      if (action === 'resume' && !await ask(t('lumos.resume_check', 'Confirm the correct laser, head, and paused job are ready. Resume on {{address}}?', { address: view.address }), { kind: 'warning' })) return;
      if (action === 'dismiss' && !ended && !await ask(t('lumos.dismiss_check', 'Closing the monitor cannot cancel a pending file or stop the machine. Confirm it is safe at the laser before closing.'), { kind: 'warning' })) return;
      if (generation.current !== id || useLumos.getState().view?.token !== token) return;
      const command = action === 'dismiss' && !ended ? 'release_after_check' : action;
      const next = await invoke<LumosView | null>('lumos_monitor', { request: { token, action: command } });
      if (generation.current !== id) return;
      if (useLumos.getState().view?.token === token) useLumos.setState(next ? { view: next } : { view: null, notice: undefined });
      setError('');
    } catch (e) {
      if (generation.current === id) setError(String(e));
    } finally {
      if (generation.current === id) setPending(null);
    }
  }

  const run = (action: Exclude<Action, 'poll'>) => () => void control(action);
  const stopping = pending === 'stop';
  const stop = run('stop');
  const pause = run('pause');
  const resume = run('resume');
  const dismiss = run('dismiss');
  return (
    <section className="mx-2 my-1 space-y-1 rounded-bb-control border border-bb-border p-2 text-label" aria-label={t('lumos.title', 'Lumos Wi-Fi')}>
      <strong>{t('lumos.title', 'Lumos Wi-Fi')} · {view.fiber ? t('transfer.fiber', '50 W fiber') : t('transfer.diode', '10 W diode')} · {view.address}</strong>
      <p role="status">{error ? t('lumos.unknown', 'State unknown. Check the laser now.') : labels[phase]}</p>
      {transferError && <p role="alert">{transferError}</p>}
      {error && <p role="alert">{error}</p>}
      {!view.confirmed && <p className="text-bb-warning">{t('lumos.receipt', 'No confirmed receipt. Do not start this file.')}</p>}
      {!view.controls && <p>{t('lumos.no_id', 'No unique device ID. Use controls on the laser only.')}</p>}
      {!ended && <p>{t('lumos.local', 'Controls are experimental. Stay at the laser and use the physical stop if needed. Closing the app leaves pending files on the machine.')}</p>}
      <div className="flex flex-wrap gap-1">
        {(view.controls && !ended && (phase === 'running' || phase === 'paused' || view.frame)) &&
          <Button tone="danger" disabled={stopping} onClick={stop}>{t('lumos.stop', 'Stop')}</Button>}
        {view.controls && !error && phase === 'running' && <Button disabled={!!pending} onClick={pause}>{t('lumos.pause', 'Pause')}</Button>}
        {view.controls && !error && phase === 'paused' && view.started && view.confirmed &&
          <Button tone="caution" disabled={!!pending} onClick={resume}>{t('lumos.resume', 'Resume')}</Button>}
        {error && <Button disabled={!!pending} onClick={() => { setError(''); }}>{t('lumos.retry', 'Check again')}</Button>}
        <Button tone="quiet" disabled={!!pending} onClick={dismiss}>{t('lumos.close', 'Close monitor')}</Button>
      </div>
    </section>
  );
}
