import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';

/**
 * A way around a serial connection that fails during detection: connect at
 * exactly the chosen port and speed, with nothing probed.
 *
 * What detection would have learned has to be chosen instead. The controller
 * type is picked here, and the power scale is the active machine profile's
 * maximum S value, which the user confirms. Nothing starts out chosen: a
 * wrong power scale could run every job at full power.
 */
export function ManualSerialConnection({
  portName,
  baudRate,
  disabled,
}: {
  portName: string;
  baudRate: number;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  const connectManually = useMachineStore((s) => s.connectManually);
  const loading = useMachineStore((s) => s.loading);
  const profile = useMachineStore((s) =>
    s.profiles.find((candidate) => candidate.id === s.activeProfileId),
  );
  const [controllerChosen, setControllerChosen] = useState(false);
  const [powerConfirmed, setPowerConfirmed] = useState(false);
  const maxPower = profile?.s_value_max;

  // A confirmation belongs to one profile and one value.
  useEffect(() => {
    setPowerConfirmed(false);
  }, [profile?.id, maxPower]);

  const canConnect =
    !disabled &&
    !loading &&
    portName !== '' &&
    profile !== undefined &&
    maxPower !== undefined &&
    controllerChosen &&
    powerConfirmed;

  return (
    <details className="rounded border border-bb-border px-3 py-2 text-xs text-bb-text">
      <summary className="cursor-pointer font-medium">{t('controller_choice.manual.title')}</summary>
      <div className="mt-2 flex flex-col gap-2">
        <p className="text-bb-text-muted">
          {t('controller_choice.manual.intro', {
            port: portName || t('common.unknown'),
            baud: baudRate,
          })}
        </p>

        <fieldset className="flex flex-col gap-1">
          <legend className="font-medium">{t('controller_choice.manual.controller_label')}</legend>
          <label className="flex items-center gap-2">
            <input
              type="radio"
              name="manual-serial-controller"
              checked={controllerChosen}
              disabled={disabled}
              onChange={() => setControllerChosen(true)}
              className="accent-bb-accent"
            />
            <span>{t('controller_choice.manual.controller_grbl')}</span>
          </label>
        </fieldset>

        {profile && maxPower !== undefined ? (
          <>
            <p className="text-bb-text-muted">
              {t('controller_choice.manual.power_explainer', {
                max: maxPower,
                profile: profile.name,
              })}
            </p>
            <label className="flex items-start gap-2">
              <input
                type="checkbox"
                checked={powerConfirmed}
                disabled={disabled}
                onChange={(event) => setPowerConfirmed(event.target.checked)}
                className="mt-0.5 accent-bb-accent"
              />
              <span>
                {t('controller_choice.manual.power_confirm', {
                  max: maxPower,
                  profile: profile.name,
                })}
              </span>
            </label>
          </>
        ) : (
          <p role="alert" className="text-bb-warning-fg">
            {t('controller_choice.manual.needs_profile')}
          </p>
        )}

        <p className="text-bb-text-muted">{t('controller_choice.manual.safety_note')}</p>

        <button
          type="button"
          disabled={!canConnect}
          onClick={() => {
            if (maxPower !== undefined) void connectManually(portName, baudRate, maxPower);
          }}
          className="w-full rounded border border-bb-border bg-bb-bg px-3 py-1.5 text-xs text-bb-text hover:bg-bb-accent-hover hover:text-bb-on-accent disabled:cursor-not-allowed disabled:opacity-60"
        >
          {t('controller_choice.manual.connect')}
        </button>
      </div>
    </details>
  );
}
