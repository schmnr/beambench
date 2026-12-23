import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { labels } from './virtual/labels';
import { Grid3x3, Info, Terminal } from '../../icons';
import { virtualMachineService, type VirtualCatalog, type VirtualTarget } from '../../services/virtualMachineService';
import { useAutoStartStore } from '../../stores/autoStartStore';
import { useFootPedalStore } from '../../stores/footPedalStore';
import { useMachineStore } from '../../stores/machineStore';
import { remoteStopOffered, useRemoteHostStore } from '../../stores/remoteHostStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { DialogButton, DialogNotice, DialogTabs } from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { TextInput } from '../shared/TextInput';
import { Select } from '../shared/Select';
import { ReleaseMatrix } from './virtual/ReleaseMatrix';
import { VirtualTracePanel } from './virtual/VirtualTracePanel';

const TRACE = 'trace';
const MATRIX = 'matrix';
const CURRENT = 'current';
const PREFIX = 'virtual';
type Tab = typeof TRACE | typeof MATRIX;

export function VirtualMachineDialog({ onClose }: { onClose: () => void }) {
  // Keep the real controls visible throughout a live job, including pauses
  // and the interval between an automatic start request and its first motion.
  const machineBusy = useMachineStore((s) => !s.connectionPreview && (
    !!s.bslFrame || !!s.activeJobPurpose ||
    ['preparing', 'ready_to_run', 'running', 'paused'].includes(s.jobProgress?.state ?? '') ||
    ['running', 'paused'].includes(s.sessionState) ||
    ['run', 'hold', 'home', 'jog'].includes(s.machineStatus?.run_state ?? '')
  ));
  const pedal = useFootPedalStore((s) => s.armed || s.armRequested);
  const countdown = useAutoStartStore((s) => s.countdown !== null);
  // Remote mode suspends local polling. Keep the toolbar's Emergency Stop
  // accessible even if a poll fails or the host is still being configured.
  const remoteBusy = useRemoteHostStore((s) => s.enabled && (
    s.busy || remoteStopOffered(s.configured || !!s.snapshot, s.snapshot)
  ));
  const busy = machineBusy || pedal || countdown || remoteBusy;
  useEffect(() => {
    if (!busy) return;
    onClose();
    useNotificationStore.getState().push(remoteBusy ? labels.remoteBusy : labels.busy, 'warning');
  }, [busy, remoteBusy, onClose]);

  return busy ? null : <VirtualWorkspace onClose={onClose} />;
}

function VirtualWorkspace({ onClose }: { onClose: () => void }) {
  const [catalog, setCatalog] = useState<VirtualCatalog>();
  const [error, setError] = useState('');
  const [retry, setRetry] = useState(0);
  const [tab, setTab] = useState<Tab>('trace');
  const [target, setTarget] = useState<VirtualTarget>();
  const [query, setQuery] = useState('');
  const [fixture, setFixture] = useState('vector');

  useEffect(() => {
    let active = true;
    setError('');
    virtualMachineService.catalog().then((data) => {
      if (!active) return;
      if (!data.targets.length || !data.fixtures.length) {
        setError(labels.unavailable);
        return;
      }
      setCatalog(data);
      setTarget(data.targets.find((item) => item.kind === 'controller' && item.driver === 'grbl') ?? data.targets[0]);
      setFixture(data.fixtures.find((item) => item.id === 'vector')?.id ?? data.fixtures[0].id);
    }).catch((e) => { if (active) setError(String(e)); });
    return () => { active = false; };
  }, [retry]);

  const kinds = {
    controller: labels.controller, profile: labels.profile,
    preset: labels.preset, export: labels.export,
  };
  const search = query.trim().toLowerCase();
  const matches = (catalog?.targets ?? []).filter((item) =>
    [item.name, item.driver, item.id, kinds[item.kind], item.preset_id && `preset:${item.preset_id}`, item.preset_name]
      .join(' ').toLowerCase().includes(search));
  return createPortal(
    <MovableResizableDialogFrame
      title={labels.title} testId="virtual-machine-center" titleId="virtual-machine-title"
      initialWidth={1080} initialHeight={820} minWidth={480} minHeight={390} onRequestClose={onClose}
    >
      <div className="flex min-h-0 flex-1 flex-col bg-bb-bg/50 text-label text-bb-text">
        <div className="px-3 pt-3">
          <DialogNotice icon={<Info size={15} />} role="none">{labels.notice}</DialogNotice>
        </div>
        <DialogTabs<Tab>
          idPrefix={PREFIX} activeTab={tab} onChange={setTab}
          tabs={[
            { id: TRACE, label: labels.simulator, icon: <Terminal size={15} /> },
            { id: MATRIX, label: labels.matrix, icon: <Grid3x3 size={15} /> },
          ]}
        />
        <div role="tabpanel" id="virtual-panel" aria-labelledby={`virtual-tab-${tab}`}
          className="min-h-0 flex-1 overflow-y-auto p-3">
          {error ? (
            <DialogNotice tone="error" role="alert" actions={
              <DialogButton onClick={() => setRetry(retry + 1)}>{labels.tryAgain}</DialogButton>
            }>{error}</DialogNotice>
          ) : !catalog || !target ? labels.loading : (
            <>
              <div hidden={tab !== 'trace'}>
                <div className="mb-3 grid gap-x-5 gap-y-1 rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel"
                  style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(min(100%, 290px), 1fr))' }}>
                  <TextInput type="search" labelHidden label={labels.search}
                      inputWidthClassName="min-w-0 w-full" placeholder={labels.search}
                      value={query} onChange={setQuery} />
                  <div className="space-y-1">
                    <Select label={labels.machine} selectClassName="min-w-0 flex-1"
                      value={target.id} disabled={!matches.length} onChange={(id) => {
                        setTarget(catalog.targets.find((item) => item.id === id));
                        setQuery('');
                      }}
                      options={(matches.includes(target) ? matches : [target, ...matches]).map((item) => ({
                        value: item.id, label: item.name,
                        secondary: item.preset_name && item.preset_name !== item.name ? item.preset_name : kinds[item.kind],
                        disabled: !!query && item === target && !matches.includes(target),
                      }))}
                    />
                    {!matches.length && <p role="status">{labels.noMatches}</p>}
                  </div>
                  <Select label={labels.fixture} selectClassName="min-w-0 flex-1"
                    value={fixture} onChange={setFixture}
                    options={[
                      ...catalog.fixtures.map(({ id, name }) => ({ value: id, label: name })),
                      { value: CURRENT, label: labels.current, disabled: !catalog.has_project },
                    ]}
                  />
                </div>
                <VirtualTracePanel key={JSON.stringify([target.id, fixture])}
                  target={target} fixture={fixture} active={tab === 'trace'} />
              </div>
              <div hidden={tab !== 'matrix'}>
                <ReleaseMatrix catalog={catalog} inspect={(next, id) => {
                  setQuery('');
                  setTarget(next);
                  setFixture(id);
                  setTab(TRACE);
                }} />
              </div>
            </>
          )}
        </div>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
