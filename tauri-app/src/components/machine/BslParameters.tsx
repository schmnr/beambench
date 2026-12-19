import { BslCalibration } from './BslCalibration';
import { fitNinePoints, isAlignmentWithinLimits } from '../../services/bslAlignment';
import { useState } from 'react';
import { useMachineStore } from '../../stores/machineStore';
import { machineService } from '../../services/machineService';
import type { GalvoTiming } from '../../types/project';
import type { BslAlignment } from '../../types/machine';
import { DEFAULT_GALVO_TIMING, GalvoTimingFields } from '../properties/GalvoTimingFields';
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';
import { useTranslation } from 'react-i18next';
import type { BslSetupDraft, GalvoProfileSettings } from '../../types/machine';

const seconds = 'seconds';
const alignmentFields = ['offset_x_mm', 'offset_y_mm', 'rotation_deg'] as const;
const alignmentUnits = { offset_x_mm: ' X (mm)', offset_y_mm: ' Y (mm)', rotation_deg: ' (°)' };
function areaKey(kind: string) {
  if (kind === 'fiber') return 'red' as const;
  if (kind === 'diode') return 'blue' as const;
}

const mm = ' mm';
const mmPerSecond = ' mm/s';
const us = ' µs';
const moTiming = 'MO ↑ / ↓ (µs)';
const offsetAxes = ' X / Y';

type Props = { galvo: GalvoProfileSettings; area?: BslSetupDraft['area']; profileId?: string;
  onAlign?: (key: 'red' | 'blue', value?: BslAlignment) => void;
};

function NinePoints({ lens, center, apply }: {
  lens: BslAlignment & { work_area_mm: number };
  center: { x: number; y: number };
  apply: (value: BslAlignment) => void;
}) {
  const { t } = useTranslation();
  const [rows, setRows] = useState('');
  const fit = fitNinePoints(rows, lens, center);
  const errorLabel = 'RMS / Max (mm)';
  const poseLabel = 'X / Y (mm) / θ (°)';
  const format = (values: number[]) => values.map(v => v.toFixed(4)).join(' / ');
  return <details className="space-y-1">
    <summary>{t('dialog.device_settings.bsl_nine')}</summary>
    <label className="block">{t('dialog.device_settings.bsl_measurements')}
      <textarea value={rows} rows={9} maxLength={2048} spellCheck={false}
        className="block w-full bg-bb-bg font-mono text-label" onChange={e => setRows(e.target.value)} />
    </label>
    {fit && <div className="space-y-1 tabular-nums">
      <p>{errorLabel} {format([fit.rms, fit.max])}</p>
      <p>{poseLabel} {format([fit.correction.offset_x_mm, fit.correction.offset_y_mm, fit.correction.rotation_deg])}</p>
      <Button disabled={!fit.allowed} onClick={() => { apply(fit.correction); setRows(''); }}>{t('common.apply')}</Button>
    </div>}
    {rows && !fit?.allowed && <p role="alert" className="text-bb-warning-fg">{t('dialog.device_settings.bsl_measure_check')}</p>}
  </details>;
}

