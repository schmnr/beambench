import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { invoke } from '../../../services/invoke';
import { addFiles, type ArchiveItem, type FileKind } from '../../../services/laserEvidenceArchive';
import { ownerSpecs, specFields, type OwnerSpecs } from '../../../services/laserEvidence';
import { observations } from '../../../services/laserEvidenceSessions';
import { useOnboardingStore, useReportDossier } from '../../../stores/onboardingStore';
import { Select } from '../../shared/Select';
import { Button } from '../../shared/Button';

const identityFields = ['controller', 'firmware', 'software'] as const;
const events = [...observations, 'initialize', 'fileRead', 'light', 'auxiliary', 'restart', 'mixed', 'timing'];

// Full recordings stay in this component. They never enter the report or send path.
export function PrivateArchive({ disabled }: { disabled: boolean }) {
  const { t } = useTranslation();
  const dossier = useReportDossier();
  const evidence = useOnboardingStore(s => s.evidence);
  const [items, setItems] = useState<ArchiveItem[]>([]);
  const [names, setNames] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const [approval, setApproval] = useState<string | null>(null);
  const [reported, setReported] = useState<OwnerSpecs>(evidence.ownerSpecs ?? {});
  const [identity, setIdentity] = useState({
    controller: evidence.controller ?? '', software: evidence.software ?? '', firmware: evidence.firmware ?? '',
  });
  const [include, setInclude] = useState(false);
  const label = (key: string) => {
    switch (key) {
      case 'light': return t('dialog.device_settings.bsl_work_light');
      case 'auxiliary': return t('dialog.onboarding.evidence.auxControls');
      case 'restart': return t('dialog.onboarding.evidence.stopRecovery');
      case 'mixed': return t('dialog.onboarding.evidence.sourceSwitch');
      case 'timing': return t('dialog.onboarding.evidence.delayModes');
      default: return t('dialog.onboarding.evidence.log_' + key);
    }
  };
  const machine = include ? {
    model: dossier.brand_and_model, sources: dossier.laser_sources, workspace: dossier.workspace_mm,
    ...identity, ownerReported: ownerSpecs(reported),
  } : undefined;
  const review = JSON.stringify(machine ?? null);
  const consent = approval === review;
  const reset = () => { setApproval(null); setNotice(''); };
  const load = async (files: File[], kind: FileKind) => {
    if (!files.length || busy) return;
    reset();
    setBusy(true);
    try {
      const localNames = { ...names };
      const next = await addFiles(items, files, kind, (hash, name) => { localNames[hash] = name; });
      setNames(localNames);
      setItems(next);
    }
    catch (err) {
      const code = err instanceof Error ? err.message : '';
      const key = code === 'pcapng' ? 'archiveError_pcapng'
        : code === 'multiple devices' ? 'archiveError_devices'
        : code === 'size' ? 'archiveError_size'
        : code === 'settings' || code === 'conflicting settings' ? 'archiveError_settings'
        : 'archiveError';
      setNotice(t('dialog.onboarding.evidence.' + key));
    }
    finally { setBusy(false); }
  };
  const save = async () => {
    if (!consent || !items.length || busy || disabled) return;
    setBusy(true);
    reset();
    try {
      const trace = {
        schema: 'beam-bench-transfers-v1', recordings: [],
        archive: { version: 1, files: items, machine },
      };
      if (await invoke<boolean>('onboarding_save_payload', { trace })) setNotice(t('dialog.onboarding.evidence.savedBundle'));
    } catch { setNotice(t('dialog.onboarding.evidence.draftResult_failed')); }
    finally { setBusy(false); }
  };
  const projects = items.filter(x => x.kind === 'project');
  const kinds: FileKind[] = ['pcap', 'project', 'settings'];
  const input = (kind: FileKind) => <label key={kind} className="block">
    {kind === 'project' ? t('dialog.onboarding.evidence.area_projects') : kind === 'settings' ? t('dialog.onboarding.evidence.includeSettings') : t('dialog.onboarding.evidence.recordBytes')}
    <input className="block w-full" type="file" multiple accept={kind === 'project' ? undefined : kind === 'settings' ? '.cor,.cfg,.calib' : '.pcap,.cap'}
      onChange={ev => {
        const files = Array.from(ev.target.files ?? []);
        ev.target.value = '';
        void load(files, kind);
      }} />
  </label>;
  return <details className="rounded-bb-control border border-bb-border p-3 text-label text-bb-text">
    <summary className="cursor-pointer font-semibold">{t('dialog.onboarding.evidence.archiveTitle')}</summary>
    <fieldset disabled={disabled || busy} className="mt-2 min-w-0 space-y-2">
      <p>{t('dialog.onboarding.evidence.sessionInfo')}</p>
      <p className="text-bb-warning-fg">{t('dialog.onboarding.evidence.privateWarning')}</p>
      <p className="text-hint">{t('dialog.onboarding.evidence.archiveLimits')}</p>
      {kinds.map(input)}
      {items.map((file, i) => {
        const patch = (change: Partial<ArchiveItem>) => {
          reset();
          setItems(items.map(x => x === file ? { ...x, ...change } : x));
        };
        return <fieldset key={file.sha256 + (file.role ?? '')} className="min-w-0 space-y-1 border-t border-bb-border pt-2">
          <legend>{file.role ?? (file.stats ? t('dialog.onboarding.evidence.bundleRow', {
            action: 'PCAP ' + (i + 1), outgoing: file.stats.outbound, incoming: file.stats.inbound, bytes: file.bytes,
          }) : t('dialog.onboarding.evidence.projectItem', { n: i + 1, bytes: file.bytes, id: file.sha256.slice(0, 12) }))}</legend>
          {!file.role && <p className="break-all">{names[file.sha256]}</p>}
          <code className="block break-all text-hint">{file.sha256}</code>
          {file.stats && <>
            <Select label={t('dialog.onboarding.evidence.sessionObserved')} value={file.event}
              options={events.map(k => ({ value: k, label: label(k) }))}
              onChange={event => patch({ event })} />
            {!!projects.length && <Select label={t('dialog.onboarding.evidence.linkProject')} value={file.projectHash}
              options={[
                { value: '', label: t('dialog.onboarding.evidence.log_unspecified') },
                ...projects.map(p => ({ value: p.sha256, label: names[p.sha256] + ' · ' + p.sha256.slice(0, 12) })),
              ]}
              onChange={projectHash => patch({ projectHash })} />}
          </>}
          <label className="block">{t('dialog.onboarding.field_notes')}
            <textarea className="block w-full bg-bb-bg" rows={2} value={file.notes} maxLength={600}
              onChange={ev => patch({ notes: ev.target.value })} />
          </label>
          <Button onClick={() => {
            reset();
            setItems(items.filter(x => x !== file).map(x => x.projectHash === file.sha256 ? { ...x, projectHash: '' } : x));
          }}>{t('dialog.onboarding.evidence.remove')}</Button>
        </fieldset>;
      })}
      {items.length > 0 && <>
        <label className="block"><input type="checkbox" checked={include} onChange={ev => {
          reset(); setInclude(ev.target.checked);
        }} /> {t('dialog.onboarding.evidence.ownerSpecs')}</label>
        {include && <div className="space-y-2">
          <p className="text-hint">{t('dialog.onboarding.evidence.specHint')}</p>
          {identityFields.map(key => (
            <label key={key} className="block">{t('dialog.onboarding.evidence.' + key)}
              <textarea className="block w-full bg-bb-bg" rows={1} value={identity[key]} maxLength={160}
                onChange={ev => { reset(); setIdentity({ ...identity, [key]: ev.target.value }); }} />
            </label>
          ))}
          {specFields.map(key => (
            <label key={key} className="block">{t('dialog.onboarding.evidence.' + key)}
              <textarea className="block w-full bg-bb-bg" rows={2} value={reported[key] ?? ''} maxLength={600}
                onChange={ev => { reset(); setReported({ ...reported, [key]: ev.target.value }); }} />
            </label>
          ))}
          <details>
            <summary>{t('dialog.onboarding.evidence.inspect')}</summary>
            <pre className="whitespace-pre-wrap break-all text-hint">{JSON.stringify(machine, null, 2)}</pre>
          </details>
        </div>}
        <label className="block"><input type="checkbox" checked={consent} onChange={ev => setApproval(ev.target.checked ? review : null)} /> {t('dialog.onboarding.evidence.permission')}</label>
        <Button disabled={!consent} onClick={() => void save()}>{t('dialog.onboarding.evidence.saveBundle')}</Button>
      </>}
      {notice && <p role="status">{notice}</p>}
    </fieldset>
  </details>;
}
