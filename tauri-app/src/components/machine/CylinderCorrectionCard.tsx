import { useEffect, useId, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import { projectService } from '../../services/projectService';
import type { MachineProfile } from '../../types/machine';
import { estimatedMirrorDistanceMm, MIRROR_DISTANCE_MAX_MM, MIRROR_DISTANCE_MIN_MM } from '../../types/machine';
import type { CylinderCorrection, CylinderStatus, Project } from '../../types/project';
import {
  CYLINDER_DIAMETER_MAX_MM,
  CYLINDER_DIAMETER_MIN_MM,
  DEFAULT_CYLINDER_CORRECTION,
} from '../../types/project';
import type { DisplayUnit } from '../../utils/lengthUnits';
import {
  displayToMm,
  labelWithUnit,
  lengthStep,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { ToggleSwitch } from '../shared/ToggleSwitch';
import { G3_CARD, G3_CARD_TITLE } from './g3Ui';

const FIELD_WIDTH = 'w-24';
const AXES: CylinderCorrection['axis'][] = ['x', 'y'];
/** Slack when comparing a reach with its limit, as the planner allows. */
const REACH_SLACK_MM = 1e-6;

/** A length for a sentence: one decimal in mm, three in inches, with its unit. */
function lengthText(mm: number, unit: DisplayUnit, round: (value: number) => number = Math.round): string {
  const places = unit === 'inches' ? 3 : 1;
  const scale = 10 ** places;
  // A hair of slack, so a whole number is not pushed a step by rounding noise.
  const slack = round === Math.ceil ? -1e-6 : round === Math.floor ? 1e-6 : 0;
  const value = round(mmToDisplay(mm, unit) * scale + slack) / scale;
  return `${value.toFixed(places)} ${lengthUnitLabel(unit)}`;
}

/** A typed length back in mm, kept inside the allowed range. */
function clampedMm(value: number, unit: DisplayUnit, min: number, max: number): number {
  return Math.min(max, Math.max(min, displayToMm(value, unit)));
}

/**
 * Cylinder correction for a galvo laser: marking flat artwork on a round
 * object that stays still under the lens. The switch, diameter, axis and
 * ring checkbox are saved with the project; the mirror distance belongs to
 * the laser and is saved on its profile.
 */
export function CylinderCorrectionCard({ project, profile, displayUnit, disabled = false }: {
  project: Project;
  profile: MachineProfile;
  displayUnit: DisplayUnit;
  disabled?: boolean;
}) {
  const { t } = useTranslation();
  const noteId = useId();
  const setCylinderCorrection = useProjectStore((s) => s.setCylinderCorrection);
  const saveProfile = useMachineStore((s) => s.saveProfile);
  // A running frame is tied to the laser's settings as they were when it started.
  const framing = useMachineStore((s) => s.bslFrame !== null);
  const cylinder = project.cylinder_correction ?? DEFAULT_CYLINDER_CORRECTION;
  const galvo = profile.galvo;
  const [status, setStatus] = useState<CylinderStatus | null>(null);

  const { enabled, diameter_mm: diameter, axis, concave } = cylinder;
  const mirror = galvo?.mirror_distance_mm ?? null;
  const fieldWidth = galvo?.field_width_mm;
  const fieldHeight = galvo?.field_height_mm;
  const { objects, layers, workspace } = project;
  const { id: profileId, firmware_type: firmware } = profile;
  useEffect(() => {
    if (!enabled) {
      setStatus(null);
      return undefined;
    }
    let current = true;
    // The artwork moves while it is dragged: ask once it rests.
    const timer = window.setTimeout(() => {
      projectService.cylinderStatus()
        .then((next) => { if (current) setStatus(next); })
        .catch(() => { if (current) setStatus(null); });
    }, 150);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [enabled, diameter, axis, concave, mirror, fieldWidth, fieldHeight, objects, layers, workspace, profileId,
    firmware]);

  if (!galvo) return null;
  const update = (patch: Partial<CylinderCorrection>) => void setCylinderCorrection({ ...cylinder, ...patch });
  const unit = lengthUnitLabel(displayUnit);
  const tooWide = status?.reach_mm != null && status.reach_mm > status.reach_limit_mm + REACH_SLACK_MM;
  const title = t('panels.machine.laser.cylinder_title');

  return (
    <section className={G3_CARD} aria-label={title} data-testid="cylinder-correction">
      <div className="flex items-center justify-between gap-2">
        <h3 className={G3_CARD_TITLE}>{title}</h3>
        <ToggleSwitch role="switch" active={enabled} disabled={disabled} aria-label={title}
          describedBy={noteId} testId="cylinder-correction-switch"
          onClick={() => update({ enabled: !enabled })} />
      </div>
      {!enabled && (
        <p id={noteId} className="text-hint text-bb-text-muted">{t('panels.machine.laser.cylinder_off_hint')}</p>
      )}
      {enabled && (
        <div className="flex flex-col gap-1.5">
          <NumberInput commit="blur" wrapLabel
            label={labelWithUnit(t('panels.machine.laser.cylinder_diameter'), unit)}
            value={roundDisplayLength(mmToDisplay(diameter, displayUnit), displayUnit)}
            min={roundDisplayLength(mmToDisplay(CYLINDER_DIAMETER_MIN_MM, displayUnit), displayUnit)}
            max={roundDisplayLength(mmToDisplay(CYLINDER_DIAMETER_MAX_MM, displayUnit), displayUnit)}
            step={lengthStep(displayUnit, 1, 0.05)} disabled={disabled}
            inputWidthClassName={FIELD_WIDTH} testId="cylinder-diameter"
            onChange={(value) => update({
              diameter_mm: clampedMm(value, displayUnit, CYLINDER_DIAMETER_MIN_MM, CYLINDER_DIAMETER_MAX_MM),
            })} />
          <Select wrapLabel label={t('panels.machine.laser.cylinder_axis')} value={axis} disabled={disabled}
            testId="cylinder-axis"
            options={AXES.map((value) => ({ value, label: t(`panels.machine.laser.cylinder_axis_${value}`) }))}
            onChange={(value) => update({ axis: value === 'y' ? 'y' : 'x' })} />
          <Toggle label={t('panels.machine.laser.cylinder_concave')} checked={concave} disabled={disabled}
            testId="cylinder-concave" onChange={(checked) => update({ concave: checked })} />
          <NumberInput commit="blur" wrapLabel
            label={labelWithUnit(t('panels.machine.laser.cylinder_mirror_distance'), unit)}
            value={roundDisplayLength(mmToDisplay(mirror ?? estimatedMirrorDistanceMm(galvo), displayUnit), displayUnit)}
            min={roundDisplayLength(mmToDisplay(MIRROR_DISTANCE_MIN_MM, displayUnit), displayUnit)}
            max={roundDisplayLength(mmToDisplay(MIRROR_DISTANCE_MAX_MM, displayUnit), displayUnit)}
            step={lengthStep(displayUnit, 1, 0.05)} disabled={disabled || framing}
            inputWidthClassName={FIELD_WIDTH} testId="cylinder-mirror-distance"
            onChange={(value) => void saveProfile({
              ...profile,
              galvo: {
                ...galvo,
                mirror_distance_mm: clampedMm(value, displayUnit, MIRROR_DISTANCE_MIN_MM, MIRROR_DISTANCE_MAX_MM),
              },
            })} />
          <p className="text-hint text-bb-text-muted" data-testid="cylinder-mirror-hint">
            {mirror == null && `${t('panels.machine.laser.cylinder_mirror_estimated')} `}
            {t('panels.machine.laser.cylinder_mirror_hint')}
          </p>
          {status && (
            <p role="status" className="text-bb-text" data-testid="cylinder-usable-width">
              {t('panels.machine.laser.cylinder_usable_width', {
                width: lengthText(status.reach_limit_mm * 2, displayUnit),
              })}
            </p>
          )}
          {status?.reach_mm != null && (tooWide ? (
            <p role="alert" className="text-bb-warning-fg" data-testid="cylinder-too-wide">
              {t('panels.machine.laser.cylinder_too_wide', {
                // Up and down, so the two never read as the same number.
                reach: lengthText(status.reach_mm, displayUnit, Math.ceil),
                limit: lengthText(status.reach_limit_mm, displayUnit, Math.floor),
              })}
            </p>
          ) : status.focus_drop_mm != null && (
            <p className="text-bb-text-muted" data-testid="cylinder-out-of-focus">
              {t('panels.machine.laser.cylinder_out_of_focus', {
                drop: lengthText(status.focus_drop_mm, displayUnit),
              })}
            </p>
          ))}
          <p id={noteId} className="text-hint text-bb-text-muted">{t('panels.machine.laser.cylinder_note')}</p>
        </div>
      )}
    </section>
  );
}