function MachineTiming({ profileId, timing }: { profileId: string; timing?: Partial<GalvoTiming> }) {
  const { t } = useTranslation();
  const connected = useMachineStore(s => s.sessionState !== 'disconnected');
  const reload = useMachineStore(s => s.loadProfiles);
  const [change, setChange] = useState<Partial<GalvoTiming> | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState('');
  async function save() {
    if (!change || busy || connected) return;
    setBusy(true);
    try {
      await machineService.setBslTiming(profileId, { ...DEFAULT_GALVO_TIMING, ...timing, ...change });
      await reload();
      setChange(null);
      setMessage(t('dialog.device_settings.saved'));
    } catch (e) {
      setMessage(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  return <fieldset className="min-w-0 space-y-1" disabled={busy || connected}>
    <legend>{t('dialog.device_settings.bsl_profile_timing')}</legend>
    <GalvoTimingFields bsl speedTimeUnit={seconds} machineTiming={timing} settings={{ timing: change }}
      onChange={next => { setMessage(''); setChange(next.timing ?? null); }} />
    {connected && <p>{t('dialog.device_settings.galvo_sources_disconnect_first')}</p>}
    {change && <Button onClick={() => void save()}>{t('common.save')}</Button>}
    {message && <p role="status">{message}</p>}
  </fieldset>;
}

/** Inspect the actual draft or saved profile. Never synthesize missing values from defaults. */
export function BslParameters({ galvo, area, onAlign, profileId }: Props) {
  const { t, i18n } = useTranslation();
  const fmt = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 5 });
  const number = (n: number) => fmt.format(n);
  const toggle = (on: boolean) => t(on ? 'common.on' : 'common.off');
  const row = (label: string, value: string) => <div key={label} className="flex justify-between gap-2">
    <dt className="text-bb-text-muted">{label}</dt>
    <dd className="min-w-0 break-words text-right tabular-nums">{value}</dd>
  </div>;
  const timing = galvo.timing;
  return <details className="min-w-0 space-y-2 text-label" data-testid="bsl-parameters">
    <summary className="cursor-pointer font-semibold">{t('dialog.device_settings.bsl_setup_parameters')}</summary>
    {galvo.sources.map(source => {
      const key = areaKey(source.kind);
      const side = key ? area?.[key] : undefined;
      const lens = side?.profile;
      const aligned = side?.alignment ?? lens;
      const curve = source.fiber_power_map_percent ?? source.pwm_duty_map_percent;
      return <section className="space-y-1 border-t border-bb-border pt-1" key={source.id}>
        <strong>{source.name || source.id}</strong>
        <dl className="space-y-1">
          {lens && <>
            {row(t('dialog.device_settings.bsl_lens_field'), number(lens.work_area_mm) + mm)}
            {row(t('dialog.device_settings.offset') + offsetAxes, [lens.offset_x_mm, lens.offset_y_mm].map(number).join(' / ') + mm)}
            {row(t('toolbars.properties.rotation'), number(lens.rotation_deg) + '°')}
            {row(t('controller_choice.galvo_swap_xy'), toggle(lens.swap_xy))}
            {row(t('controller_choice.galvo_flip_x'), toggle(lens.reverse_x))}
            {row(t('controller_choice.galvo_flip_y'), toggle(lens.reverse_y))}
            {row(t('dialog.device_settings.bsl_setup_lens_correction'), lens.grid_sha256.slice(0, 12))}
          </>}
          {source.max_power_percent != null && row(t('dialog.device_settings.galvo_source_max_power'), number(source.max_power_percent))}
          {source.default_frequency_khz != null && row(t('dialog.device_settings.galvo_source_frequency_default'), number(source.default_frequency_khz))}
          {!!source.pulse_widths_ns?.length && row(t('dialog.preview.galvo_pulse_width'), source.pulse_widths_ns.map(number).join(', '))}
          {!!curve?.length && row(t('dialog.device_settings.bsl_setup_power_curve'), curve.map(number).join(' · ') + ' %')}
          {source.g3_mo_timing && row(moTiming, [source.g3_mo_timing.open_us, source.g3_mo_timing.close_us].map(number).join(' / '))}
        </dl>
        {onAlign && key && lens && aligned && !!side?.scanner_input && !!side.lens_map && <details>
          <summary>{t('dialog.device_settings.bsl_local_alignment')}</summary>
          <p className="text-hint">{t('dialog.device_settings.bsl_alignment_hint')}</p>
          {side.scanner_input?.rotateCenter && <NinePoints lens={lens} center={side.scanner_input.rotateCenter}
            apply={change => onAlign(key, change)} />}
          {alignmentFields.map(field => (
            <NumberInput key={field} commit="blur" value={aligned[field]} step={0.01}
              label={(field === 'rotation_deg' ? t('toolbars.properties.rotation') : t('dialog.device_settings.offset')) + alignmentUnits[field]}
              min={lens[field] - 2} max={lens[field] + 2}
              onChange={value => {
                const { offset_x_mm, offset_y_mm, rotation_deg } = aligned;
                const next = { offset_x_mm, offset_y_mm, rotation_deg, [field]: value };
                onAlign(key, next.offset_x_mm === lens.offset_x_mm && next.offset_y_mm === lens.offset_y_mm &&
                  next.rotation_deg === lens.rotation_deg ? undefined : next);
              }} />
          ))}
          {side.alignment && !isAlignmentWithinLimits(lens, side.alignment) && (
            <p role="alert" className="text-bb-warning-fg">{t('dialog.device_settings.bsl_alignment_hint')}</p>
          )}
          {side.alignment && <Button onClick={() => onAlign(key)}>{t('common.cancel')}</Button>}
        </details>}
      </section>;
    })}
    {profileId && <BslCalibration key={profileId} profileId={profileId} galvo={galvo} />}
    {profileId && <MachineTiming profileId={profileId} timing={timing} />}
    {!profileId && timing && <section className="space-y-1 border-t border-bb-border pt-1">
      <strong>{t('panels.sub_layer_stack.galvo_timing')}</strong>
      <dl className="space-y-1">
        {timing.jump_speed_mm_min != null && row(t('panels.sub_layer_stack.galvo_timing_jump_speed'), number(timing.jump_speed_mm_min / 60) + mmPerSecond)}
        {timing.jump_delay_short_us != null && row(t('panels.sub_layer_stack.galvo_timing_jump_delay'), number(timing.jump_delay_short_us) + us)}
        {timing.jump_delay_long_us != null && row(t('panels.sub_layer_stack.galvo_timing_long_jump_delay'), number(timing.jump_delay_long_us) + us)}
        {timing.jump_delay_long_distance_mm != null && row(t('panels.sub_layer_stack.galvo_timing_long_jump_distance'), number(timing.jump_delay_long_distance_mm) + mm)}
        {timing.laser_on_delay_us != null && row(t('panels.sub_layer_stack.galvo_timing_laser_on_delay'), number(timing.laser_on_delay_us) + us)}
        {timing.laser_off_delay_us != null && row(t('panels.sub_layer_stack.galvo_timing_laser_off_delay'), number(timing.laser_off_delay_us) + us)}
        {timing.polygon_delay_us != null && row(t('panels.sub_layer_stack.galvo_timing_corner_delay'), number(timing.polygon_delay_us) + us)}
      </dl>
    </section>}
  </details>;
}
