import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import {
  DEFAULT_GALVO_IO_CONFIG,
  type GalvoIoConfig,
  type MachineProfile,
} from '../../types/machine';
import { DialogButton } from '../shared/DialogPrimitives';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { DeviceSection } from './DeviceSection';

type DetectTarget = 'start' | 'stop' | 'door';
const TARGET_START: DetectTarget = 'start';
const TARGET_STOP: DetectTarget = 'stop';
const TARGET_DOOR: DetectTarget = 'door';

function normalizeIo(profile: MachineProfile): GalvoIoConfig {
  const saved = profile.galvo?.io;
  return {
    start_input_bit: saved?.start_input_bit ?? DEFAULT_GALVO_IO_CONFIG.start_input_bit,
    start_active_high: saved?.start_active_high ?? DEFAULT_GALVO_IO_CONFIG.start_active_high,
    require_full_pulse: saved?.require_full_pulse ?? DEFAULT_GALVO_IO_CONFIG.require_full_pulse,
    stop_input_bit: saved?.stop_input_bit ?? DEFAULT_GALVO_IO_CONFIG.stop_input_bit,
    stop_active_high: saved?.stop_active_high ?? DEFAULT_GALVO_IO_CONFIG.stop_active_high,
    door_input_bit: saved?.door_input_bit ?? DEFAULT_GALVO_IO_CONFIG.door_input_bit,
    door_active_high: saved?.door_active_high ?? DEFAULT_GALVO_IO_CONFIG.door_active_high,
    done_output_bit: saved?.done_output_bit ?? DEFAULT_GALVO_IO_CONFIG.done_output_bit,
    done_active_high: saved?.done_active_high ?? DEFAULT_GALVO_IO_CONFIG.done_active_high,
    done_pulse_ms: saved?.done_pulse_ms ?? DEFAULT_GALVO_IO_CONFIG.done_pulse_ms,
  };
}

function pinValue(bit: number | null | undefined): string {
  return bit == null ? '' : String(bit);
}

function parsePin(value: string): number | null {
  if (value === '') return null;
  const parsed = Number.parseInt(value, 10);
  return Number.isInteger(parsed) ? parsed : null;
}

/**
 * External digital IO configuration for galvo controllers (JCZ LMC and BSL):
 * foot-pedal start input, hardware stop input, JCZ door interlock, completion
 * output pulse, and one-click live input pin detection.
 */
