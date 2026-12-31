import { discoveredSerialPortName } from '../../../utils/serialPorts';
import { TextInput } from '../../shared/TextInput';
import { Select } from '../../shared/Select';
import { DiscoverySetup, DiscoveryReminder } from './DiscoverySetup';
import { EvidenceGuide } from './EvidenceGuide';
import { SessionPanel } from './SessionPanel';
import { correlate } from '../../../services/laserEvidenceCorrelation';
import { ActionExamples } from './ActionExamples';
import { DriverChecks } from './DriverChecks';
import { invoke } from '../../../services/invoke';
import { exportData, readRecording, maxBytes, variety } from '../../../services/laserEvidenceFrames';
import { listen } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { compareReport, detected, importEvents, maxFile, transports, type Action, type Evidence, type Transport } from '../../../services/laserEvidence';
import { Button } from '../../shared/Button';
import { DIALOG_TONE, DialogNotice } from '../../shared/DialogPrimitives';
import { isUsbCaptureUnsupportedPlatform } from '../../../utils/platform';

const fields = ['controller', 'firmware', 'software', 'settings', 'previous', 'build'] as const;
const actions: Action[] = ['idle', 'connect'];
const checks = ['unknown', 'linked', 'failed', 'unavailable'];
const results = ['untested', 'recognized', 'statusMatches', 'statusDiffers', 'regression'];

