import { OriginGuide } from './FramePlacement';
import { localizeBackendMessage } from '../../i18n/errors';
import { jobCanResume } from '../../utils/machineCapabilities';
import { GrblPauseNotice } from './ControllerStatus';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { remoteHostService } from '../../services/remoteHostService';
import { remoteJobActive, useRemoteHostStore } from '../../stores/remoteHostStore';
import { notifyDepthPassStopped } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import { sessionJobOptions } from '../../types/jobOptions';
import type { StartFromMode, AnchorPoint } from '../../types/project';
import type { PortInfo } from '../../types/machine';
import { PreviewWindow } from '../dialogs/PreviewWindow';
import { ChevronRight, RefreshCw, Square } from '../../icons';
import { Button } from '../shared/Button';
import { dialogControlClassName } from '../shared/DialogPrimitives';
import { Select } from '../shared/Select';
import { TextInput } from '../shared/TextInput';
import { Toggle } from '../shared/Toggle';
import { CONNECTION_LABEL_KEYS } from './connectionLabels';
import { JOB_STATE_FILL_CLASSES, STATE_TONE_DOT_CLASS, STATE_TONE_TEXT_CLASS, stateTone } from './stateColors';

const START_FROM_MODES = ['absolute_coords', 'current_position', 'user_origin'] as const;
const JOB_ANCHORS = [
  'top_left',
  'top_center',
  'top_right',
  'center_left',
  'center',
  'center_right',
  'bottom_left',
  'bottom_center',
  'bottom_right',
] as const;

/** Host requests the panel's controls send. */
const HOST_PATH = {
  CONNECT: 'remote/connect',
  HOME: 'machine/home',
  UNLOCK: 'machine/unlock',
  ORIGIN: 'remote/origin',
  FRAME: 'remote/frame',
  START: 'remote/start',
  PAUSE: 'jobs/pause',
  RESUME: 'jobs/resume',
  RELEASE: 'remote/release',
} as const;

// Button cannot draw solid red: this is the one solid red control in the panel.
const STOP_BUTTON =
  'inline-flex min-h-bb-control w-full items-center justify-center gap-1.5 rounded-bb-control bg-bb-error px-2.5 py-1 text-label font-semibold text-bb-on-error transition-colors hover:bg-bb-error-hover disabled:cursor-not-allowed disabled:bg-bb-surface disabled:text-bb-text-disabled';
const SUMMARY =
  'flex cursor-pointer select-none list-none items-center gap-1.5 py-1 text-label font-medium text-bb-text-soft hover:text-bb-text [&::-webkit-details-marker]:hidden';
