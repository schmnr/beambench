import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { machineService } from '../../services/machineService';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import { Flame, Gauge, Minus, Plus, RotateCcw } from '../../icons';
import { IconButton } from '../shared/IconButton';
import { Section } from '../shared/Panel';
import { centeredTrackBackground, RANGE_THUMB_PX } from '../shared/RangeInput';
import {
  clampOverride,
  createOverrideDriver,
  OVERRIDE_MAX,
  OVERRIDE_MIN,
  OVERRIDE_NORMAL,
  type SendOverride,
} from './overrideDriver';

type OverrideField = 'feed_override' | 'spindle_override';

/** A drag this close to 100% lands on it. */
const SNAP = 3;
const HOLD_DELAY_MS = 400;
const HOLD_REPEAT_MS = 80;
const NORMAL_AT = (OVERRIDE_NORMAL - OVERRIDE_MIN) / (OVERRIDE_MAX - OVERRIDE_MIN);

function reportedOverride(field: OverrideField): number {
  return useMachineStore.getState().machineStatus?.[field] ?? OVERRIDE_NORMAL;
}

/** The value to show, and a way to move the laser to a new one. */
function useOverride(field: OverrideField, send: SendOverride) {
  const reported = useMachineStore((s) => s.machineStatus?.[field] ?? OVERRIDE_NORMAL);
  const [target, setTarget] = useState<number | null>(null);
  const driver = useRef<ReturnType<typeof createOverrideDriver> | null>(null);

  useEffect(() => {
    const current = createOverrideDriver({
      send,
      read: () => reportedOverride(field),
      onReading: (listener) => useMachineStore.subscribe((state, previous) => {
        if (state.machineStatus !== previous.machineStatus) listener();
      }),
      onTarget: setTarget,
      finishAfterClose: () => {
        const job = useMachineStore.getState().jobProgress?.state;
        return job === 'running' || job === 'paused';
      },
      onError: (e) => useNotificationStore.getState().push(wrapBackendError(String(e)), 'error'),
    });
    driver.current = current;
    return () => current.close();
  }, [field, send]);

  return { value: target ?? reported, moveTo: (percent: number) => driver.current?.moveTo(percent) };
}

/** One click is 1%. Holding it keeps going. */
function StepButton({ label, icon, disabled, onStep }: {
  label: string;
  icon: ReactNode;
  disabled: boolean;
  onStep: () => void;
}) {
  const step = useRef(onStep);
  useEffect(() => { step.current = onStep; });
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const release = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };
  // A button that turns off at the end of the range gets no pointer events to release it.
  useEffect(() => { if (disabled) release(); }, [disabled]);
  useEffect(() => release, []);

  const repeat = () => {
    step.current();
    timer.current = setTimeout(repeat, HOLD_REPEAT_MS);
  };

  return (
    <span
      className="inline-flex"
      onPointerDown={(event) => {
        if (disabled || event.button > 0) return;
        release();
        step.current();
        timer.current = setTimeout(repeat, HOLD_DELAY_MS);
      }}
      onPointerUp={release}
      onPointerLeave={release}
      onPointerCancel={release}
    >
      {/* The pointer has already stepped by the time it clicks. Only the keyboard clicks without one. */}
      <IconButton
        size="header"
        label={label}
        icon={icon}
        disabled={disabled}
        onClick={(event) => { if (event?.detail === 0) step.current(); }}
      />
    </span>
  );
}

