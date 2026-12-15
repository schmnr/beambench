import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { executeAppCommand } from '../../commands/appCommands';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import { variableTextService } from '../../services/variableTextService';
import { useProjectStore } from '../../stores/projectStore';
import type { VariableTextConfig } from '../../types/variableText';
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';
import { ToggleSwitch } from '../shared/ToggleSwitch';

/** The most parts a project can ask for. Mirrors `PARTS_WANTED_MAX` in the core crate. */
export const PARTS_WANTED_MAX = 1_000_000;

/**
 * What the next job engraves for the first text that advances after each
 * completed job, for example "SN-0042". Empty when no text advances.
 */
function useNextSerialText(): { objectId: string; text: string } | null {
  const objectId = useProjectStore((s) => s.project?.objects.find((object) => (
    object.data.type === 'text' && object.data.variable_text?.source.autoAdvance === true
  ))?.id ?? null);
  // The setup is taken by reference: the store replaces it only when it
  // changes, so nothing is compared or copied while the user drags or selects.
  const config = useProjectStore((s) => {
    const object = objectId ? s.project?.objects.find((entry) => entry.id === objectId) : undefined;
    return object?.data.type === 'text' ? object.data.variable_text ?? null : null;
  });
  const [resolved, setResolved] = useState<{ config: VariableTextConfig; text: string } | null>(null);

  useEffect(() => {
    if (!objectId || !config) return;
    let active = true;
    void variableTextService
      .resolveVariableText(objectId, config, 0)
      .then((text) => { if (active) setResolved({ config, text }); })
      .catch(() => { if (active) setResolved(null); });
    return () => { active = false; };
  }, [objectId, config]);

  return objectId && config && resolved?.config === config && resolved.text
    ? { objectId, text: resolved.text }
    : null;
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
  const nextSerial = useNextSerialText();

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
        </>
      )}
      {nextSerial && (
        <Button
          tone="quiet"
          className="justify-start break-words text-left"
          data-testid="next-serial"
          disabled={disabled}
          onClick={() => {
            // Opens Personalize Text for this text, where the number is set.
            useProjectStore.getState().selectObjects([nextSerial.objectId]);
            void executeAppCommand(APP_COMMANDS.TOOLS_PERSONALIZE_TEXT);
          }}
        >
          {t('panels.machine.production.next_value', { text: nextSerial.text })}
        </Button>
      )}
    </div>
  );
}
