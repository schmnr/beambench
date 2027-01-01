import { simulateArtisanJob } from '../../../services/artisanSimulation';
import { OnboardingPresetSearch } from './ScanStep';
import type { SetupHandler } from '../../machine/PresetMatches';
import { canProbeSerial, matchesLaserPort, type ResumeMatch } from '../../../services/onboardingNews';
import { simulationController } from '../../../services/onboardingSimulation';
import { canDraft } from './DraftStep';
import { useId, useState } from 'react';
import { Select } from '../../shared/Select';
import { useTranslation } from 'react-i18next';
import { Button } from '../../shared/Button';
import { DIALOG_TONE, DialogNotice } from '../../shared/DialogPrimitives';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { USB_ACCESS_REFUSED } from '../../../i18n/errors';
import { allowUsbAccess } from '../../../services/usbAccess';
import { discoveredSerialPortName } from '../../../utils/serialPorts';
import {
  controllerSetup,
  cameraDeviceItemKey,
  networkInterfaceItemKey,
  serialPortItemKey,
  usbDeviceItemKey,
  type HardwareDiff,
  type RememberedLaser,
} from '../../../types/onboarding';

interface FoundStepProps {
  resumeLaser?: RememberedLaser;
  match?: ResumeMatch;
  onSetupKnownController?: () => void;
  setup?: SetupHandler;
}

interface DisplayDiffItem {
  key: string;
  label: string;
  detail: string;
}

function formatHexId(value: number): string {
  return value.toString(16).padStart(4, '0');
}

function collectDisplayItems(
  diff: HardwareDiff,
  t: (key: string) => string,
): DisplayDiffItem[] {
  const items: DisplayDiffItem[] = [];
  for (const dev of diff.usb_devices) {
    const name =
      [dev.manufacturer, dev.product].filter(Boolean).join(' ') ||
      t('dialog.onboarding.device_usb_fallback');
    items.push({
      key: usbDeviceItemKey(dev),
      label: name,
      detail: `${formatHexId(dev.vendor_id)}:${formatHexId(dev.product_id)}`,
    });
  }
  for (const port of diff.serial_ports) {
    const label = port.description || port.manufacturer || t('dialog.onboarding.device_serial_fallback');
    items.push({
      key: serialPortItemKey(port),
      label,
      detail: port.port_name,
    });
  }
  const cameraOccurrences = new Map<string, number>();
  for (const cam of diff.cameras) {
    const mapKey = `${cam.backend_kind}:${cam.display_name}`;
    const occurrence = cameraOccurrences.get(mapKey) ?? 0;
    cameraOccurrences.set(mapKey, occurrence + 1);
    items.push({
      key: cameraDeviceItemKey(cam, occurrence),
      label: cam.display_name || t('dialog.onboarding.device_camera_fallback'),
      detail: t('dialog.onboarding.device_camera_kind'),
    });
  }
  for (const iface of diff.network_interfaces) {
    items.push({
      key: networkInterfaceItemKey(iface),
      label: iface.name,
      detail: t('dialog.onboarding.device_network_kind'),
    });
  }
  return items;
}