function OverrideRow({ label, icon, field, send }: {
  label: string;
  icon: ReactNode;
  field: OverrideField;
  send: SendOverride;
}) {
  const { t } = useTranslation();
  const { value, moveTo } = useOverride(field, send);
  // The laser follows when the slider is let go, so a slip on the way there never reaches it.
  const [drag, setDrag] = useState<number | null>(null);
  const pointer = useRef(false);
  const shown = drag ?? value;
  const changed = shown !== OVERRIDE_NORMAL;

  const cancel = () => {
    pointer.current = false;
    setDrag(null);
  };
  const commit = () => {
    pointer.current = false;
    if (drag === null) return;
    setDrag(null);
    if (drag !== value) moveTo(drag);
  };

  return (
    <div role="group" aria-label={label} className="contents">
      <span className={`flex items-center gap-1.5 whitespace-nowrap ${changed ? 'text-bb-text' : 'text-bb-text-soft'}`}>
        <span className={changed ? 'text-bb-accent' : 'text-bb-text-muted'}>{icon}</span>
        {label}
      </span>
      <div className="flex min-w-0 items-center gap-1">
        <StepButton
          label="-1%"
          icon={<Minus size={16} aria-hidden />}
          disabled={shown <= OVERRIDE_MIN}
          onStep={() => moveTo(shown - 1)}
        />
        <div className="relative flex h-6 min-w-0 flex-1 items-center">
          <span
            aria-hidden
            className="absolute h-3 w-0.5 -translate-x-1/2 rounded-full bg-bb-control-border"
            style={{ left: `calc(${RANGE_THUMB_PX / 2}px + (100% - ${RANGE_THUMB_PX}px) * ${NORMAL_AT})` }}
          />
          <input type="range"
            aria-label={label}
            aria-valuetext={`${shown}%`}
            min={OVERRIDE_MIN}
            max={OVERRIDE_MAX}
            step={1}
            value={shown}
            onPointerDown={() => { pointer.current = true; }}
            onChange={(event) => {
              const next = clampOverride(Number(event.target.value));
              // Only a drag snaps. The arrow keys must be able to leave 100%.
              setDrag(pointer.current && Math.abs(next - OVERRIDE_NORMAL) <= SNAP ? OVERRIDE_NORMAL : next);
            }}
            onPointerUp={commit}
            onPointerCancel={cancel}
            onKeyUp={commit}
            onBlur={() => { if (pointer.current) cancel(); else commit(); }}
            className="bb-range relative w-full"
            style={{ background: centeredTrackBackground(shown, OVERRIDE_MIN, OVERRIDE_MAX, OVERRIDE_NORMAL) }}
          />
        </div>
        <StepButton
          label="+1%"
          icon={<Plus size={16} aria-hidden />}
          disabled={shown >= OVERRIDE_MAX}
          onStep={() => moveTo(shown + 1)}
        />
      </div>
      <span className={`min-w-9 text-right tabular-nums ${changed ? 'text-bb-accent' : 'text-bb-text'}`}>
        {shown}%
      </span>
      <span className={`inline-flex ${changed ? '' : 'invisible'}`}>
        <IconButton
          size="header"
          label={t('panels.machine.overrides.reset_to_100')}
          icon={<RotateCcw size={16} aria-hidden />}
          onClick={() => { setDrag(null); moveTo(OVERRIDE_NORMAL); }}
        />
      </span>
    </div>
  );
}

const FEED: OverrideField = 'feed_override';
const POWER: OverrideField = 'spindle_override';
const sendFeed: SendOverride = (action) => machineService.setFeedOverride(action);
const sendPower: SendOverride = (action) => machineService.setSpindleOverride(action);

export function OverrideControls() {
  const { t } = useTranslation();
  return (
    <Section title={t('panels.machine.overrides.title')}>
      <div className="grid grid-cols-[max-content_minmax(0,1fr)_max-content_max-content] items-center gap-x-1.5 gap-y-1">
        <OverrideRow
          label={t('panels.machine.overrides.feed')}
          icon={<Gauge size={16} aria-hidden />}
          field={FEED}
          send={sendFeed}
        />
        <OverrideRow
          label={t('panels.machine.overrides.power')}
          icon={<Flame size={16} aria-hidden />}
          field={POWER}
          send={sendPower}
        />
      </div>
    </Section>
  );
}