export function GalvoIoSettingsCard({ profile }: { profile: MachineProfile }) {
  const { t } = useTranslation();
  const sessionState = useMachineStore((state) => state.sessionState);
  const jobProgress = useMachineStore((state) => state.jobProgress);
  const loadProfiles = useMachineStore((state) => state.loadProfiles);

  const isBsl = profile.firmware_type.toLowerCase() === 'bsl';
  const hasFactoryCoverPin = isBsl && profile.galvo?.cover_input_bit != null;
  const maxPins = isBsl ? 32 : 16;
  const isJobActive =
    jobProgress?.state === 'preparing' ||
    jobProgress?.state === 'ready_to_run' ||
    jobProgress?.state === 'running' ||
    jobProgress?.state === 'paused';
  const canDetect = sessionState === 'ready' && !isJobActive;

  const stored = JSON.stringify(normalizeIo(profile));
  const [io, setIo] = useState<GalvoIoConfig>(() => normalizeIo(profile));
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [detecting, setDetecting] = useState<DetectTarget | null>(null);
  const [detectNotice, setDetectNotice] = useState('');
  const [error, setError] = useState('');

  useEffect(() => {
    setIo(JSON.parse(stored) as GalvoIoConfig);
    setSaved(false);
    setDetectNotice('');
    setError('');
  }, [profile.id, stored]);

  if (!profile.galvo) return null;

  const inputOptions = [
    { value: '', label: t('dialog.device_settings.galvo_io_pin_none') },
    ...Array.from({ length: maxPins }, (_, bit) => ({
      value: String(bit),
      label: t('dialog.device_settings.galvo_io_input_pin', { n: bit + 1, bit }),
    })),
  ];

  // On JCZ LMC, output bit 0 is reserved for the laser marking gate.
  const outputOptions = [
    { value: '', label: t('dialog.device_settings.galvo_io_pin_none') },
    ...Array.from({ length: maxPins }, (_, bit) => bit)
      .filter((bit) => isBsl || bit !== 0)
      .map((bit) => ({
        value: String(bit),
        label: t('dialog.device_settings.galvo_io_output_pin', { n: bit + 1, bit }),
      })),
  ];

  const polarityOptions = [
    { value: 'low', label: t('dialog.device_settings.galvo_io_active_low') },
    { value: 'high', label: t('dialog.device_settings.galvo_io_active_high') },
  ];

  const update = (patch: Partial<GalvoIoConfig>) => {
    setSaved(false);
    setError('');
    setIo((current) => ({ ...current, ...patch }));
  };

  async function detectPin(target: DetectTarget) {
    setDetecting(target);
    setDetectNotice(t('dialog.device_settings.galvo_io_detect_listening'));
    setError('');
    setSaved(false);
    try {
      const detected = await machineService.detectGalvoInputPin();
      if (target === 'start') {
        update({ start_input_bit: detected.bit, start_active_high: detected.active_high });
      } else if (target === 'stop') {
        update({ stop_input_bit: detected.bit, stop_active_high: detected.active_high });
      } else {
        update({ door_input_bit: detected.bit, door_active_high: detected.active_high });
      }
      setDetectNotice(
        t('dialog.device_settings.galvo_io_detected', {
          n: detected.bit + 1,
          polarity: t(
            detected.active_high
              ? 'dialog.device_settings.galvo_io_active_high'
              : 'dialog.device_settings.galvo_io_active_low',
          ),
        }),
      );
    } catch (err) {
      setDetectNotice('');
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setDetecting(null);
    }
  }

  async function handleSave() {
    setSaving(true);
    setSaved(false);
    setError('');
    try {
      await machineService.setGalvoIoConfig(profile.id, io);
      await loadProfiles();
      setSaved(true);
    } catch (err) {
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setSaving(false);
    }
  }

  const busy = saving || detecting !== null;

  return (
    <DeviceSection
      testId="galvo-io-settings"
      title={t('dialog.device_settings.galvo_io_title')}
      description={t(
        isBsl ? 'dialog.device_settings.galvo_io_bsl_hint' : 'dialog.device_settings.galvo_io_hint',
      )}
    >
      {/* Foot pedal / Start input */}
      <div className="space-y-1.5 border-b border-bb-border pb-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <div className="min-w-[12rem] flex-1">
            <Select
              label={t('dialog.device_settings.galvo_io_start_pin')}
              value={pinValue(io.start_input_bit)}
              options={inputOptions}
              disabled={busy || isJobActive}
              onChange={(v) => update({ start_input_bit: parsePin(v) })}
            />
          </div>
          <DialogButton
            data-testid="galvo-io-detect-start"
            disabled={busy || !canDetect}
            onClick={() => void detectPin(TARGET_START)}
          >
            {detecting === 'start'
              ? t('dialog.device_settings.galvo_io_detecting')
              : t('dialog.device_settings.galvo_io_detect_pin')}
          </DialogButton>
        </div>
        {io.start_input_bit != null && (
          <div className="space-y-1.5 pl-1">
            <Select
              label={t('dialog.device_settings.galvo_io_start_polarity')}
              value={io.start_active_high ? 'high' : 'low'}
              options={polarityOptions}
              disabled={busy || isJobActive}
              onChange={(v) => update({ start_active_high: v === 'high' })}
            />
            <Toggle
              testId="galvo-io-require-full-pulse"
              label={t('dialog.device_settings.galvo_io_require_full_pulse')}
              checked={io.require_full_pulse}
              disabled={busy || isJobActive}
              onChange={(checked) => update({ require_full_pulse: checked })}
            />
          </div>
        )}
      </div>

      {isBsl && (io.stop_input_bit != null || io.door_input_bit != null) && (
        <DialogButton
          disabled={busy || isJobActive}
          onClick={() => update({ stop_input_bit: null, door_input_bit: null })}
        >
          {t('dialog.device_settings.galvo_io_clear_unsupported')}
        </DialogButton>
      )}
      {!isBsl && (
        <div className="space-y-1.5 border-b border-bb-border pb-2.5">
          <div className="flex flex-wrap items-center gap-2">
            <div className="min-w-[12rem] flex-1">
              <Select
                label={t('dialog.device_settings.galvo_io_stop_pin')}
                value={pinValue(io.stop_input_bit)}
                options={inputOptions}
                disabled={busy || isJobActive}
                onChange={(v) => update({ stop_input_bit: parsePin(v) })}
              />
            </div>
            <DialogButton
              data-testid="galvo-io-detect-stop"
              disabled={busy || !canDetect}
              onClick={() => void detectPin(TARGET_STOP)}
            >
              {detecting === 'stop'
                ? t('dialog.device_settings.galvo_io_detecting')
                : t('dialog.device_settings.galvo_io_detect_pin')}
            </DialogButton>
          </div>
          {io.stop_input_bit != null && (
            <div className="pl-1">
              <Select
                label={t('dialog.device_settings.galvo_io_stop_polarity')}
                value={io.stop_active_high ? 'high' : 'low'}
                options={polarityOptions}
                disabled={busy || isJobActive}
                onChange={(v) => update({ stop_active_high: v === 'high' })}
              />
            </div>
          )}
        </div>
      )}
      {(!isBsl || hasFactoryCoverPin) && (
        <div className="space-y-1.5 border-b border-bb-border pb-2.5">
          {hasFactoryCoverPin ? (
            <p className="text-hint text-bb-text-muted" data-testid="galvo-io-bsl-cover-managed">
              {t('dialog.device_settings.galvo_io_bsl_cover_managed', {
                n: (profile.galvo.cover_input_bit ?? 0) + 1,
              })}
            </p>
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <div className="min-w-[12rem] flex-1">
                  <Select
                    label={t('dialog.device_settings.galvo_io_door_pin')}
                    value={pinValue(io.door_input_bit)}
                    options={inputOptions}
                    disabled={busy || isJobActive}
                    onChange={(v) => update({ door_input_bit: parsePin(v) })}
                  />
                </div>
                <DialogButton
                  data-testid="galvo-io-detect-door"
                  disabled={busy || !canDetect}
                  onClick={() => void detectPin(TARGET_DOOR)}
                >
                  {detecting === 'door'
                    ? t('dialog.device_settings.galvo_io_detecting')
                    : t('dialog.device_settings.galvo_io_detect_pin')}
                </DialogButton>
              </div>
              {io.door_input_bit != null && (
                <div className="pl-1">
                  <Select
                    label={t('dialog.device_settings.galvo_io_door_polarity')}
                    value={io.door_active_high ? 'high' : 'low'}
                    options={polarityOptions}
                    disabled={busy || isJobActive}
                    onChange={(v) => update({ door_active_high: v === 'high' })}
                  />
                </div>
              )}
            </>
          )}
        </div>
      )}
      {/* Job Done output pulse */}
      <div className="space-y-1.5 pb-1">
        <Select
          label={t('dialog.device_settings.galvo_io_done_pin')}
          value={pinValue(io.done_output_bit)}
          options={outputOptions}
          disabled={busy || isJobActive}
          onChange={(v) => update({ done_output_bit: parsePin(v) })}
        />
        {io.done_output_bit != null && (
          <div className="space-y-1.5 pl-1">
            <Select
              label={t('dialog.device_settings.galvo_io_done_polarity')}
              value={io.done_active_high ? 'high' : 'low'}
              options={polarityOptions}
              disabled={busy || isJobActive}
              onChange={(v) => update({ done_active_high: v === 'high' })}
            />
            <NumberInput
              label={t('dialog.device_settings.galvo_io_done_pulse_ms')}
              testId="galvo-io-done-pulse-ms"
              value={io.done_pulse_ms}
              min={50}
              max={10000}
              step={50}
              commit="blur"
              disabled={busy || isJobActive}
              onChange={(v) => update({ done_pulse_ms: Math.round(v) })}
            />
          </div>
        )}
      </div>

      {!canDetect && (
        <p className="text-hint text-bb-text-muted">
          {t('dialog.device_settings.galvo_io_connect_to_detect')}
        </p>
      )}
      {detectNotice && (
        <p
          role="status"
          className="text-label text-bb-text-muted"
          data-testid="galvo-io-detect-status"
        >
          {detectNotice}
        </p>
      )}
      <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
        {saved && (
          <span role="status" className="text-label text-bb-text-muted">
            {t('dialog.device_settings.galvo_io_saved')}
          </span>
        )}
        <DialogButton
          data-testid="galvo-io-save"
          disabled={busy || isJobActive}
          onClick={() => void handleSave()}
        >
          {t('dialog.device_settings.galvo_io_save')}
        </DialogButton>
      </div>
      {error && (
        <p role="alert" className="text-label text-bb-warning-fg">
          {error}
        </p>
      )}
    </DeviceSection>
  );
}
