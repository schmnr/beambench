import { invoke } from '@tauri-apps/api/core';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { isUserCancel } from '../../utils/userCancel';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Send, Save, RefreshCw, Play, Square, FolderOpen } from '../../icons';
import { feedbackService } from '../../services/feedbackService';
import type {
  ConnectionDiagnosticsSnapshot,
  ProtocolCaptureConfig,
  ProtocolCaptureResult,
  ProtocolCaptureStatus,
} from '../../types/feedback';
import { openFeedbackReport } from '../../feedbackEvents';
import { useNotificationStore } from '../../stores/notificationStore';
import i18n from '../../i18n';
import { wrapBackendError } from '../../i18n/errors';
import { usePanelHost } from '../../panels';
import { FirstUsePanel } from '../machine/FirstUsePanel';
import { BslDeveloperTools } from '../machine/BslBoardPanel';
import { Section } from '../shared/Panel';
import { Button } from '../shared/Button';
import { TextInput } from '../shared/TextInput';
import { Tooltip } from '../shared/Tooltip';
import { DialogNotice, DIALOG_TONE } from '../shared/DialogPrimitives';

// Shell syntax is fixed; the surrounding instructions are localized.
const BRLTTY_COMMANDS = {
  log: "sudo journalctl -k -b --no-pager | grep -Ei 'brltty|ch341|ftdi_sio|ttyUSB|usbfs'",
  stop: 'sudo systemctl stop brltty.service',
  restore: 'sudo systemctl start brltty.service',
};

function formatState(state: string): string {
  return state.replace(/_/g, ' ');
}

function TrafficBlock({ heading, hex, ascii }: { heading: string; hex: string; ascii: string }) {
  const { t } = useTranslation();
  return (
    <Section title={heading}>
      <div className="break-all font-mono text-hint text-bb-text">{hex || t('panels.diagnostics.none_captured')}</div>
      <div className="break-all font-mono text-hint text-bb-text-dim">{ascii || ''}</div>
    </Section>
  );
}

function parseHostPortInput(raw: string): { host: string; port: number } | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  let host: string;
  let portStr: string;
  if (trimmed.startsWith('[')) {
    const closeIdx = trimmed.indexOf(']:');
    if (closeIdx <= 1) return null;
    host = trimmed.slice(1, closeIdx).trim();
    portStr = trimmed.slice(closeIdx + 2).trim();
  } else {
    const colonIdx = trimmed.lastIndexOf(':');
    if (colonIdx <= 0) return null;
    host = trimmed.slice(0, colonIdx).trim();
    portStr = trimmed.slice(colonIdx + 1).trim();
  }
  const port = Number(portStr);
  if (!host || !Number.isInteger(port) || port < 1 || port > 65535) return null;
  return { host, port };
}

type CaptureModeChoice = 'tcp' | 'udp' | 'serial';
const CAPTURE_MODES: readonly CaptureModeChoice[] = ['tcp', 'udp', 'serial'];
const DEFAULT_SERIAL_PLACEHOLDER = '/dev/ttyUSB0';

