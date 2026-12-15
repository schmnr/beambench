import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { RotateCcw } from '../../icons';
import type { GalvoEntrySettings, GalvoTiming } from '../../types/project';
import type { DisplayUnit } from '../../utils/lengthUnits';
import { displayToMm, labelWithUnit, lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import type { SpeedTimeUnit } from '../../utils/speedUnits';
import { displaySpeedToMmMin, speedInputValue, speedStepForUnit, speedUnitLabel } from '../../utils/speedUnits';
import { IconButton } from '../shared/IconButton';
import { NumberInput } from '../shared/NumberInput';
import { Section } from '../shared/Panel';
import { CUT_BLOCK_SECTION_CLASS } from '../shared/panelAppearance';

interface Props {
  /** The machine's own timing. Missing values are the built-in ones. */
  machineTiming?: Partial<GalvoTiming> | null;
  settings?: GalvoEntrySettings | null;
  onChange: (settings: GalvoEntrySettings) => void;
  /** This controller refuses a laser on delay below zero and has no end delay. */
  bsl?: boolean;
  /** Offer a wait before and after the sub-layer. */
  waits?: boolean;
  fieldWidthClassName?: string;
  displayUnit?: DisplayUnit;
  speedTimeUnit?: SpeedTimeUnit;
}

/** The built-in timing, matching the planner's. */
export const DEFAULT_GALVO_TIMING: GalvoTiming = {
  jump_speed_mm_min: 120_000,
  jump_delay_short_us: 8,
  jump_delay_long_us: 200,
  jump_delay_long_distance_mm: 10,
  laser_on_delay_us: 100,
  laser_off_delay_us: 100,
  mark_end_delay_us: 300,
  stroke_end_delay_us: 0,
  polygon_delay_us: 100,
};

const TIMING_KEYS = Object.keys(DEFAULT_GALVO_TIMING) as (keyof GalvoTiming)[];
const JUMP_SPEED_MM_MIN = { min: 3_000, max: 1_200_000 };
const DELAY_US_MAX = 10_000;
const LONG_JUMP_MM_MAX = 500;
const MICROSECONDS = 'µs';
const SECONDS = 's';
/** Matches the planner's limit. */
export const GALVO_WAIT_MAX_S = 60;

type DelayKey = 'jump_delay_short_us' | 'jump_delay_long_us' | 'laser_on_delay_us' | 'laser_off_delay_us' | 'stroke_end_delay_us' | 'polygon_delay_us';

/**
 * Jump speed and the delays around each mark, for one sub-layer. Folded
 * until opened. A sub-layer nobody has changed stores nothing and follows
 * the machine's timing.
 */
export function GalvoTimingFields({
  machineTiming, settings, onChange, bsl = false, waits = false, fieldWidthClassName, displayUnit = 'mm', speedTimeUnit = 'minutes',
}: Props) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const machine: GalvoTiming = { ...DEFAULT_GALVO_TIMING, ...machineTiming };
  // As when the job is planned: a value missing from the sub-layer's own
  // timing is the built-in one.
  const shown: GalvoTiming = settings?.timing ? { ...DEFAULT_GALVO_TIMING, ...settings.timing } : machine;
  const waitBefore = settings?.wait_before_s ?? 0;
  const waitAfter = settings?.wait_after_s ?? 0;
  const changed = TIMING_KEYS.some(key => shown[key] !== machine[key]) || waitBefore > 0 || waitAfter > 0;

  const set = (change: Partial<GalvoTiming>) => {
    const next = { ...shown, ...change };
    const same = TIMING_KEYS.every(key => next[key] === machine[key]);
    onChange({ ...settings, timing: same ? null : next });
  };

  const delay = (key: DelayKey, label: string, step: number, min = 0) => (
    <NumberInput commit="blur" wrapLabel
      label={labelWithUnit(label, MICROSECONDS)}
      value={shown[key]}
      min={min} max={DELAY_US_MAX} step={step}
      inputWidthClassName={fieldWidthClassName}
      // The project stores whole microseconds.
      onChange={value => set({ [key]: Math.round(value) })} />
  );

  const wait = (key: 'wait_before_s' | 'wait_after_s', label: string, value: number) => (
    <NumberInput commit="blur" wrapLabel
      label={labelWithUnit(label, SECONDS)}
      value={value}
      min={0} max={GALVO_WAIT_MAX_S} step={0.1}
      inputWidthClassName={fieldWidthClassName}
      // No wait is stored as nothing, so an untouched sub-layer stays as it was.
      onChange={seconds => {
        const held = Math.max(0, Math.min(GALVO_WAIT_MAX_S, Math.round(seconds * 1000) / 1000));
        onChange({ ...settings, [key]: held > 0 ? held : null });
      }} />
  );

  const waitBeforeInput = wait('wait_before_s', t('panels.sub_layer_stack.galvo_wait_before'), waitBefore);
  const waitAfterInput = wait('wait_after_s', t('panels.sub_layer_stack.galvo_wait_after'), waitAfter);
  const jumpDelay = delay('jump_delay_short_us', t('panels.sub_layer_stack.galvo_timing_jump_delay'), 1);
  const longJumpDelay = delay('jump_delay_long_us', t('panels.sub_layer_stack.galvo_timing_long_jump_delay'), 10);
  const laserOnDelay = delay('laser_on_delay_us', t('panels.sub_layer_stack.galvo_timing_laser_on_delay'), 10, bsl ? 0 : -DELAY_US_MAX);
  const laserOffDelay = delay('laser_off_delay_us', t('panels.sub_layer_stack.galvo_timing_laser_off_delay'), 10);
  const endDelay = delay('stroke_end_delay_us', t('panels.sub_layer_stack.galvo_timing_end_delay'), 10);
  const cornerDelay = delay('polygon_delay_us', t('panels.sub_layer_stack.galvo_timing_corner_delay'), 10);

  const minJumpSpeed = speedInputValue(JUMP_SPEED_MM_MIN.min, displayUnit, speedTimeUnit);
  const maxJumpSpeed = speedInputValue(JUMP_SPEED_MM_MIN.max, displayUnit, speedTimeUnit);

  return (
    <Section
      title={t(changed ? 'panels.sub_layer_stack.galvo_timing_changed' : 'panels.sub_layer_stack.galvo_timing')}
      headingLevel={5}
      className={CUT_BLOCK_SECTION_CLASS}
      testId="galvo-timing"
      expanded={expanded}
      onToggleExpanded={() => setExpanded(open => !open)}
      actions={changed ? (
        <IconButton
          size="xs"
          icon={<RotateCcw size={16} />}
          label={t('panels.sub_layer_stack.galvo_timing_reset')}
          onClick={() => onChange({
            ...settings,
            timing: null,
            ...(waitBefore > 0 ? { wait_before_s: null } : {}),
            ...(waitAfter > 0 ? { wait_after_s: null } : {}),
          })}
        />
      ) : undefined}
    >
      <NumberInput commit="blur" wrapLabel
        label={labelWithUnit(t('panels.sub_layer_stack.galvo_timing_jump_speed'), speedUnitLabel(displayUnit, speedTimeUnit))}
        value={speedInputValue(shown.jump_speed_mm_min, displayUnit, speedTimeUnit)}
        min={minJumpSpeed} max={maxJumpSpeed}
        step={speedStepForUnit(displayUnit, speedTimeUnit)}
        inputWidthClassName={fieldWidthClassName}
        onChange={speed => {
          // The shown limits are rounded in inch units. Keep the limits
          // themselves exact and hold every edit inside them.
          const limit = speed >= maxJumpSpeed ? JUMP_SPEED_MM_MIN.max : speed <= minJumpSpeed ? JUMP_SPEED_MM_MIN.min : null;
          set({ jump_speed_mm_min: limit ?? Math.max(JUMP_SPEED_MM_MIN.min,
            Math.min(JUMP_SPEED_MM_MIN.max, displaySpeedToMmMin(speed, displayUnit, speedTimeUnit))) });
        }} />
      {jumpDelay}
      {longJumpDelay}
      <NumberInput commit="blur" wrapLabel
        label={labelWithUnit(t('panels.sub_layer_stack.galvo_timing_long_jump_distance'), lengthUnitLabel(displayUnit))}
        value={roundDisplayLength(mmToDisplay(shown.jump_delay_long_distance_mm, displayUnit), displayUnit)}
        min={0} max={mmToDisplay(LONG_JUMP_MM_MAX, displayUnit)}
        step={displayUnit === 'inches' ? 0.05 : 1}
        inputWidthClassName={fieldWidthClassName}
        onChange={value => set({ jump_delay_long_distance_mm: displayToMm(value, displayUnit) })} />
      {laserOnDelay}
      {laserOffDelay}
      {/* A value saved in the project stays visible on any machine. */}
      {(!bsl || shown.stroke_end_delay_us > 0) && endDelay}
      {cornerDelay}
      <span className="text-hint text-bb-text-muted">{t('panels.sub_layer_stack.galvo_timing_hint')}</span>
      {/* A wait saved in the project stays visible on any machine. */}
      {(waits || waitBefore > 0 || waitAfter > 0) && (
        <>
          {waitBeforeInput}
          {waitAfterInput}
          <span className="text-hint text-bb-text-muted">{t('panels.sub_layer_stack.galvo_wait_hint')}</span>
        </>
      )}
    </Section>
  );
}
