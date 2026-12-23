import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import type {
  GalvoProfileSettings,
  GalvoSourceLimitsInput,
  JczHardwareParamsInput,
  MachineProfile,
} from '../../types/machine';
import type { GalvoTiming } from '../../types/project';
import { DEFAULT_GALVO_TIMING, GalvoTimingFields } from '../properties/GalvoTimingFields';
import { DialogButton } from '../shared/DialogPrimitives';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import type { SelectOption } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { DeviceSection } from './DeviceSection';
import { GalvoRedDotAlignmentWizard } from './GalvoRedDotAlignmentWizard';

const SPEED_TIME_UNIT = 'seconds' as const;

interface SourceBrandPreset {
  id: string;
  labelKey: string;
  kind: 'fiber' | 'co2' | 'uv';
  frequencyMinKhz: number;
  frequencyMaxKhz: number;
  defaultFrequencyKhz: number;
  adjustablePulseWidth: boolean;
  jczHardware: Omit<JczHardwareParamsInput, 'pointer_port_bit'>;
}

export const GALVO_SOURCE_BRAND_PRESETS: readonly SourceBrandPreset[] = [
  {
    id: 'jpt_mopa',
    labelKey: 'dialog.device_settings.galvo_preset_jpt_mopa',
    kind: 'fiber',
    frequencyMinKhz: 1,
    frequencyMaxKhz: 4000,
    defaultFrequencyKhz: 40,
    adjustablePulseWidth: true,
    jczHardware: {
      open_mo_delay_us: 8000,
      standby_frequency_khz: null,
      standby_pulse_width_us: null,
      first_pulse_killer_us: 200,
      mo_only_when_running: true,
    },
  },
  {
    id: 'raycus_qswitched',
    labelKey: 'dialog.device_settings.galvo_preset_raycus',
    kind: 'fiber',
    frequencyMinKhz: 20,
    frequencyMaxKhz: 80,
    defaultFrequencyKhz: 30,
    adjustablePulseWidth: false,
    jczHardware: {
      open_mo_delay_us: 8000,
      standby_frequency_khz: null,
      standby_pulse_width_us: null,
      first_pulse_killer_us: 200,
      mo_only_when_running: false,
    },
  },
  {
    id: 'ipg_fiber',
    labelKey: 'dialog.device_settings.galvo_preset_ipg',
    kind: 'fiber',
    frequencyMinKhz: 20,
    frequencyMaxKhz: 200,
    defaultFrequencyKhz: 30,
    adjustablePulseWidth: false,
    jczHardware: {
      open_mo_delay_us: 8000,
      standby_frequency_khz: null,
      standby_pulse_width_us: null,
      first_pulse_killer_us: 200,
      mo_only_when_running: false,
    },
  },
  {
    id: 'co2_rf',
    labelKey: 'dialog.device_settings.galvo_preset_co2_rf',
    kind: 'co2',
    frequencyMinKhz: 5,
    frequencyMaxKhz: 50,
    defaultFrequencyKhz: 20,
    adjustablePulseWidth: false,
    jczHardware: {
      open_mo_delay_us: null,
      standby_frequency_khz: 5,
      standby_pulse_width_us: 2,
      first_pulse_killer_us: 200,
      mo_only_when_running: false,
    },
  },
  {
    id: 'uv_355nm',
    labelKey: 'dialog.device_settings.galvo_preset_uv_355',
    kind: 'uv',
    frequencyMinKhz: 20,
    frequencyMaxKhz: 100,
    defaultFrequencyKhz: 30,
    adjustablePulseWidth: false,
    jczHardware: {
      open_mo_delay_us: null,
      standby_frequency_khz: null,
      standby_pulse_width_us: null,
      first_pulse_killer_us: 200,
      mo_only_when_running: false,
    },
  },
];

interface PointerState {
  offsetX: number;
  offsetY: number;
  scaleX: number;
  scaleY: number;
}

interface JczHardwareState {
  pointerPortBit: number;
  openMoDelayUs: number;
  standbyFrequencyKhz: number;
  standbyPulseWidthUs: number;
  firstPulseKillerUs: number;
  moOnlyWhenRunning: boolean;
}

function pointerFrom(galvo: GalvoProfileSettings): PointerState {
  return {
    offsetX: galvo.pointer_offset_x_mm ?? 0,
    offsetY: galvo.pointer_offset_y_mm ?? 0,
    scaleX: galvo.pointer_scale_x_pct ?? 100,
    scaleY: galvo.pointer_scale_y_pct ?? 100,
  };
}

