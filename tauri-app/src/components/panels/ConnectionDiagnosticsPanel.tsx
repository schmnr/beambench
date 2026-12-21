import { isUserCancel } from '../../utils/userCancel';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Send, Save, RefreshCw } from '../../icons';
import { feedbackService } from '../../services/feedbackService';
import type { ConnectionDiagnosticsSnapshot } from '../../types/feedback';
import { openFeedbackReport } from '../../feedbackEvents';
import { useNotificationStore } from '../../stores/notificationStore';
import i18n from '../../i18n';
import { wrapBackendError } from '../../i18n/errors';
import { usePanelHost } from '../../panels';
import { FirstUsePanel } from '../machine/FirstUsePanel';
import { BslDeveloperTools } from '../machine/BslBoardPanel';
import { Section } from '../shared/Panel';
import { Button } from '../shared/Button';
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

  const sendDiagnostics = () => {
    openFeedbackReport({
      kind: 'connectivity',
      title: i18n.t('feedback.connection_problem_title'),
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
            ) : issue.message}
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