export function RemoteHostPanel() {
  const { t } = useTranslation();
  const state = useRemoteHostStore();
  const { snapshot, review, busy, online } = state;
  const project = useProjectStore((s) => s.project);
  const setOriginGuide = useProjectStore((s) => s.setOriginGuide);
  const setStartFrom = useProjectStore((s) => s.setStartFrom);
  const setJobOrigin = useProjectStore((s) => s.setJobOrigin);
  const setUserOrigin = useProjectStore((s) => s.setUserOrigin);
  const [showSettings, setShowSettings] = useState(false);
  const [address, setAddress] = useState(state.url);
  const [token, setToken] = useState('');
  const [profileId, setProfileId] = useState('');
  const [ports, setPorts] = useState<PortInfo[]>([]);
  const [port, setPort] = useState('');
  const [baud, setBaud] = useState(115200);
  const [motion, setMotion] = useState(false);
  const [laser, setLaser] = useState(false);
  const [advisories, setAdvisories] = useState(false);
  const [showPreview, setShowPreview] = useState(false);
  const active = remoteJobActive(snapshot);
  const owned = online && snapshot?.owned;
  const ready = owned && !busy && !active;
  const currentReview = review?.transfer_id === snapshot?.transfer_id ? review : null;
  const profileMatches = !profileId || profileId === snapshot?.active_profile_id;
  const canStart =
    ready &&
    profileMatches &&
    currentReview &&
    !snapshot?.consumed &&
    currentReview.preflight.outcome !== 'fail' &&
    motion &&
    laser &&
    ((currentReview.preflight.advisories?.length ?? 0) === 0 || advisories);

  useEffect(() => {
    if (state.url) setAddress(state.url);
  }, [state.url]);
  useEffect(() => {
    setMotion(false);
    setLaser(false);
    setAdvisories(false);
  }, [review?.transfer_id]);
  const refresh = async () => {
    const snapshot = await remoteHostService.status();
    useRemoteHostStore.setState({ snapshot, online: true, lastSeen: Date.now() });
  };
  const run = async (operation: { (): Promise<unknown> }) => {
    if (useRemoteHostStore.getState().busy) return;
    useRemoteHostStore.setState({ busy: true, error: null });
    try {
      await operation();
      await refresh();
    } catch (e) {
      useRemoteHostStore.setState({ error: String(e) });
    } finally {
      useRemoteHostStore.setState({ busy: false });
    }
  };
  const claim = async () => {
    await remoteHostService.request('remote/claim', {});
    await refresh();
    if (useRemoteHostStore.getState().snapshot?.transfer_id) {
      useRemoteHostStore.setState({ review: await remoteHostService.review() });
    }
  };
  const listPorts = async () => {
    const result = await remoteHostService.request<{ ports: PortInfo[] }>('machine/ports');
    setPorts(result.ports);
  };
  const action = (path: string, body: unknown = {}) =>
    run(() => remoteHostService.request(path, body));
  const receiptBody = {
    transfer_id: currentReview?.transfer_id,
    confirm_motion: motion,
    confirm_laser_on: laser,
    confirm_advisories: advisories,
  };
  const progress = snapshot?.progress;
  return (
    <div className="flex min-w-0 flex-col gap-3 text-label" data-testid="remote-host-panel">
      <p className="text-bb-text-muted">{t('remote_host.independent')}</p>
      {state.configured && (
        <div className="flex items-center justify-between gap-2">
          <span className="min-w-0 break-all font-medium">{state.url}</span>
          <Button onClick={() => setShowSettings((s) => !s)}>
            {t('remote_host.settings')}
          </Button>
        </div>
      )}
      {(!state.configured || showSettings) && (
        <>
          <TextInput
            stacked
            label={t('remote_host.address')}
            value={address}
            onChange={setAddress}
            placeholder={t('remote_host.address')}
            disabled={active || busy}
            autoComplete="off"
          />
          <TextInput
            stacked
            type="password"
            label={t('remote_host.token')}
            value={token}
            onChange={setToken}
            disabled={active || busy}
            autoComplete="off"
          />
          <div className="flex flex-wrap gap-1.5">
            <Button
              fill
              wrap
              disabled={active || busy || !address.trim() || token.length < 32}
              onClick={() =>
                void run(async () => {
                  const settings = await remoteHostService.configure(address, token);
                  setToken('');
                  setShowSettings(false);
                  useRemoteHostStore.setState({ ...settings, review: null, snapshot: null });
                  await claim();
                  await listPorts();
                })
              }
            >
              {t('remote_host.save')}
            </Button>
            {state.configured && (
              <Button
                fill
                wrap
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    await claim();
                    await listPorts();
                  })
                }
              >
                {t('remote_host.connect')}
              </Button>
            )}
          </div>
        </>
      )}
      {state.configured && !showSettings && (
        <Button wrap disabled={busy} onClick={() => void run(claim)}>
          {t('remote_host.connect')}
        </Button>
      )}
      {!state.configured && <p className="text-bb-text-muted">{t('remote_host.setup')}</p>}
      {state.configured && (
        <p role="status" className={online ? 'text-bb-text' : 'text-bb-warning-fg'}>
          {t(online ? 'remote_host.online' : 'remote_host.offline')}
        </p>
      )}
      {state.lastSeen && (
        <p className="text-bb-text-muted">
          {t('remote_host.last_seen', { time: new Date(state.lastSeen).toLocaleTimeString() })}
        </p>
      )}
      {state.connectionError && (
        <p role="alert" className="break-words text-bb-error-fg">
          {state.connectionError}
        </p>
      )}
      {state.error && (
        <p role="alert" className="break-words text-bb-error-fg">
          {state.error}
        </p>
      )}
      {online && !snapshot?.owned && (
        <p className="text-bb-warning-fg">{t('remote_host.owned_elsewhere')}</p>
      )}
      {online && snapshot?.machine && (() => {
        // The host machine's state, so an alarm on the host shows here as on the local panel.
        // Offline, the last snapshot is stale; the "Host state unknown" line covers that instead.
        const session = snapshot.machine.session_state;
        const tone = stateTone(session, null);
        return (
          <div className="flex min-h-[18px] flex-wrap items-center gap-x-2 gap-y-0.5" data-testid="remote-connection-state">
            <span aria-hidden="true" className={`h-2 w-2 shrink-0 rounded-full ${STATE_TONE_DOT_CLASS[tone]}`} />
            <span
              className={`font-medium ${tone === 'alarm' || tone === 'paused' ? STATE_TONE_TEXT_CLASS[tone] : 'text-bb-text'}`}
            >
              {CONNECTION_LABEL_KEYS[session] ? t(CONNECTION_LABEL_KEYS[session]) : session}
            </span>
          </div>
        );
      })()}
      <button type="button"
        className={STOP_BUTTON}
        disabled={!state.configured}
        onClick={() => {
          // Stop must remain available while another command is pending.
          // It clears the job's progress, so keep the pass a sliced job reached.
          const stoppedPass = progress && progress.state !== 'completed'
            ? progress.depth_pass : undefined;
          void remoteHostService
            .request('machine/emergency-stop', {})
            .then(() => {
              if (stoppedPass) notifyDepthPassStopped(stoppedPass);
            })
            .then(refresh)
            .catch((e) => useRemoteHostStore.setState({ error: String(e) }));
        }}
      >
        <Square size={14} weight="fill" aria-hidden />
        {t('remote_host.stop')}
      </button>
      {progress && (
        <div className="space-y-1">
          <p>
            {t('remote_host.progress', {
              state: t(`panels.machine.job_progress.state.${progress.state}`),
              acknowledged: progress.acknowledged_lines,
              total: progress.total_lines,
            })}
          </p>
          <div
            role="progressbar"
            aria-valuemin={0}
            aria-valuemax={progress.total_lines}
            aria-valuenow={progress.acknowledged_lines}
            className="h-[5px] overflow-hidden rounded-[3px] bg-bb-track shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
          >
            <div
              className={`h-full rounded-[3px] transition-[width] ${JOB_STATE_FILL_CLASSES[progress.state] ?? 'bg-bb-text-dim'}`}
              style={{
                width: `${Math.min(100, (100 * progress.acknowledged_lines) / Math.max(1, progress.total_lines))}%`,
              }}
            />
          </div>
          <GrblPauseNotice pause={progress.grbl_pause} />
          {progress.error_message && <p className="text-bb-error-fg">{localizeBackendMessage(progress.error_message)}</p>}
        </div>
      )}
      {snapshot && (
        <>
          <Toggle
            label={t('remote_host.motion_confirm')}
            checked={motion}
            disabled={busy || !online}
            onChange={setMotion}
          />
          <details
            className="group"
            open={snapshot.machine.session_state === 'disconnected' || snapshot.machine.session_state === 'alarm'}
          >
            <summary className={SUMMARY}>
              <ChevronRight
                size={12}
                aria-hidden
                className="shrink-0 text-bb-text-muted transition-transform motion-reduce:transition-none group-open:rotate-90"
              />
              {t('remote_host.laser_setup')}
            </summary>
            <div className="mt-2 flex flex-col gap-2">
              <Select
                label={t('remote_host.host_profile')}
                value={profileId || snapshot.active_profile_id || ''}
                disabled={!ready}
                onChange={(value) => {
                  setProfileId(value);
                  useRemoteHostStore.setState({ review: null });
                }}
                options={[
                  { value: '', label: t('remote_host.choose_profile') },
                  ...snapshot.profiles.map((p) => ({ value: p.id, label: p.name })),
                ]}
              />
              {snapshot.profiles.length === 0 && (
                <p className="text-bb-text-muted">{t('remote_host.no_profiles')}</p>
              )}
              <div className="flex flex-col">
                <Select
                  label={t('remote_host.port')}
                  value={port}
                  disabled={!ready}
                  onChange={setPort}
                  options={[
                    { value: '', label: t('remote_host.port') },
                    ...ports.map((p) => ({ value: p.port_name, label: p.port_name })),
                  ]}
                />
                <label className="flex min-h-8 items-center justify-between gap-3">
                  <span className="text-bb-text-muted">{t('remote_host.baud')}</span>
                  <input type="number"
                    className={`${dialogControlClassName} w-28`}
                    min="1"
                    max="4000000"
                    value={baud}
                    disabled={!ready}
                    onChange={(e) => setBaud(Number(e.target.value))}
                  />
                </label>
              </div>
              <div className="flex flex-wrap gap-1.5">
                <Button fill wrap icon={<RefreshCw size={14} aria-hidden />} disabled={!ready} onClick={() => void run(listPorts)}>
                  {t('remote_host.refresh_ports')}
                </Button>
                <Button
                  fill
                  wrap
                  disabled={!ready || !motion || !port || !Number.isInteger(baud) || baud <= 0}
                  onClick={() =>
                    void run(async () => {
                      await remoteHostService.request(HOST_PATH.CONNECT, {
                        port,
                        baud_rate: baud,
                        profile_id: profileId || snapshot.active_profile_id,
                        confirm_motion: motion,
                      });
                      useRemoteHostStore.setState({ review: null });
                    })
                  }
                >
                  {t('remote_host.connect_laser')}
                </Button>
                <Button
                  fill
                  wrap
                  disabled={!ready || !motion}
                  onClick={() => void action(HOST_PATH.HOME, { confirm_motion: motion })}
                >
                  {t('remote_host.home')}
                </Button>
                <Button
                  fill
                  wrap
                  disabled={!ready}
                  onClick={() => void action(HOST_PATH.UNLOCK)}
                >
                  {t('remote_host.unlock')}
                </Button>
              </div>
            </div>
          </details>
          {project && (
            <div className="flex flex-col">
              <Select
                label={t('panels.machine.laser.start_from_label')}
                value={project.start_from}
                disabled={busy}
                onChange={(value) => {
                  useRemoteHostStore.setState({ review: null });
                  void setStartFrom(value as StartFromMode);
                }}
                options={START_FROM_MODES.map((mode) => ({
                  value: mode,
                  label: t(`panels.machine.laser.start_from.${mode}`),
                }))}
              />
              <Select
                label={t('panels.machine.laser.job_origin')}
                value={project.job_origin}
                disabled={busy || project.start_from === 'absolute_coords'}
                onChange={(value) => {
                  useRemoteHostStore.setState({ review: null });
                  void setJobOrigin(value as AnchorPoint);
                }}
                options={JOB_ANCHORS.map((anchor) => ({
                  value: anchor,
                  label: t(`panels.machine.laser.anchor.${anchor}`),
                }))}
              />
            </div>
          )}
          {project?.origin_guide && (
            <OriginGuide project={project} selection={[]} disabled={busy || active}
              onChange={(id) => {
                  useRemoteHostStore.setState({ review: null });
                  void setOriginGuide(id);
                }} />
          )}
          {project?.start_from === 'user_origin' && (
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-bb-text-muted">
                {project.user_origin
                  ? t('panels.machine.laser.user_origin_saved', {
                      x: project.user_origin[0].toFixed(1),
                      y: project.user_origin[1].toFixed(1),
                    })
                  : t('panels.machine.laser.user_origin_not_set')}
              </span>
              <Button
                disabled={!ready}
                onClick={() =>
                  void run(async () => {
                    const result = await remoteHostService.request<{ position: [number, number] }>(
                      HOST_PATH.ORIGIN,
                      {},
                    );
                    await setUserOrigin(...result.position);
                    useRemoteHostStore.setState({ review: null });
                  })
                }
              >
                {t('panels.machine.laser.set_user_origin_here')}
              </Button>
            </div>
          )}
          <Button
            tone="tint"
            wrap
            disabled={!ready || !project || !(profileId || snapshot.active_profile_id)}
            onClick={() =>
              void run(async () => {
                useRemoteHostStore.setState({ review: null });
                const local = useProjectStore.getState();
                const result = await remoteHostService.prepare(
                  profileId || snapshot.active_profile_id!,
                  sessionJobOptions(useUiStore.getState().jobOptions, local.selectedObjectIds),
                );
                useRemoteHostStore.setState({ review: result });
              })
            }
          >
            {t('remote_host.prepare')}
          </Button>
          <p className="text-bb-text-muted">{t('remote_host.new_edits')}</p>
          {snapshot.project_name && (
            <p className="font-medium">
              {t('remote_host.uploaded', { name: snapshot.project_name })}
            </p>
          )}
          {snapshot.transfer_id && (
            <Button
              wrap
              disabled={!ready}
              onClick={() =>
                void run(async () =>
                  useRemoteHostStore.setState({ review: await remoteHostService.review() }),
                )
              }
            >
              {t('remote_host.review')}
            </Button>
          )}
          {currentReview && (
            <>
              <Button wrap onClick={() => setShowPreview(true)}>
                {t('remote_host.preview')}
              </Button>
              <p className="text-bb-text-muted">{t('remote_host.prepared')}</p>
              <ul className="space-y-1" aria-label={t('remote_host.prepared')}>
                {currentReview.preflight.checks.map((c, i) => (
                  <li className={c.passed ? 'text-bb-text-muted' : 'text-bb-error-fg'} key={i}>
                    {c.description}: {c.message}
                  </li>
                ))}
                {(currentReview.preflight.advisories ?? []).map((a, i) => (
                  <li className="text-bb-warning-fg" key={`advisory-${i}`}>
                    {a.message}
                  </li>
                ))}
              </ul>
            </>
          )}
          <Toggle
            label={t('remote_host.laser_confirm')}
            checked={laser}
            disabled={busy || !online}
            onChange={setLaser}
          />
          {!!currentReview?.preflight.advisories?.length && (
            <Toggle
              label={t('remote_host.advisory_confirm')}
              checked={advisories}
              onChange={setAdvisories}
            />
          )}
          <div className="grid grid-cols-2 gap-1.5">
            <Button
              wrap
              className="w-full"
              disabled={!ready || !profileMatches || !currentReview || snapshot.consumed || !motion}
              onClick={() => void action(HOST_PATH.FRAME, receiptBody)}
            >
              {t('remote_host.frame')}
            </Button>
            <Button
              tone="primary"
              wrap
              className="w-full"
              disabled={!canStart}
              onClick={() => {
                // Treat even a lost Start response as consumed until the host says otherwise.
                useRemoteHostStore.setState({ snapshot: { ...snapshot, consumed: true } });
                void action(HOST_PATH.START, receiptBody);
              }}
            >
              {t('remote_host.start')}
            </Button>
            <Button
              wrap
              className="w-full"
              disabled={!owned || busy || progress?.state !== 'running'}
              onClick={() => void action(HOST_PATH.PAUSE)}
            >
              {t('remote_host.pause')}
            </Button>
            <Button
              tone="caution"
              wrap
              className="w-full"
              disabled={!owned || busy || !motion || !laser || !jobCanResume(progress)}
              onClick={() => void action(HOST_PATH.RESUME, { confirm_motion: motion, confirm_laser_on: laser })}
            >
              {t('remote_host.resume')}
            </Button>
          </div>
          {owned && (
            <Button
              wrap
              disabled={!ready}
              onClick={() => void action(HOST_PATH.RELEASE)}
            >
              {t('remote_host.release')}
            </Button>
          )}
        </>
      )}
      {busy && <p role="status">{t('remote_host.working')}</p>}
      {showPreview && currentReview && (
        <PreviewWindow
          title={t('remote_host.preview_title', { host: state.url })}
          data={currentReview.preview}
          layers={currentReview.layers}
          workspace={currentReview.workspace}
          previewState="current"
          onClose={() => setShowPreview(false)}
        />
      )}
    </div>
  );
}
