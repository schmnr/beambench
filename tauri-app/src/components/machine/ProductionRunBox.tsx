import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { openSerialSetup } from '../../commands/appCommands';
import { variableTextService } from '../../services/variableTextService';
import { AUTO_START_MAX_SECS, AUTO_START_MIN_SECS, useAutoStartStore } from '../../stores/autoStartStore';
import { useFootPedalStore } from '../../stores/footPedalStore';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import type { ObjectData } from '../../types/project';
import type { VariableTextConfig } from '../../types/variableText';
import { batchTime, formatClock } from '../../utils/batchTime';
import { serialRangeDone } from '../../utils/variableText';
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';
import { ToggleSwitch } from '../shared/ToggleSwitch';

/** The most parts a project can ask for. Mirrors `PARTS_WANTED_MAX` in the core crate. */
export const PARTS_WANTED_MAX = 1_000_000;

/** The setup of a text or barcode whose number advances after each completed job. */
function advancingSetup(data: ObjectData): VariableTextConfig | null {
  if (data.type !== 'text' && data.type !== 'barcode') return null;
  return data.variable_text?.source.autoAdvance === true ? data.variable_text : null;
}

interface NextSerial {
  objectId: string;
  kind: 'text' | 'barcode';
  /** What the next job engraves, for example "SN-0042". */
  text: string;
  /** The number has passed its last value: no job engraves it any more. */
  done: boolean;
}

/**
 * The first text or barcode that advances after each completed job, and what
 * the next job engraves for it. Null when nothing advances.
 */
function useNextSerial(): NextSerial | null {
  const objectId = useProjectStore((s) => s.project?.objects.find((object) => (
    advancingSetup(object.data) !== null
  ))?.id ?? null);
  // The setup is taken by reference: the store replaces it only when it
  // changes, so nothing is compared or copied while the user drags or selects.
  const config = useProjectStore((s) => {
    const object = objectId ? s.project?.objects.find((entry) => entry.id === objectId) : undefined;
    return object ? advancingSetup(object.data) : null;
  });
  // A barcode carries its current value as its data.
  const barcodeData = useProjectStore((s) => {
    const object = objectId ? s.project?.objects.find((entry) => entry.id === objectId) : undefined;
    return object?.data.type === 'barcode' ? object.data.data : null;
  });
  const [resolved, setResolved] = useState<{ config: VariableTextConfig; text: string } | null>(null);

  useEffect(() => {
    if (!objectId || !config || barcodeData !== null) return;
    let active = true;
    void variableTextService
      .resolveVariableText(objectId, config, 0)
      .then((text) => { if (active) setResolved({ config, text }); })
      .catch(() => { if (active) setResolved(null); });
    return () => { active = false; };
  }, [objectId, config, barcodeData]);

  if (!objectId || !config) return null;
  const text = barcodeData ?? (resolved?.config === config ? resolved.text : '');
  if (!text) return null;
  return {
    objectId,
    kind: barcodeData !== null ? 'barcode' : 'text',
    text,
    done: serialRangeDone(config.source),
  };
}

/** Laser time of the batch so far and, with a target, the time still to come. */
function BatchTimeLine() {
  const { t } = useTranslation();
  const production = useProjectStore((s) => s.project?.production ?? null);
  const jobProgress = useMachineStore((s) => s.jobProgress);
  // The wait before each part that starts by itself is part of the time left.
  const waitSecs = useAutoStartStore((s) => (s.enabled ? s.delaySecs : 0));
  const time = production ? batchTime(production, jobProgress, waitSecs) : null;
  if (!time) return null;
  return (
    <p className="text-hint text-bb-text-muted tabular-nums" role="status" data-testid="batch-time">
      {time.remainingSecs === null
        ? t('panels.machine.production.laser_time', { elapsed: formatClock(time.elapsedSecs) })
        : t('panels.machine.production.laser_time_left', {
          elapsed: formatClock(time.elapsedSecs),
          remaining: formatClock(time.remainingSecs),
        })}
    </p>
  );
}

/**
 * The switch that lets the next part start by itself after a wait. It is not
 * saved: it is off after every app start and for every other project.
 */
function AutoStartControls({ wanted }: { wanted: number }) {
  const { t } = useTranslation();
  const enabled = useAutoStartStore((s) => s.enabled);
  const delaySecs = useAutoStartStore((s) => s.delaySecs);
  const setEnabled = useAutoStartStore((s) => s.setEnabled);
  const setDelaySecs = useAutoStartStore((s) => s.setDelaySecs);
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <span className="text-label text-bb-text">
          {t('panels.machine.production.auto_start')}
        </span>
        <ToggleSwitch
          role="switch"
          testId="auto-start-switch"
          aria-label={t('panels.machine.production.auto_start')}
          active={enabled}
          // Switching it off is always possible, also while a job runs.
          disabled={!enabled && wanted === 0}
          onClick={() => setEnabled(!enabled)}
        />
      </div>
      {!enabled && wanted === 0 && (
        <p className="text-hint text-bb-text-muted">
          {t('panels.machine.production.auto_start_needs_target', {
            field: t('panels.machine.production.parts_wanted'),
          })}
        </p>
      )}
      {enabled && (
        <>
          <NumberInput
            label={t('panels.machine.production.auto_start_wait')}
            testId="auto-start-wait"
            value={delaySecs}
            min={AUTO_START_MIN_SECS}
            max={AUTO_START_MAX_SECS}
            step={1}
            commit="blur"
            onChange={setDelaySecs}
          />
          <p className="text-hint text-bb-warning-fg" role="note" data-testid="auto-start-warning">
            {t('panels.machine.production.auto_start_warning')}
          </p>
        </>
      )}
    </>
  );
}