export function EvidencePanel() {
  const { t } = useTranslation();
  const text = (key: string) => t(`dialog.onboarding.evidence.${key}`);
  const triage = useOnboardingStore((s) => s.triage);
  const network = useOnboardingStore((s) => s.networkOnly);
  const advanced = useOnboardingStore((s) => s.advancedCapture);
  const data = useOnboardingStore((s) => s.evidence);
  const busy = useOnboardingStore((s) => s.busy);
  const update = useOnboardingStore((s) => s.updateEvidence);
  const capture = useOnboardingStore((s) => s.captureEvidence);
  const remote = useRemoteHostStore((s) => s.enabled);
  const [chosen, setAction] = useState<Action | undefined>(undefined);
  const [running, setRunning] = useState(false);
  const [invalid, setInvalid] = useState(false);
  const transport = data.transport ?? detected(triage, network);
  const devices = triage?.diff.usb_devices ?? [];
  const target = devices.length === 1 && !remote && (transport === 'usb' || transport === 'serial') ? devices[0] : null;
  const usbCaptureUnsupported = isUsbCaptureUnsupportedPlatform();
  const canRecordLiveUsb = Boolean(target) && !usbCaptureUnsupported;
  const probedPort = useOnboardingStore(s => s.probedPort);
  const [selector, select] = useState(() => {
    if (!triage || transport !== 'serial') return '';
    const ports = triage.diff.serial_ports;
    if (probedPort && ports.some(port => port.port_name === probedPort)) return probedPort;
    return discoveredSerialPortName(ports) ?? '';
  });
  const [hosts, setHosts] = useState<string[]>();
  const [searching, setSearching] = useState(false);
  const discover = async () => {
    setSearching(true);
    try {
      setHosts(await invoke<string[]>('onboarding_network_lasers'));
    } catch {
      setHosts([]);
    } finally { setSearching(false); }
  };
  const [adapters, setAdapters] = useState<[string, string][]>([]);
  const [adapter, setAdapter] = useState('');
  const [fileError, setFileError] = useState(false);
  const [watching, watch] = useState(false);
  const [ready, setReady] = useState(false);
  const mode = transport === 'other' || transport === 'usb' || remote ? null : transport;
  const action = transport === 'file' ? 'connect' : chosen ?? (target && !data.request ? 'connect' : 'idle');
  const current = data[action];
  const patterns = current?.trace.frames ? variety(current.trace.frames) : 0;
  const progress = text(ready ? 'recordingNow' : 'preparing');
  const observe = async (kind: 'log' | 'live' | 'offline' | 'stats' = 'stats') => {
    if (remote) return;
    watch(true);
    setReady(false);
    setInvalid(false);
    let stop;
    try {
      stop = await listen('onboarding-recorder-ready', () => setReady(true));
      if (kind === 'log') await capture(action, { mode: 'hexLog' });
      else if (kind === 'live' || kind === 'offline') {
        let id = kind === 'offline' ? 'offline' : adapter;
        if (!id) {
          const list = await invoke<[string, string][]>('onboarding_adapters');
          setAdapters(list);
          if (list.length !== 1) return;
          id = list[0][0];
          setAdapter(id);
        }
        await capture(action, { mode: 'lanData', target: selector.trim(), adapter: id });
      } else if (mode) await capture(action, { mode, target: selector.trim() });
    } catch (err) { useOnboardingStore.getState().setError(String(err)); }
    finally { stop?.(); watch(false); setReady(false); }
  };
  const startLive = () => void observe('live');
  const startOffline = () => void observe('offline');
  const startLog = () => void observe('log');
  const timeline = action==='connect' && current?.trace.markers ? correlate(current.trace,data.idle?.trace.frames) : null;
  const [counts,setCounts]=useState<number[]>();
  const record = async (full = false, correlate?:'first'|'repeat') => {
    setRunning(true);
    setInvalid(false);
    setCounts(undefined);
    let off:(()=>void)|undefined;
    try {
      try { off=await listen<number[]>('onboarding-usb-progress',e=>setCounts(e.payload)); }
      catch { /* Older hosts can still return the final sample. */ }
      await capture(action, full ? { mode: 'rawUsb', ...(correlate ? {correlate} : {}) } : undefined); } finally { off?.();setRunning(false); }
  };
  const matchFirst = () => void record(true, 'first');
  const matchAgain = () => void record(true, 'repeat');
  const readData = async (file: File) => {
    const initial = useOnboardingStore.getState();
    setFileError(false);
    try {
      if (!file.size || file.size > maxBytes) throw new Error();
      const binary = transport === 'file';
      const trace = binary ? exportData(await file.arrayBuffer()) : await readRecording(file);
      const now = useOnboardingStore.getState();
      if (now.session !== initial.session || now.evidence !== initial.evidence || now.step !== 'dossier' || now.busy) return;
      update({ [action]: { trace, source: binary ? 'fileData' : 'hexLog', share: [] } });
    } catch { setFileError(true); }
  };
  const load = async (file: File) => {
    const state = useOnboardingStore.getState();
    setInvalid(false);
    try {
      if (file.size > maxFile) throw new Error();
      const trace = importEvents(await file.text());
      const latest = useOnboardingStore.getState();
      if (latest.session !== state.session || latest.evidence !== state.evidence || latest.step !== 'dossier' || latest.busy) return;
      update({ [action]: { source: 'csv', trace, share: [] } });
    } catch { setInvalid(true); }
  };
  const compare = async (file: File) => {
    const initial = useOnboardingStore.getState();
    let comparison: string;
    try {
      if (file.size > 2 * 1024 * 1024) throw new Error();
      comparison = compareReport(await file.text(), triage);
    } catch { comparison = 'invalidReport'; }
    const latest = useOnboardingStore.getState();
    if (initial.session === latest.session && initial.evidence === latest.evidence && latest.step === 'dossier') {
      update({ comparison });
    }
  };
  const toggle = (index: number) => {
    if (!current) return;
    const share = current.share.includes(index) ? current.share.filter((i) => i !== index) : [...current.share, index];
    update({ [action]: { ...current, share } });
  };
  return (
    <section className="space-y-3 rounded-bb-panel border border-bb-border p-3 text-label text-bb-text" data-testid="laser-evidence">
      <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.evidence.privacy')}</p>

      {data.request && <p>{t('dialog.onboarding.evidence.request', { id: data.request })}</p>}
      <Select label={t('dialog.onboarding.evidence.transport')} options={transports.map(k=>({value:k,label:text(k)}))} disabled={busy}  value={transport}
          onChange={(event) => { select(''); setAction(undefined); setFileError(false); update({ transport: event as Transport, sessions:undefined,projects:undefined,idle: undefined, connect: undefined, settings: '', observed: undefined, outcomes: undefined, trials: undefined, supplements: undefined, configuration: undefined, validation: undefined }); }} />
      <div className="grid grid-cols-2 gap-2">
        {fields.slice(0, 4).map((field) => (
          <TextInput stacked key={field} label={text(field)} value={data[field] ?? ''} maxLength={100} disabled={busy}
            onChange={value => update({ [field]: value })} />
        ))}
      </div>
      <DriverChecks transport={transport} />
      <label className="flex items-center gap-2">
        <input type="checkbox" checked={advanced} disabled={busy || running || watching}
          onChange={ev => useOnboardingStore.setState({ advancedCapture: ev.target.checked })} />
        {t('dialog.onboarding.evidence.advancedCapture')}
      </label>
      {advanced && !remote && <EvidenceGuide transport={transport} choose={setAction} />}
      {advanced && !remote && <label className="block">
        <input type="checkbox" disabled={busy || triage?.summary_code === 'onboarding.triage.blind_scan' || !!data.sessions?.length || !!data.projects?.length || !!data.configuration?.length || !!data.connect || !!data.idle || !!data.trials?.length || !!data.supplements?.length}
          checked={!!data.unknown} onChange={(ev) => update({ unknown: ev.target.checked })} />
        {t('dialog.onboarding.evidence.neutralMode')}
      </label>}
      <p>{text(`guide_${transport}`)}</p>
      {(transport === 'usb' || Boolean(target)) && !remote && usbCaptureUnsupported && (
        <DialogNotice tone={DIALOG_TONE.info} testId="usb-capture-windows-only">
          {t('dialog.onboarding.evidence.usbWindowsOnly')}
        </DialogNotice>
      )}
      {!advanced && !busy && canRecordLiveUsb && target && /Windows/i.test(navigator.userAgent) && '__TAURI_INTERNALS__' in window &&
        <DiscoveryReminder key={target.vendor_id+'-'+target.product_id} vid={target.vendor_id} pid={target.product_id} />}
      {advanced && canRecordLiveUsb && target && /Windows/i.test(navigator.userAgent) && '__TAURI_INTERNALS__' in window &&
        <DiscoverySetup key={target.vendor_id+'-'+target.product_id} vid={target.vendor_id} pid={target.product_id} />}
      {(advanced || data.request) && <>
      <div data-evidence-actions className="flex flex-wrap gap-2 border-t border-bb-border pt-3">
        {actions.filter((key) => transport !== 'file' || key === 'connect').map((key) => <Button key={key} disabled={busy} aria-pressed={key === action}
          tone={key === action ? 'primary' : 'default'} onClick={() => { setInvalid(false); setFileError(false); setAction(key); }}>
          {transport === 'file' ? t('dialog.onboarding.evidence.export') : text(key)}{data[key] && t('dialog.onboarding.evidence.attached')}
        </Button>)}
      </div>
      <p>{transport === 'file' ? t('dialog.onboarding.evidence.fileAction') : t('dialog.onboarding.evidence.action_' + action)}</p>
      {!remote && <p className="text-hint text-bb-warning-fg">{t('dialog.onboarding.evidence.privateData')}</p>}
      {canRecordLiveUsb && target && <>
          <p>{t('dialog.onboarding.evidence.target', {
            id: [target.vendor_id, target.product_id].map((v) => v.toString(16).padStart(4, '0')).join(':'),
            seconds: data.limit ?? 12,
          })}</p>

        <Button tone="primary" disabled={busy || watching} onClick={() => void record(true)}>
          {t('dialog.onboarding.evidence.recordBytes')}
        </Button>
        {advanced && action==='connect' && transport==='usb' && <>
          <p className="text-hint">{t('dialog.onboarding.evidence.matchInfo')}</p>
          {!current && <Button disabled={busy || watching} onClick={matchFirst}>
            {t('dialog.onboarding.evidence.matchApp')}
          </Button>}
          {timeline && <>
            <Button disabled={busy || watching} onClick={matchAgain}>
              {t('dialog.onboarding.evidence.repeatApp')}
            </Button>
            {current?.trace.repeat && <Button disabled={busy} onClick={()=>update({connect:{...current,trace:{...current.trace,repeat:undefined}}})}>
              {t('dialog.onboarding.evidence.dropRepeat')}
            </Button>}
          </>}
        </>}
        {running && counts && <p>{t('dialog.onboarding.evidence.liveCounts',{out:counts[0],incoming:counts[1],kb:Math.ceil(counts[2]/1024)})}
          {(!counts[0]||!counts[1])&&t('dialog.onboarding.evidence.noDuplex')}</p>}
        {running && <p role="status">{t('dialog.onboarding.evidence.running')}</p>}
      </>}
      {!remote && transport === 'file' && <label className="block">
        {t('dialog.onboarding.evidence.fileBytes')}
        <input type="file" className="block max-w-full" disabled={busy} onChange={(ev) => {
          const f = ev.target.files?.[0]; ev.target.value = ''; if (f) void readData(f);
        }} />
      </label>}
      {mode && (advanced || !canRecordLiveUsb) && (
        <div className="space-y-2">
          {mode === 'network' && <div className="flex flex-wrap items-center gap-2">
            <Button busy={searching} disabled={busy || watching || searching} onClick={() => void discover()}>
              {t('dialog.onboarding.evidence.findNetwork')}
            </Button>
            {hosts?.map(ip => <Button key={ip} disabled={busy || watching} onClick={() => select(ip + ':')}>{ip}</Button>)}
            {hosts?.length === 0 && <span role="status">{t('dialog.onboarding.evidence.noNetwork')}</span>}
          </div>}
          <TextInput stacked label={t('dialog.onboarding.evidence.local_' + mode)} autoComplete="off" value={selector} disabled={busy || watching} onChange={select} />
          {mode === 'network' && <>
            {adapters.length > 1 && <Select hideLabel label={t('dialog.onboarding.evidence.adapter')} options={[{value:'',label:t('dialog.onboarding.evidence.adapter')},...adapters.map(([value,label])=>({value,label}))]} value={adapter} disabled={busy}
               onChange={(ev) => setAdapter(ev)} />}
            <p>{t('dialog.onboarding.evidence.lanInfo')}</p>
            <Button tone="primary" disabled={busy || watching || !selector.trim() || (adapters.length > 1 && !adapter)}
              onClick={startLive}>{t('dialog.onboarding.evidence.recordBytes')}</Button>
            <Button disabled={busy || watching || !selector.trim()} onClick={startOffline}>
              {t('dialog.onboarding.evidence.pcap')}
            </Button>
          </>}
          {mode === 'file' && <Button disabled={busy || watching} onClick={async () => {
            try {
              const path = await open({ directory: true, multiple: false });
              if (path) select(path);
            } catch { useOnboardingStore.getState().setError(t('dialog.onboarding.evidence.unavailableLocal')); }
          }}>{t('dialog.onboarding.evidence.choose')}</Button>}
          <p className="text-hint">{t('dialog.onboarding.evidence.scope_' + mode)}</p>
          <Button disabled={busy || watching || !selector.trim() || !!current?.trace.frames} onClick={() => void observe()}>
            {t('dialog.onboarding.evidence.recordLocal', { seconds: data.limit ?? 12 })}
          </Button>

        </div>
      )}
      {advanced && (canRecordLiveUsb ? (
        <>
          <Button disabled={busy || !!current?.trace.frames} onClick={() => void record()}>{t('dialog.onboarding.evidence.capture')}</Button>

        </>
      ) : !mode && !usbCaptureUnsupported && <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.evidence.alternative')}</p>)}
      {advanced && !remote && transport !== 'file' && <details open={!target && (transport === 'serial' || transport === 'bluetooth')}>
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.logTitle')}</summary>
        <p>{t('dialog.onboarding.evidence.logFormat')}</p>
        <Button disabled={busy || watching} onClick={startLog}>{t('dialog.onboarding.evidence.tail')}</Button>
        <input type="file" aria-label={t('dialog.onboarding.evidence.logTitle')} disabled={busy} className="block max-w-full"
          onChange={(ev) => { const f = ev.target.files?.[0]; ev.target.value = ''; if (f) void readData(f); }} />
      </details>}
      {watching && <p role="status">{progress}</p>}
      {fileError && <p role="alert">{t('dialog.onboarding.evidence.badBytes')}</p>}
      {advanced && <details>
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.import')}</summary>
        <p className="my-2">{t('dialog.onboarding.evidence.format')}</p>
        <input type="file" accept=".csv,text/csv" disabled={busy || !!current?.trace.frames} className="max-w-full"
          aria-label={t('dialog.onboarding.evidence.import')} onChange={(ev) => {
            const f = ev.target.files?.[0];
            ev.target.value = '';
            if (f) void load(f);
          }} />
        {invalid && <p role="alert">{t('dialog.onboarding.evidence.invalid')}</p>}
      </details>}
      {current && (
        <div className="space-y-2 rounded-bb-control bg-bb-bg p-2">
          {current.trace.frames && transport !== 'file' && <p>
            {t('dialog.onboarding.evidence.distinct', { count: patterns })}
            {action === 'connect' && current.trace.count >= 6 && patterns <= 2 && t('dialog.onboarding.evidence.polling')}
            {action === 'idle' && !data.connect?.trace.frames && t('dialog.onboarding.evidence.tryConnect')}
          </p>}
          {current.trace.frames && <strong>{t('dialog.onboarding.evidence.fullReady')}</strong>}
          <p role="status">{t('dialog.onboarding.evidence.' + (['csv', 'usbpcap'].includes(current.source) ? 'counts' : 'counts_' + current.source), {
            state: text(current.trace.samples[current.trace.samples.length - 1]?.endpoint ? 'online' : 'offline'),
            count: current.trace.count, incoming: current.trace.inbound, bytes: current.trace.bytes,
          })}</p>
          {current.trace.frames && transport !== 'file' && (!current.trace.inbound || current.trace.inbound === current.trace.count)
            && <p>{t('dialog.onboarding.evidence.oneWay')}</p>}
          {advanced && current.source === 'usbpcap' && !current.trace.frames && <details>
            <summary className="cursor-pointer">{t('dialog.onboarding.evidence.bytes', { count: current.share.length })}</summary>
            <p className="my-2 text-bb-warning-fg">{t('dialog.onboarding.evidence.warning')}</p>
            {current.trace.samples.map((sample, i) => (
              <label key={i} className="my-1 flex items-start gap-2 font-mono text-hint">
                <input type="checkbox" disabled={busy} checked={current.share.includes(i)} onChange={() => toggle(i)} />
                <span className="min-w-0 break-all">{t('dialog.onboarding.evidence.frame', {
                  ms: sample.ms, ep: sample.endpoint.toString(16), length: sample.length, prefix: sample.preview,
                })}</span>
              </label>
            ))}
          </details>}
          <Button disabled={busy} onClick={() => update({ [action]: undefined })}>{t('dialog.onboarding.evidence.remove')}</Button>
        </div>
      )}
      </>}
      {advanced && timeline && <details open className="space-y-2 rounded-bb-control border border-bb-border p-2">
        <summary>{t('dialog.onboarding.evidence.matchSummary',{count:timeline.rows.length,repeated:timeline.repeated})}</summary>
        <p>{timeline.rows.length ? t('dialog.onboarding.evidence.matchLimit') : t('dialog.onboarding.evidence.noActions')}</p>
        {timeline.duplicate && <p>{t('dialog.onboarding.evidence.duplicateTrace')}</p>}
        {timeline.limited && <p>{t('dialog.onboarding.evidence.cappedActions')}</p>}
        <div className="max-h-48 overflow-auto">
          {timeline.rows.map((r,i)=><p key={i}>{t('dialog.onboarding.evidence.actionRow',{
            name:t('dialog.onboarding.evidence.log_'+r.label),ms:(r.us/1000).toFixed(2),index:r.index??'—',
            status:t('dialog.onboarding.evidence.match_'+r.status),
          })}</p>)}
        </div>
      </details>}
      {advanced && !remote && <SessionPanel usb={canRecordLiveUsb} />}
      {advanced && !remote && <ActionExamples usb={canRecordLiveUsb} />}
      {(advanced || data.request) && <details data-evidence-more open={!!data.request}>
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.moreDetails')}</summary>
      <div className="grid grid-cols-2 gap-2">
        {fields.slice(4).map((field) => (
          <TextInput stacked key={field} label={text(field)} value={data[field] ?? ''} maxLength={field === 'previous' ? 72 : 100} disabled={busy}
              onChange={value => update({ [field]: value } as Partial<Evidence>)} />
        ))}
        <Select label={t('dialog.onboarding.evidence.status')} options={checks.map(k=>({value:k,label:text(k)}))} disabled={busy}  value={data.observed ?? checks[0]}
            onChange={(event) => update({ observed: event === checks[0] ? undefined : event })} />
        <Select label={t('dialog.onboarding.evidence.validation')} options={results.map(k=>({value:k,label:text(k)}))} disabled={busy}  value={data.validation ?? results[0]}
            onChange={(event) => update({ validation: event === results[0] ? undefined : event })} />
      </div>
      <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.evidence.validationHelp')}</p>
      {triage && <details>
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.compare')}</summary>
        <p className="my-2">{t('dialog.onboarding.evidence.compareHelp')}</p>
        <input type="file" accept=".json,application/json" className="max-w-full" disabled={busy}
          aria-label={t('dialog.onboarding.evidence.compare')} onChange={(ev) => {
            const f = ev.target.files?.[0];
            ev.target.value = '';
            if (f) void compare(f);
          }} />
        {data.comparison && <p role="status">{text(data.comparison)}</p>}
      </details>}
      </details>}
    </section>
  );
}