function ProtocolCaptureSection({ detectedPorts }: { detectedPorts: string[] }) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const [modeChoice, setModeChoice] = useState<CaptureModeChoice>('tcp');
  const [target, setTarget] = useState('');
  const [serialPort, setSerialPort] = useState('');
  const [baudRate, setBaudRate] = useState('115200');
  const [listenPort, setListenPort] = useState('');
  const [status, setStatus] = useState<ProtocolCaptureStatus | null>(null);
  const [lastResult, setLastResult] = useState<ProtocolCaptureResult | null>(null);
  const [busy, setBusy] = useState(false);

  const isActive = Boolean(status?.active);

  useEffect(() => {
    if (!expanded) return;
    let cancelled = false;
    const syncOnce = async () => {
      try {
        if (!feedbackService.getProtocolCaptureStatus) return;
        const next = await feedbackService.getProtocolCaptureStatus();
        if (!cancelled) setStatus(next);
      } catch {
        // Ignore transient status fetch failures.
      }
    };
    void syncOnce();
    return () => {
      cancelled = true;
    };
  }, [expanded]);

  useEffect(() => {
    if (!isActive) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      if (!feedbackService.getProtocolCaptureStatus) return;
      void feedbackService.getProtocolCaptureStatus()
        .then((next) => { if (!cancelled) setStatus(next); })
        .catch(() => {});
    }, 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [isActive]);

  const effectiveSerialPort = serialPort || detectedPorts[0] || '';

  const startCapture = async () => {
    const parsedListenPort = listenPort.trim() ? Number(listenPort.trim()) : null;
    if (
      parsedListenPort !== null
      && (!Number.isInteger(parsedListenPort) || parsedListenPort < 1 || parsedListenPort > 65535)
    ) {
      useNotificationStore.getState().push(t('panels.diagnostics.capture.invalid_target'), 'warning');
      return;
    }

    let config: ProtocolCaptureConfig;
    if (modeChoice === 'serial') {
      const port = effectiveSerialPort.trim();
      const baud = Number(baudRate.trim());
      if (!port || !Number.isInteger(baud) || baud <= 0) {
        useNotificationStore.getState().push(t('panels.diagnostics.capture.invalid_serial'), 'warning');
        return;
      }
      config = {
        mode: {
          kind: 'serial_bridge',
          port,
          baud_rate: baud,
          listen_port: parsedListenPort,
        },
      };
    } else {
      const parsed = parseHostPortInput(target);
      if (!parsed) {
        useNotificationStore.getState().push(t('panels.diagnostics.capture.invalid_target'), 'warning');
        return;
      }
      config = {
        mode: {
          kind: modeChoice === 'tcp' ? 'tcp_proxy' : 'udp_proxy',
          target_host: parsed.host,
          target_port: parsed.port,
          listen_port: parsedListenPort,
        },
      };
    }

    setBusy(true);
    try {
      const next = await feedbackService.startProtocolCapture(config);
      setStatus(next);
      setLastResult(null);
    } catch (error) {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
    } finally {
      setBusy(false);
    }
  };

  const stopCapture = async () => {
    setBusy(true);
    try {
      const result = await feedbackService.stopProtocolCapture();
      setLastResult(result);
      setStatus((prev) => (prev ? { ...prev, active: false } : null));
    } catch (error) {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
    } finally {
      setBusy(false);
    }
  };

  const revealBundle = async () => {
    if (!lastResult) return;
    try {
      await feedbackService.revealReport(lastResult.output_path);
    } catch (error) {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
    }
  };

  return (
    <Section
      title={t('panels.diagnostics.capture.title')}
      expanded={expanded}
      onToggleExpanded={() => setExpanded((prev) => !prev)}
      testId="protocol-capture-section"
    >
      <div className="space-y-2 text-hint">
        <p className="text-bb-text-dim leading-snug">{t('panels.diagnostics.capture.privacy_note')}</p>

        <div className="flex items-center gap-1.5">
          <span className="text-bb-text-muted">{t('panels.diagnostics.capture.mode')}</span>
          <div className="ml-auto inline-flex gap-1" role="group" aria-label={t('panels.diagnostics.capture.mode')}>
            {CAPTURE_MODES.map((choice) => (
              <Button
                key={choice}
                tone={modeChoice === choice ? 'tint' : 'default'}
                disabled={isActive}
                onClick={() => setModeChoice(choice)}
              >
                {t(`panels.diagnostics.capture.mode_${choice}`)}
              </Button>
            ))}
          </div>
        </div>

        {modeChoice === 'serial' ? (
          <div className="grid grid-cols-2 gap-1.5">
            <TextInput
              stacked
              label={t('panels.diagnostics.capture.serial_port_label')}
              value={effectiveSerialPort}
              disabled={isActive}
              onChange={setSerialPort}
              placeholder={detectedPorts[0] ?? DEFAULT_SERIAL_PLACEHOLDER}
              autoComplete="off"
            />
            <TextInput
              stacked
              label={t('panels.diagnostics.capture.baud_label')}
              value={baudRate}
              disabled={isActive}
              onChange={setBaudRate}
              autoComplete="off"
            />
          </div>
        ) : (
          <TextInput
            stacked
            label={t('panels.diagnostics.capture.target_label')}
            value={target}
            disabled={isActive}
            onChange={setTarget}
            placeholder="192.168.1.50:8080"
            autoComplete="off"
          />
        )}

        <TextInput
          stacked
          label={t('panels.diagnostics.capture.listen_port_label')}
          value={listenPort}
          disabled={isActive}
          onChange={setListenPort}
          placeholder={t('panels.diagnostics.capture.listen_port_placeholder')}
          autoComplete="off"
        />

        {isActive && status && (
          <div className="space-y-1 rounded-bb-control border border-bb-border bg-bb-surface px-2 py-1.5 font-mono">
            {status.listen_addr && (
              <div className="text-bb-text">
                {t('panels.diagnostics.capture.listening_on', { addr: status.listen_addr })}
              </div>
            )}
            <div className="text-bb-text-dim">
              {t('panels.diagnostics.capture.stats', {
                connections: status.connections,
                frames: status.frames_captured,
                bytes: status.bytes_captured,
                redacted: status.redacted_items_count,
              })}
            </div>
          </div>
        )}

        {!isActive ? (
          <Button fill icon={<Play size={13} />} busy={busy} onClick={() => { void startCapture(); }}>
            {t('panels.diagnostics.capture.start')}
          </Button>
        ) : (
          <Button fill tone="danger" icon={<Square size={13} />} busy={busy} onClick={() => { void stopCapture(); }}>
            {t('panels.diagnostics.capture.stop')}
          </Button>
        )}

        {lastResult && (
          <div className="space-y-1 rounded-bb-control border border-bb-border bg-bb-surface px-2 py-1.5">
            <div className="text-bb-text-muted">{t('panels.diagnostics.capture.saved_bundle')}</div>
            <div className="break-all font-mono text-bb-text">{lastResult.output_path}</div>
            <div className="font-mono text-bb-text-dim">
              {t('panels.diagnostics.capture.stats', {
                connections: lastResult.connections,
                frames: lastResult.frames_captured,
                bytes: lastResult.bytes_captured,
                redacted: lastResult.redacted_items_count,
              })}
            </div>
            <Button tone="quiet" icon={<FolderOpen size={13} />} onClick={() => { void revealBundle(); }}>
              {t('panels.diagnostics.capture.reveal_bundle')}
            </Button>
          </div>
        )}
      </div>
    </Section>
  );
}