export function FoundStep({ resumeLaser, match, onSetupKnownController, setup }: FoundStepProps) {
  const { t } = useTranslation();
  const advanced = useOnboardingStore((s) => s.advancedCapture);
  const rawDiff = useOnboardingStore((s) => s.rawDiff);
  const triage = useOnboardingStore((s) => s.triage);
  const excludedItemKeys = useOnboardingStore((s) => s.excludedItemKeys);
  const scanFailed = useOnboardingStore(s => s.scanOutcome === 'scan_failed');
  const manual = useOnboardingStore((s) => s.manualReport);
  const busy = useOnboardingStore((s) => s.busy);
  const probing = useOnboardingStore((s) => s.probing);
  const reset = useOnboardingStore((s) => s.reset);
  const captureAttached = useOnboardingStore((s) => s.captureAttached);
  const toggleItemIncluded = useOnboardingStore((s) => s.toggleItemIncluded);
  const runSafeProbe = useOnboardingStore((s) => s.runSafeProbe);
  const goToStep = useOnboardingStore((s) => s.goToStep);

  const probedPort = useOnboardingStore((s) => s.probedPort);
  const [selectedPort, setSelectedPort] = useState(probedPort ?? '');
  const [artisanPort, setArtisanPort] = useState('');
  const readArtisan = useOnboardingStore(s => s.readArtisan);
  const probeHint = useId();
  if (!triage) return null;

  const target = controllerSetup(triage, probedPort);
  const draft = canDraft(target, triage.parsed_grbl_settings);
  const items = rawDiff ? collectDisplayItems(rawDiff, t) : [];
  const ports = resumeLaser && match === 'pending'
    ? triage.diff.serial_ports.filter((port) => matchesLaserPort(resumeLaser, port))
    : triage.diff.serial_ports;
  // macOS can list two paths for one port. Prefer the callout path, but
  // keep both selectable. Matching USB IDs alone cannot identify a laser.
  const suggestedPort = discoveredSerialPortName(ports);
  const portName = ports.find(port => port.port_name === selectedPort)?.port_name
    ?? suggestedPort;
  const usb = ports.find(p => p.port_name === portName && p.vid != null && p.pid != null);
  const artisanSelected = !!usb && artisanPort === portName;
  const unavailable = triage.summary_code === 'onboarding.triage.serial_unavailable';
  const refusedByLinux = triage.probe_transcript.some((step) =>
    step.outcome === 'open_failed' && step.reply_printable.includes(USB_ACCESS_REFUSED));
  const probe = canProbeSerial(triage) && match !== 'mismatch';

  return (
    <div className="space-y-4" data-testid="onboarding-found-step">
      {items.length > 0 && (
        <div className="space-y-2">
          <p className="text-hint text-bb-text-muted">
            {t('dialog.onboarding.found_list_hint')}
          </p>
          <div className="divide-y divide-bb-border border-y border-bb-border">
            {items.map((item) => {
              const checked = !excludedItemKeys.includes(item.key);
              return (
                <label
                  key={item.key}
                  className="flex cursor-pointer items-center gap-2.5 py-2.5 text-label text-bb-text"
                >
                  <input type="checkbox"
                    checked={checked}
                    disabled={probing || busy}
                    onChange={() => {
                      setArtisanPort('');
                      setSelectedPort('');
                      void toggleItemIncluded(item.key);
                    }}
                    data-testid={`onboarding-diff-checkbox-${item.key}`}
                  />
                  <span className="min-w-0 flex-1 truncate font-medium">{item.label}</span>
                  <span className="font-mono text-hint text-bb-text-muted">{item.detail}</span>
                </label>
              );
            })}
          </div>
        </div>
      )}

      {match !== 'mismatch' && ((target.kind === 'serial' && simulationController(target.driver)) ||
        (match === 'matched' && triage.tier !== 'known_protocol')) && (
        <label className="flex items-center gap-2 text-label">
          <input type="checkbox" checked={advanced} disabled={busy}
            onChange={ev => useOnboardingStore.setState({advancedCapture:ev.target.checked})} />
          {t('dialog.onboarding.evidence.advancedCapture')}
        </label>
      )}

      {triage.driver_warning_code && (
        <DialogNotice tone={DIALOG_TONE.warning} role="alert">
          {t(`dialog.onboarding.warnings.${triage.driver_warning_code.replace(/^onboarding\.driver\./, '')}`, {
            defaultValue: t('dialog.onboarding.warnings.generic_driver'),
          })}
        </DialogNotice>
      )}

      {triage.tier === 'no_device_detected' && (
        <div className="space-y-3">
          <p className="text-label text-bb-text">
            {t(items.length ? 'dialog.onboarding.none_selected' : 'dialog.onboarding.found_nothing')}
          </p>
          {setup && !resumeLaser && !advanced && !items.length && (
            <OnboardingPresetSearch setup={setup} />
          )}
          <div className="flex flex-wrap gap-2">
            <Button
              tone={triage.diff.empty_scan ? 'default' : 'primary'}
              busy={busy}
              onClick={() => void captureAttached()}
              data-testid="onboarding-rescan-btn"
            >
              {t('dialog.onboarding.scan_again_button')}
            </Button>
            <Button tone={triage.diff.empty_scan ? 'primary' : 'default'} disabled={busy || probing}
              onClick={() => useOnboardingStore.getState().restartScan()}
              data-testid="onboarding-restart-usb">
              {t('dialog.onboarding.restart_usb')}
            </Button>
            {!resumeLaser && <Button disabled={busy} onClick={manual}>{t(scanFailed || !items.length
              ? 'dialog.onboarding.report_scan' : 'dialog.onboarding.evidence.manual')}</Button>}
          </div>
        </div>
      )}

      {match === 'mismatch' && (
        <Button disabled={busy} onClick={reset} data-testid="onboarding-rescan-btn">
          {t('dialog.onboarding.scan_again_button')}
        </Button>
      )}

      {triage.tier === 'known_protocol' && (!resumeLaser || match === 'matched') && (
        <div className="space-y-3">
          <p className="text-label text-bb-text">
            {t('dialog.onboarding.found_known')}
          </p>
          {target.kind === 'serial' && !draft && (
            <p className="text-hint text-bb-warning-fg">{t('dialog.onboarding.missing_power')}</p>
          )}
          <div className="flex flex-wrap gap-2">
            {draft && (
              <Button tone="primary" disabled={busy} onClick={() => goToStep('draft')} data-testid="onboarding-draft-btn">
                {t('dialog.onboarding.draft')}
              </Button>
            )}
            {onSetupKnownController && (
              <Button
                tone={draft ? 'default' : 'primary'}
                disabled={busy}
                onClick={onSetupKnownController}
                data-testid="onboarding-setup-known-btn"
              >
                {t('dialog.onboarding.setup_button')}
              </Button>
            )}
            {advanced && target.kind === 'serial' && simulationController(target.driver) && (
              <Button disabled={busy} onClick={() => goToStep('simulate')} data-testid="onboarding-simulate-btn">
                {t('dialog.onboarding.simulate')}
              </Button>
            )}
            {!resumeLaser && (
              <Button
                tone="default"
                disabled={busy}
                onClick={() => goToStep('dossier')}
                data-testid="onboarding-send-details-anyway-btn"
              >
                {t('dialog.onboarding.continue_to_dossier')}
              </Button>
            )}
          </div>
        </div>
      )}

      {probe && (
        <div className="space-y-3">
          {unavailable && probedPort && (
            <p role="alert" className="text-label text-bb-error-fg">
              {refusedByLinux
                ? t('errors.usb_access_refused')
                : t('errors.serial_port_unavailable', { port: probedPort })}
            </p>
          )}
          {unavailable && probedPort && refusedByLinux && (
            <Button tone="default" onClick={() => { void allowUsbAccess(); }}>
              {t('errors.usb_access_allow')}
            </Button>
          )}
          {usb && (
            <label className="flex items-center gap-2 text-label">
              <input type="checkbox" disabled={busy} checked={artisanSelected}
                onChange={event => {
                  setArtisanPort(event.target.checked ? usb.port_name : '');
                  useOnboardingStore.setState({ artisan: null });
                }} />
              {t('dialog.onboarding.artisan_only')} ({usb.port_name})
            </label>
          )}
          {artisanSelected && <ArtisanReading port={artisanPort} />}
          <p id={probeHint} className="text-label text-bb-text">
            {t(artisanSelected ? 'dialog.onboarding.artisan_limit' : portName ? 'dialog.onboarding.found_serial_probe_prompt' : 'dialog.onboarding.choose_laser_port')}
          </p>
          <div className="flex flex-wrap items-center gap-2">
            {(ports.length > 1 || !suggestedPort) && (
              <Select
                label={t('dialog.device_settings.select_port')}
                testId="onboarding-port"
                describedBy={probeHint}
                hideLabel
                disabled={busy}
                value={portName ?? ''}
                onChange={value => { setArtisanPort(''); setSelectedPort(value); useOnboardingStore.setState({ artisan: null }); }}
                options={[
                  { value: '', label: t('dialog.device_settings.select_port'), disabled: true },
                  ...ports.map(({ port_name }) => ({ value: port_name, label: port_name })),
                ]}
              />
            )}
            <Button
              tone="primary"
              disabled={busy || !portName}
              busy={probing}
              aria-describedby={probeHint}
              onClick={() => portName && void (artisanSelected ? readArtisan(portName) : runSafeProbe(portName))}
              data-testid="onboarding-ask-laser-btn"
            >
              {t(artisanSelected ? 'dialog.onboarding.artisan_probe' : 'dialog.onboarding.ask_laser_button')}
            </Button>
            {!resumeLaser && (
              <Button
                tone={unavailable ? 'default' : 'quiet'}
                wrap
                disabled={busy}
                onClick={() => goToStep('dossier')}
                data-testid="onboarding-skip-probe-btn"
              >
                {t(unavailable ? 'dialog.onboarding.continue_to_dossier' : 'dialog.onboarding.skip_identification')}
              </Button>
            )}
          </div>
        </div>
      )}

      {advanced && match === 'matched' && triage.tier !== 'known_protocol' && (
        <div className="space-y-3">
          <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.simulation_note')}</p>
          <Button disabled={busy} onClick={() => goToStep('simulate')} data-testid="onboarding-simulate-btn">
            {t('dialog.onboarding.simulate')}
          </Button>
        </div>
      )}

      {!resumeLaser && (triage.tier === 'unknown_protocol' ||
        (triage.tier === 'known_transport_needs_review' && !probe)) && (
        <div className="space-y-3">
          <p className="text-label text-bb-text">
            {t('dialog.onboarding.found_unknown')}
          </p>
          {triage.probe_transcript.length > 0 && (
            <p className="text-hint text-bb-text-muted" data-testid="onboarding-probe-summary">
              {t('dialog.onboarding.probe_no_known_reply', {
                count: triage.probe_transcript.length,
              })}
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            <Button
              tone="primary"
              disabled={busy}
              onClick={() => goToStep('dossier')}
              data-testid="onboarding-continue-dossier-btn"
            >
              {t('dialog.onboarding.continue_to_dossier')}
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

function ArtisanReading({ port }: { port: string }) {
  const { t } = useTranslation();
  const [stopMs, setStopMs] = useState(2500);
  const reading = useOnboardingStore(s => s.artisan);
  if (reading?.port !== port) return null;
  const report = reading.result;
  if (!report) return <p role="alert" className="text-label">{t('dialog.onboarding.artisan_failed')}</p>;
  const powers = [0, 10, 0, 20, 0];
  const moves = powers.map(powerPercent => ({ distanceMm: 20, speedMmS: 20, powerPercent }));
  const simulation = simulateArtisanJob(moves);
  const stopped = simulateArtisanJob(moves, stopMs);
  return (
    <DialogNotice role="status" tone={DIALOG_TONE.warning}>
      <strong>{t('dialog.onboarding.artisan_result', { watts: report.watts })}</strong>
      <p>{t('dialog.onboarding.artisan_state', {
        code: report.safety_state ?? '?',
        lock: report.locked == null ? '?' : report.locked ? 'LOCK' : 'UNLOCK',
        button: report.emergency_triggered == null ? '?' : report.emergency_triggered ? 'Triggered' : 'Open',
      })}</p>
      <p>{t('dialog.onboarding.artisan_sim', { count: simulation.segments.length, ms: simulation.peakMs })}</p>
      <details>
        <summary className="cursor-pointer">{t('laserChecks.job_preview')}</summary>
        <p>{t('laserChecks.power')} · {powers.join(' → ')}</p>
        <label>{t('laserChecks.stop_time')} · {stopMs}
          <input className="block w-full" type="range" min={0} max={5000} step={10}
            value={stopMs} onChange={e => setStopMs(Number(e.target.value))} />
        </label>
        <output>{t('laserChecks.backlog', { count: stopped.discarded, ms: Math.round(stopped.remainingMs) })}</output>
        <p>{t('laserChecks.stop_preview')}</p>
      </details>
    </DialogNotice>
  );
}