function jczHardwareFrom(galvo: GalvoProfileSettings): JczHardwareState {
  return {
    pointerPortBit: galvo.pointer_port_bit ?? 8,
    openMoDelayUs: galvo.open_mo_delay_us ?? 8000,
    standbyFrequencyKhz: galvo.standby_frequency_khz ?? 5,
    standbyPulseWidthUs: galvo.standby_pulse_width_us ?? 2,
    firstPulseKillerUs: galvo.first_pulse_killer_us ?? 200,
    moOnlyWhenRunning: galvo.mo_only_when_running ?? false,
  };
}

/**
 * Unified galvo hardware tuning section for Device Settings -> Machine tab.
 * Exposes framing pointer offset/scale, machine-level scanner timing,
 * source-brand quick presets, and JCZ-only board parameters without leaking
 * controller-specific controls across JCZ and BSL profiles.
 */
export function GalvoHardwareTuningCard({
  profile,
  bsl,
  jcz,
}: {
  profile: MachineProfile;
  bsl: boolean;
  jcz: boolean;
}) {
  const { t } = useTranslation();
  const connected = useMachineStore((state) => state.sessionState !== 'disconnected');
  const loadProfiles = useMachineStore((state) => state.loadProfiles);
  const galvo = profile.galvo;

  const compatiblePresets = useMemo(() => {
    const kinds = new Set((galvo?.sources ?? []).map((source) => source.kind));
    return GALVO_SOURCE_BRAND_PRESETS.filter((preset) => kinds.has(preset.kind));
  }, [galvo?.sources]);

  const [selectedPresetId, setSelectedPresetId] = useState('');
  const [presetBusy, setPresetBusy] = useState(false);
  const [presetStatus, setPresetStatus] = useState('');
  const [presetError, setPresetError] = useState('');

  const storedPointer = galvo ? JSON.stringify(pointerFrom(galvo)) : '';
  const [pointer, setPointer] = useState<PointerState>(() =>
    galvo ? pointerFrom(galvo) : { offsetX: 0, offsetY: 0, scaleX: 100, scaleY: 100 },
  );
  const [pointerBusy, setPointerBusy] = useState(false);
  const [pointerStatus, setPointerStatus] = useState('');
  const [pointerError, setPointerError] = useState('');
  const [showRedDotWizard, setShowRedDotWizard] = useState(false);

  const [timingDraft, setTimingDraft] = useState<Partial<GalvoTiming> | null>(null);
  const [timingBusy, setTimingBusy] = useState(false);
  const [timingStatus, setTimingStatus] = useState('');
  const [timingError, setTimingError] = useState('');

  const storedJcz = galvo ? JSON.stringify(jczHardwareFrom(galvo)) : '';
  const [jczHw, setJczHw] = useState<JczHardwareState>(() =>
    galvo
      ? jczHardwareFrom(galvo)
      : {
          pointerPortBit: 8,
          openMoDelayUs: 8000,
          standbyFrequencyKhz: 5,
          standbyPulseWidthUs: 2,
          firstPulseKillerUs: 200,
          moOnlyWhenRunning: false,
        },
  );
  const [jczBusy, setJczBusy] = useState(false);
  const [jczStatus, setJczStatus] = useState('');
  const [jczError, setJczError] = useState('');

  useEffect(() => {
    if (storedPointer) setPointer(JSON.parse(storedPointer) as PointerState);
  }, [profile.id, storedPointer]);

  useEffect(() => {
    if (storedJcz) setJczHw(JSON.parse(storedJcz) as JczHardwareState);
  }, [profile.id, storedJcz]);

  useEffect(() => {
    setTimingDraft(null);
    setSelectedPresetId(compatiblePresets[0]?.id ?? '');
  }, [profile.id, compatiblePresets]);

  if (!galvo || (!bsl && !jcz)) return null;

  const hasFiberSource = galvo.sources.some((source) => source.kind === 'fiber');
  const effectiveTiming: GalvoTiming = {
    ...DEFAULT_GALVO_TIMING,
    ...galvo.timing,
    ...timingDraft,
  };
  const pointerValid =
    Math.abs(pointer.offsetX) <= 25 &&
    Math.abs(pointer.offsetY) <= 25 &&
    pointer.scaleX >= 50 &&
    pointer.scaleX <= 150 &&
    pointer.scaleY >= 50 &&
    pointer.scaleY <= 150;

  const presetOptions: SelectOption[] = compatiblePresets.map((preset) => ({
    value: preset.id,
    label: t(preset.labelKey),
  }));

  async function applySourcePreset() {
    if (!galvo || connected || presetBusy) return;
    const preset = compatiblePresets.find((candidate) => candidate.id === selectedPresetId);
    if (!preset) return;
    setPresetBusy(true);
    setPresetStatus('');
    setPresetError('');
    try {
      const updatedSources: GalvoSourceLimitsInput[] = galvo.sources.map((source) => {
        if (source.kind === preset.kind) {
          return {
            id: source.id,
            max_power_percent: source.max_power_percent ?? 100,
            frequency_khz_min: preset.frequencyMinKhz,
            frequency_khz_max: preset.frequencyMaxKhz,
            default_frequency_khz: preset.defaultFrequencyKhz,
            adjustable_pulse_width: preset.adjustablePulseWidth,
          };
        }
        return {
          id: source.id,
          max_power_percent: source.max_power_percent ?? 100,
          frequency_khz_min: source.frequency_khz_min ?? 20,
          frequency_khz_max: source.frequency_khz_max ?? 100,
          default_frequency_khz: source.default_frequency_khz ?? 30,
          adjustable_pulse_width:
            source.adjustable_pulse_width ?? (source.pulse_widths_ns ?? []).length > 0,
        };
      });
      await machineService.setGalvoSourceLimits(profile.id, updatedSources);
      if (jcz && !bsl) {
        await machineService.setJczHardwareParams(profile.id, {
          pointer_port_bit: jczHw.pointerPortBit,
          ...preset.jczHardware,
        });
      }
      await loadProfiles();
      setPresetStatus(t('dialog.device_settings.galvo_preset_applied'));
    } catch (err) {
      setPresetError(err instanceof Error ? err.message : String(err));
    } finally {
      setPresetBusy(false);
    }
  }

  async function savePointer() {
    if (connected || pointerBusy || !pointerValid) return;
    setPointerBusy(true);
    setPointerStatus('');
    setPointerError('');
    try {
      await machineService.setGalvoPointer(
        profile.id,
        [pointer.offsetX, pointer.offsetY],
        [pointer.scaleX, pointer.scaleY],
      );
      await loadProfiles();
      setPointerStatus(t('dialog.device_settings.saved'));
    } catch (err) {
      setPointerError(err instanceof Error ? err.message : String(err));
    } finally {
      setPointerBusy(false);
    }
  }

  async function saveTiming() {
    if (connected || timingBusy) return;
    setTimingBusy(true);
    setTimingStatus('');
    setTimingError('');
    try {
      await machineService.setGalvoTiming(profile.id, effectiveTiming);
      await loadProfiles();
      setTimingDraft(null);
      setTimingStatus(t('dialog.device_settings.saved'));
    } catch (err) {
      setTimingError(err instanceof Error ? err.message : String(err));
    } finally {
      setTimingBusy(false);
    }
  }

  async function saveJczHardware() {
    if (connected || jczBusy || !jcz || bsl) return;
    setJczBusy(true);
    setJczStatus('');
    setJczError('');
    try {
      await machineService.setJczHardwareParams(profile.id, {
        pointer_port_bit: Math.round(jczHw.pointerPortBit),
        open_mo_delay_us: hasFiberSource ? Math.round(jczHw.openMoDelayUs) : null,
        standby_frequency_khz: jczHw.standbyFrequencyKhz,
        standby_pulse_width_us: jczHw.standbyPulseWidthUs,
        first_pulse_killer_us: Math.round(jczHw.firstPulseKillerUs),
        mo_only_when_running: hasFiberSource ? jczHw.moOnlyWhenRunning : false,
      });
      await loadProfiles();
      setJczStatus(t('dialog.device_settings.saved'));
    } catch (err) {
      setJczError(err instanceof Error ? err.message : String(err));
    } finally {
      setJczBusy(false);
    }
  }

  return (
    <DeviceSection
      testId="galvo-hardware-tuning-card"
      title={t('dialog.device_settings.galvo_tuning_title')}
      description={t('dialog.device_settings.galvo_tuning_hint')}
    >
      {connected && (
        <p className="text-hint text-bb-text-muted">
          {t('dialog.device_settings.galvo_sources_disconnect_first')}
        </p>
      )}

      {presetOptions.length > 0 && (
        <div className="space-y-2 border-b border-bb-border pb-3" data-testid="galvo-source-presets">
          <div className="text-label font-medium text-bb-text">
            {t('dialog.device_settings.galvo_presets_title')}
          </div>
          <p className="text-hint text-bb-text-muted">
            {t('dialog.device_settings.galvo_presets_hint')}
          </p>
          <div className="flex flex-wrap items-end gap-2">
            <div className="min-w-[180px] flex-1">
              <Select
                label={t('dialog.device_settings.galvo_presets_select')}
                value={selectedPresetId}
                options={presetOptions}
                disabled={connected || presetBusy}
                onChange={(value) => {
                  setPresetStatus('');
                  setPresetError('');
                  setSelectedPresetId(value);
                }}
              />
            </div>
            <DialogButton
              disabled={connected || presetBusy || !selectedPresetId}
              onClick={() => void applySourcePreset()}
            >
              {t('dialog.device_settings.galvo_preset_apply')}
            </DialogButton>
          </div>
          {presetStatus && (
            <p role="status" className="text-label text-bb-text-muted">
              {presetStatus}
            </p>
          )}
          {presetError && (
            <p role="alert" className="text-label text-bb-warning-fg">
              {presetError}
            </p>
          )}
        </div>
      )}

      <div className="space-y-1 border-b border-bb-border pb-3" data-testid="galvo-pointer-section">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="text-label font-medium text-bb-text">
            {t('dialog.device_settings.galvo_pointer_title')}
          </div>
          <DialogButton
            data-testid="galvo-red-dot-wizard-button"
            onClick={() => {
              setPointerStatus('');
              setPointerError('');
              setShowRedDotWizard(true);
            }}
          >
            {t('dialog.device_settings.galvo_pointer_guided_wizard')}
          </DialogButton>
        </div>
        <p className="text-hint text-bb-text-muted">
          {t('dialog.device_settings.galvo_pointer_hint')}
        </p>
        <fieldset disabled={connected || pointerBusy} className="min-w-0 space-y-1">
          <NumberInput
            label={t('dialog.device_settings.galvo_pointer_offset_x')}
            value={pointer.offsetX}
            min={-25}
            max={25}
            step={0.01}
            commit="blur"
            onChange={(value) => {
              setPointerStatus('');
              setPointerError('');
              setPointer((current) => ({ ...current, offsetX: value }));
            }}
          />
          <NumberInput
            label={t('dialog.device_settings.galvo_pointer_offset_y')}
            value={pointer.offsetY}
            min={-25}
            max={25}
            step={0.01}
            commit="blur"
            onChange={(value) => {
              setPointerStatus('');
              setPointerError('');
              setPointer((current) => ({ ...current, offsetY: value }));
            }}
          />
          <NumberInput
            label={t('dialog.device_settings.galvo_pointer_scale_x')}
            value={pointer.scaleX}
            min={50}
            max={150}
            step={0.1}
            commit="blur"
            onChange={(value) => {
              setPointerStatus('');
              setPointerError('');
              setPointer((current) => ({ ...current, scaleX: value }));
            }}
          />
          <NumberInput
            label={t('dialog.device_settings.galvo_pointer_scale_y')}
            value={pointer.scaleY}
            min={50}
            max={150}
            step={0.1}
            commit="blur"
            onChange={(value) => {
              setPointerStatus('');
              setPointerError('');
              setPointer((current) => ({ ...current, scaleY: value }));
            }}
          />
          <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
            <DialogButton
              disabled={connected || pointerBusy}
              onClick={() => {
                setPointerStatus('');
                setPointerError('');
                setPointer({ offsetX: 0, offsetY: 0, scaleX: 100, scaleY: 100 });
              }}
            >
              {t('dialog.device_settings.galvo_pointer_reset')}
            </DialogButton>
            <DialogButton
              disabled={connected || pointerBusy || !pointerValid}
              onClick={() => void savePointer()}
            >
              {t('dialog.device_settings.galvo_pointer_save')}
            </DialogButton>
          </div>
        </fieldset>
        {pointerStatus && (
          <p role="status" className="text-label text-bb-text-muted">
            {pointerStatus}
          </p>
        )}
        {pointerError && (
          <p role="alert" className="text-label text-bb-warning-fg">
            {pointerError}
          </p>
        )}
      </div>

      <div
        className={`space-y-1 ${jcz && !bsl ? 'border-b border-bb-border pb-3' : ''}`}
        data-testid="galvo-timing-section"
      >
        <div className="text-label font-medium text-bb-text">
          {t('dialog.device_settings.galvo_timing_title')}
        </div>
        <fieldset disabled={connected || timingBusy} className="min-w-0 space-y-1">
          <GalvoTimingFields
            bsl={bsl}
            speedTimeUnit={SPEED_TIME_UNIT}
            machineTiming={galvo.timing}
            settings={{ timing: timingDraft }}
            onChange={(next) => {
              setTimingStatus('');
              setTimingError('');
              setTimingDraft(next.timing ?? null);
            }}
          />
          {jcz && !bsl && (
            <NumberInput
              label={t('dialog.device_settings.galvo_mark_end_delay')}
              value={effectiveTiming.mark_end_delay_us}
              min={0}
              max={10000}
              step={10}
              commit="blur"
              onChange={(value) => {
                setTimingStatus('');
                setTimingError('');
                setTimingDraft({ ...effectiveTiming, mark_end_delay_us: Math.round(value) });
              }}
            />
          )}
          <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
            {timingStatus && (
              <span role="status" className="text-label text-bb-text-muted">
                {timingStatus}
              </span>
            )}
            <DialogButton
              disabled={connected || timingBusy || !timingDraft}
              onClick={() => void saveTiming()}
            >
              {t('dialog.device_settings.galvo_timing_save')}
            </DialogButton>
          </div>
        </fieldset>
        {timingError && (
          <p role="alert" className="text-label text-bb-warning-fg">
            {timingError}
          </p>
        )}
      </div>

      {jcz && !bsl && (
        <div className="space-y-1" data-testid="jcz-hardware-params-section">
          <div className="text-label font-medium text-bb-text">
            {t('dialog.device_settings.jcz_hardware_title')}
          </div>
          <p className="text-hint text-bb-text-muted">
            {t('dialog.device_settings.jcz_hardware_hint')}
          </p>
          <fieldset disabled={connected || jczBusy} className="min-w-0 space-y-1">
            <NumberInput
              label={t('dialog.device_settings.jcz_pointer_port_bit')}
              value={jczHw.pointerPortBit}
              min={1}
              max={15}
              step={1}
              commit="blur"
              onChange={(value) => {
                setJczStatus('');
                setJczError('');
                setJczHw((current) => ({ ...current, pointerPortBit: Math.round(value) }));
              }}
            />
            {hasFiberSource && (
              <>
                <NumberInput
                  label={t('dialog.device_settings.jcz_open_mo_delay')}
                  value={jczHw.openMoDelayUs}
                  min={0}
                  max={100000}
                  step={100}
                  commit="blur"
                  onChange={(value) => {
                    setJczStatus('');
                    setJczError('');
                    setJczHw((current) => ({ ...current, openMoDelayUs: Math.round(value) }));
                  }}
                />
                <Toggle
                  label={t('dialog.device_settings.jcz_mo_only_when_running')}
                  checked={jczHw.moOnlyWhenRunning}
                  onChange={(checked) => {
                    setJczStatus('');
                    setJczError('');
                    setJczHw((current) => ({ ...current, moOnlyWhenRunning: checked }));
                  }}
                />
              </>
            )}
            <NumberInput
              label={t('dialog.device_settings.jcz_standby_frequency')}
              value={jczHw.standbyFrequencyKhz}
              min={0.1}
              max={200}
              step={0.5}
              commit="blur"
              onChange={(value) => {
                setJczStatus('');
                setJczError('');
                setJczHw((current) => ({ ...current, standbyFrequencyKhz: value }));
              }}
            />
            <NumberInput
              label={t('dialog.device_settings.jcz_standby_pulse_width')}
              value={jczHw.standbyPulseWidthUs}
              min={0}
              max={500}
              step={0.1}
              commit="blur"
              onChange={(value) => {
                setJczStatus('');
                setJczError('');
                setJczHw((current) => ({ ...current, standbyPulseWidthUs: value }));
              }}
            />
            <NumberInput
              label={t('dialog.device_settings.jcz_first_pulse_killer')}
              value={jczHw.firstPulseKillerUs}
              min={0}
              max={10000}
              step={10}
              commit="blur"
              onChange={(value) => {
                setJczStatus('');
                setJczError('');
                setJczHw((current) => ({ ...current, firstPulseKillerUs: Math.round(value) }));
              }}
            />
            <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
              {jczStatus && (
                <span role="status" className="text-label text-bb-text-muted">
                  {jczStatus}
                </span>
              )}
              <DialogButton
                disabled={connected || jczBusy}
                onClick={() => void saveJczHardware()}
              >
                {t('dialog.device_settings.jcz_hardware_save')}
              </DialogButton>
            </div>
          </fieldset>
          {jczError && (
            <p role="alert" className="text-label text-bb-warning-fg">
              {jczError}
            </p>
          )}
        </div>
      )}

      {showRedDotWizard && (
        <GalvoRedDotAlignmentWizard
          profile={profile}
          bsl={bsl}
          jcz={jcz}
          onClose={() => setShowRedDotWizard(false)}
          onSaved={() => setPointerStatus(t('dialog.device_settings.saved'))}
        />
      )}
    </DeviceSection>
  );
}