export function ConnectionDiagnosticsPanel() {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const [snapshot, setSnapshot] = useState<ConnectionDiagnosticsSnapshot | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let cancelled = false;
    let timer: number | null = null;

    const refresh = async () => {
      try {
        const next = await feedbackService.getConnectionDiagnostics();
        if (!cancelled) {
          setSnapshot(next);
          setLoading(false);
        }
      } catch (error) {
        if (!cancelled) {
          setLoading(false);
          useNotificationStore.getState().push(i18n.t('notifications.diagnostics_unavailable', { detail: String(error) }), 'warning');
        }
      }
    };

    void refresh();
    timer = window.setInterval(() => { void refresh(); }, 1000);

    return () => {
      cancelled = true;
      if (timer !== null) window.clearInterval(timer);
    };
  }, []);

  const saveDiagnostics = async () => {
    try {
      const saved = await feedbackService.saveReport({
        kind: 'connectivity',
        description: null,
        notes: null,
        title: i18n.t('feedback.connection_diagnostics_title'),
        reply_to_email: null,
        include_project_file: false,
        source_context: { source: 'diagnostics_panel', correlation_ts: new Date().toISOString() },
      });
      useNotificationStore.getState().push(i18n.t('notifications.diagnostics_saved', { path: saved.path }), 'success');
    } catch (error) {
      if (!isUserCancel(error)) {
        useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
      }
    }
  };

  const remote = useRemoteHostStore(s => s.enabled);
  const [requestingOff, setRequestingOff] = useState(false);
  async function requestOutputOff() {
    if (requestingOff || useRemoteHostStore.getState().enabled) return;
    setRequestingOff(true);
    try {
      await invoke('request_output_off');
      useNotificationStore.getState().push(t('panels.diagnostics.off_requested'), 'info');
    } catch (error) {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'warning');
    } finally {
      setRequestingOff(false);
    }
  }

  const sendDiagnostics = () => {
    openFeedbackReport({
      kind: 'connectivity',
      title: snapshot?.machine.connected ? i18n.t('feedback.connection_diagnostics_title') : i18n.t('feedback.connection_problem_title'),
      notes: '',
      sourceContext: { source: 'diagnostics_panel', correlation_ts: new Date().toISOString() },
    });
  };

  return (
    <div className={orientation === 'wide'
      ? 'bb-bottom-diagnostics text-label text-bb-text'
      : 'flex h-full min-h-0 flex-col overflow-y-auto text-label text-bb-text'}>
      <section data-diagnostics-region="summary">
        <div className="flex items-center justify-between gap-2 px-3.5 pt-2.5">
          <div className="min-w-0">
            <div className="text-title">{t('panels.registry.connection_diagnostics')}</div>
            <div className="text-hint text-bb-text-dim">
              {snapshot ? new Date(snapshot.captured_at).toLocaleTimeString() : loading ? t('common.loading') : t('panels.diagnostics.no_snapshot')}
            </div>
          </div>
          <Tooltip label={t('panels.diagnostics.refresh')}>
            <Button
              tone="quiet"
              icon={<RefreshCw size={14} />}
              onClick={() => { void feedbackService.getConnectionDiagnostics().then(setSnapshot); }}
              aria-label={t('panels.diagnostics.refresh_aria')}
            />
          </Tooltip>
        </div>

        <Section title={t('panels.diagnostics.state')}>
          <div className="text-readout capitalize">{formatState(snapshot?.machine.session_state ?? t('common.unknown'))}</div>
          <div className="text-hint text-bb-text-dim">
            {snapshot?.machine.handshake_message ?? t('panels.diagnostics.no_connection_attempt')}
          </div>
          {snapshot?.machine.firmware_version && (
            <div className="font-mono text-hint">{snapshot.machine.firmware_version}</div>
          )}
        </Section>
      </section>

      <section className="space-y-2 px-3.5 py-[9px]" data-diagnostics-region="ports">
        <div className="min-h-0 overflow-auto rounded-bb-control border border-bb-border">
          <table className="w-full text-left text-hint">
            <thead className="sticky top-0 bg-bb-panel text-bb-text-dim">
              <tr>
                <th className="px-2 py-1 font-medium">{t('panels.diagnostics.port')}</th>
                <th className="px-2 py-1 font-medium">{t('panels.diagnostics.vid')}</th>
                <th className="px-2 py-1 font-medium">{t('panels.diagnostics.pid')}</th>
                <th className="px-2 py-1 font-medium">{t('panels.diagnostics.state')}</th>
              </tr>
            </thead>
            <tbody>
              {(snapshot?.ports_detected ?? []).map((port) => (
                <tr key={port.name} className="border-t border-bb-border">
                  <td className="px-2 py-1 font-mono">{port.name}</td>
                  <td className="px-2 py-1 font-mono">{port.vendor_id ?? '-'}</td>
                  <td className="px-2 py-1 font-mono">{port.product_id ?? '-'}</td>
                  <td className="px-2 py-1">{port.in_use_by_beambench ? t('panels.diagnostics.in_use') : t('panels.diagnostics.available')}</td>
                </tr>
              ))}
              {snapshot && snapshot.ports_detected.length === 0 && (
                <tr>
                  <td className="px-2 py-2 text-bb-text-dim" colSpan={4}>{t('panels.diagnostics.no_ports')}</td>
                </tr>
              )}
            </tbody>
          </table>
        </div>

        {snapshot?.known_issues.map((issue) => (
          <DialogNotice key={issue.code} tone={DIALOG_TONE.warning}>
            {issue.code === 'linux_brltty_possible_conflict' ? (
              <div className="space-y-2 break-words leading-relaxed">
                <p>{t('panels.diagnostics.brltty_message')}</p>
                <details>
                  <summary className="cursor-pointer rounded-bb-control font-medium">
                    {t('panels.diagnostics.brltty_help')}
                  </summary>
                  <div className="mt-2 space-y-2">
                    {snapshot.system?.os_version && <p>{snapshot.system.os_version}</p>}
                    {snapshot.system?.brltty_version && <p>BRLTTY {snapshot.system.brltty_version}</p>}
                    <p>{t('panels.diagnostics.brltty_check')}</p>
                    <code className="block select-text break-words">{BRLTTY_COMMANDS.log}</code>
                    <p>{t('panels.diagnostics.brltty_stop')}</p>
                    <code className="block select-text break-words">{BRLTTY_COMMANDS.stop}</code>
                    <p>{t('panels.diagnostics.brltty_restore')}</p>
                    <code className="block select-text break-words">{BRLTTY_COMMANDS.restore}</code>
                    <p>{t('panels.diagnostics.brltty_persistence')}</p>
                  </div>
                </details>
              </div>
            ) : issue.code === 'controller_output_unconfirmed' ? <>
              <p>{t('errors.controller_output_unconfirmed')}</p>
              {!remote && snapshot.machine.session_state === 'connected' && snapshot.machine.run_state === 'idle' &&
                <Button disabled={requestingOff} onClick={() => void requestOutputOff()}>{t('panels.diagnostics.request_off')}</Button>}
            </> : issue.message}
          </DialogNotice>
        ))}
      </section>

      <section data-diagnostics-region="traffic">
        <div className="px-2.5 py-2 empty:hidden"><FirstUsePanel diagnostics /></div>
        {import.meta.env.DEV && <BslDeveloperTools />}
        {snapshot && snapshot.connection_events.length > 0 && (
          <Section title={t('panels.diagnostics.connection_events')}>
            <div className="max-h-24 space-y-1 overflow-auto font-mono text-hint text-bb-text-dim">
              {snapshot.connection_events.slice(-6).map((event) => (
                <div key={`${event.ts}-${event.stage}-${event.message ?? event.error ?? ''}`}>
                  {new Date(event.ts).toLocaleTimeString()} {event.stage}
                  {event.port_name ? ` ${event.port_name}` : ''}
                  {event.baud_rate ? ` @ ${event.baud_rate}` : ''}
                  {event.error ? ` - ${event.error}` : event.message ? ` - ${event.message}` : ''}
                </div>
              ))}
            </div>
          </Section>
        )}
        <TrafficBlock heading={t('panels.diagnostics.tx')} hex={snapshot?.recent_serial.tx_hex ?? ''} ascii={snapshot?.recent_serial.tx_ascii ?? ''} />
        <TrafficBlock heading={t('panels.diagnostics.rx')} hex={snapshot?.recent_serial.rx_hex ?? ''} ascii={snapshot?.recent_serial.rx_ascii ?? ''} />
        <ProtocolCaptureSection detectedPorts={(snapshot?.ports_detected ?? []).map((p) => p.name)} />
      </section>

      <div
        className={orientation === 'wide'
          ? 'flex flex-col gap-2 px-3.5 py-[9px]'
          : 'mt-auto flex gap-2 px-3.5 pb-3 pt-1'}
        data-diagnostics-region="actions"
      >
        <Button fill icon={<Save size={14} />} onClick={() => { void saveDiagnostics(); }}>
          {t('panels.diagnostics.save')}
        </Button>
        <Button fill tone="primary" icon={<Send size={14} />} onClick={sendDiagnostics}>
          {t('panels.diagnostics.send')}
        </Button>
      </div>
    </div>
  );
}
