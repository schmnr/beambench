import { useTranslation } from 'react-i18next';
import type { BslSetupDraft, GalvoProfileSettings } from '../../types/machine';

const mm = ' mm';
const mmPerSecond = ' mm/s';
const us = ' µs';
const moTiming = 'MO ↑ / ↓ (µs)';
const offsetAxes = ' X / Y';

type Props = { galvo: GalvoProfileSettings; area?: BslSetupDraft['area'] };

/** Inspect the actual draft or saved profile. Never synthesize missing values from defaults. */
export function BslParameters({ galvo, area }: Props) {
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
      const lens = source.kind === 'fiber' ? area?.red?.profile : source.kind === 'diode' ? area?.blue?.profile : undefined;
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
      </section>;
    })}
    {timing && <section className="space-y-1 border-t border-bb-border pt-1">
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