/**
 * Arms the galvo foot pedal so pressing the pedal triggers the next part
 * through the Laser panel's guarded Start path. Shown only on galvo profiles
 * when a `start_input_bit` is configured.
 */
function FootPedalControls({ disabled }: { disabled: boolean }) {
  const { t } = useTranslation();
  const activeProfile = useMachineStore((s) => (
    s.activeProfileId ? s.profiles.find((p) => p.id === s.activeProfileId) ?? null : null
  ));
  const sessionState = useMachineStore((s) => s.sessionState);
  const armed = useFootPedalStore((s) => s.armed);
  const busy = useFootPedalStore((s) => s.busy);
  const setArmed = useFootPedalStore((s) => s.setArmed);

  const startBit = activeProfile?.galvo?.io?.start_input_bit;
  if (!activeProfile?.galvo || startBit == null) return null;

  const canArm = sessionState === 'ready' && !disabled;
  const requireFullPulse = activeProfile.galvo.io?.require_full_pulse === true;

  return (
    <div className="flex flex-col gap-1" data-testid="foot-pedal-controls">
      <div className="flex items-center justify-between gap-2">
        <span className="text-label text-bb-text">
          {t('panels.machine.production.arm_foot_pedal')}
        </span>
        <ToggleSwitch
          role="switch"
          testId="arm-foot-pedal-switch"
          aria-label={t('panels.machine.production.arm_foot_pedal')}
          active={armed}
          // Disarming is always allowed, even while a job is running.
          disabled={busy || (!armed && !canArm)}
          onClick={() => void setArmed(!armed)}
        />
      </div>
      {armed && (
        <p className="text-hint text-bb-warning-fg" role="status" data-testid="foot-pedal-armed-status">
          {t(
            requireFullPulse
              ? 'panels.machine.production.foot_pedal_armed_full_pulse'
              : 'panels.machine.production.foot_pedal_armed_edge',
            { n: startBit + 1 },
          )}
        </p>
      )}
    </div>
  );
}

/**
 * Parts counting for production work: a switch, the parts finished so far, the
 * number wanted and a reset. A part is one job that ran to its end. With the
 * switch off the project is saved exactly as before.
 */
export function ProductionRunBox({ disabled = false }: { disabled?: boolean }) {
  const { t } = useTranslation();
  const hasProject = useProjectStore((s) => s.project !== null);
  const production = useProjectStore((s) => s.project?.production ?? null);
  const setProductionRun = useProjectStore((s) => s.setProductionRun);
  const resetPartsDone = useProjectStore((s) => s.resetPartsDone);
  const nextSerial = useNextSerial();

  if (!hasProject) return null;

  const wanted = production?.parts_wanted ?? 0;

  return (
    <div className="flex flex-col gap-1.5" data-testid="production-run">
      <div className="flex items-center justify-between gap-2">
        <span className="text-label text-bb-text">
          {t('panels.machine.production.count_parts')}
        </span>
        <ToggleSwitch
          role="switch"
          testId="count-parts-switch"
          aria-label={t('panels.machine.production.count_parts')}
          active={production !== null}
          disabled={disabled}
          onClick={() => void setProductionRun(production === null, wanted)}
        />
      </div>
      {production && (
        <>
          <div className="flex items-center justify-between gap-2" role="status">
            <span className="text-label text-bb-text-muted">
              {t('panels.machine.production.parts_done')}
            </span>
            <span className="flex items-center gap-2">
              <strong className="text-label font-medium text-bb-text tabular-nums" data-testid="parts-done">
                {production.parts_done}
              </strong>
              <Button
                data-testid="reset-parts-done"
                disabled={disabled || production.parts_done === 0}
                onClick={() => void resetPartsDone()}
              >
                {t('panels.machine.production.reset')}
              </Button>
            </span>
          </div>
          <NumberInput
            label={t('panels.machine.production.parts_wanted')}
            testId="parts-wanted"
            value={wanted}
            min={0}
            max={PARTS_WANTED_MAX}
            step={1}
            commit="blur"
            disabled={disabled}
            onChange={(value) => void setProductionRun(true, Math.round(value))}
          />
          {wanted === 0 && (
            <p className="text-hint text-bb-text-muted">
              {t('panels.machine.production.no_target_hint')}
            </p>
          )}
          <BatchTimeLine />
          <AutoStartControls wanted={wanted} />
        </>
      )}
      <FootPedalControls disabled={disabled} />
      {nextSerial && (
        <Button
          tone="quiet"
          className="justify-start break-words text-left"
          data-testid="next-serial"
          disabled={disabled}
          // Opens the dialog where this number is set: Personalize Text for a
          // text, the Barcode dialog for a barcode.
          onClick={() => void openSerialSetup(nextSerial.objectId)}
        >
          {nextSerial.done
            ? t('panels.machine.production.last_number_reached')
            : t('panels.machine.production.next_value', { text: nextSerial.text })}
        </Button>
      )}
    </div>
  );
}
