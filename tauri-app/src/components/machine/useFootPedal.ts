import { useEffect, useRef } from 'react';
import i18n from '../../i18n';
import { useFootPedalStore } from '../../stores/footPedalStore';
import { useMachineStore } from '../../stores/machineStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useProjectStore } from '../../stores/projectStore';
import { serialRangeDone } from '../../utils/variableText';

function aSerialIsDone(): boolean {
  return useProjectStore.getState().project?.objects.some((object) => (
    (object.data.type === 'text' || object.data.type === 'barcode')
    && object.data.variable_text
    && serialRangeDone(object.data.variable_text.source)
  )) ?? false;
}

function modalDialogOpen(): boolean {
  return !!document.querySelector(
    'dialog[open], [aria-modal="true"]:not([aria-labelledby="preview-generation-title"]), [role="alertdialog"]',
  );
}

/**
 * Listens for backend foot-pedal trigger events while armed in `ProductionRunBox`
 * and launches the next part through the Laser panel's guarded `handleStart`
 * path (preview -> preflight -> startJob -> production count & serial advance).
 *
 * Disarms automatically on a refused start, Emergency Stop, profile/project change, disconnect,
 * removal of `start_input_bit`, or panel unmount.
 */
export function useFootPedal(
  canStart: boolean,
  start: (valid: () => boolean) => Promise<boolean>,
): void {
  const armed = useFootPedalStore((s) => s.armed || s.armRequested);
  const unsafe = useMachineStore((s) =>
    s.sessionState === 'error' || s.sessionState === 'alarm' ||
    s.machineStatus?.run_state === 'alarm' || s.jobProgress?.state === 'failed',
  );
  const triggerNonce = useFootPedalStore((s) => s.triggerNonce);
  const stopCount = useMachineStore((s) => s.emergencyStopGeneration);
  const profileId = useMachineStore((s) => s.activeProfileId);
  const sessionState = useMachineStore((s) => s.sessionState);
  const hasStartPin = useMachineStore((s) => {
    const profile = s.activeProfileId
      ? s.profiles.find((p) => p.id === s.activeProfileId)
      : null;
    return profile?.galvo?.io?.start_input_bit != null;
  });
  const projectId = useProjectStore((s) => s.project?.metadata.project_id ?? null);
  const canStartRef = useRef(canStart);
  const startRef = useRef(start);
  const handledNonceRef = useRef(triggerNonce);
  useEffect(() => {
    canStartRef.current = canStart;
    startRef.current = start;
  });

  // Disarm on E-stop, profile switch, or project switch.
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    useFootPedalStore.getState().disarm();
  }, [stopCount, projectId, profileId]);

  // Disarm if disconnected or start_input_bit is removed.
  useEffect(() => {
    if (armed && (unsafe || sessionState === 'disconnected' || !hasStartPin)) {
      useFootPedalStore.getState().disarm();
    }
  }, [armed, sessionState, hasStartPin, unsafe]);

  // Disarm if the Laser panel unmounts while armed.
  useEffect(() => {
    return () => {
      useFootPedalStore.getState().disarm(true);
    };
  }, []);

  // Handle incoming foot-pedal trigger events while armed.
  useEffect(() => {
    if (triggerNonce === handledNonceRef.current) return;
    handledNonceRef.current = triggerNonce;
    if (!useFootPedalStore.getState().armed) return;

    const project = useProjectStore.getState().project;
    if (!project) return;
    if (
      project.production &&
      project.production.parts_wanted > 0 &&
      project.production.parts_done >= project.production.parts_wanted
    ) {
      useFootPedalStore.getState().disarm();
      useNotificationStore
        .getState()
        .push(i18n.t('notifications.galvo_foot_pedal_target_reached'), 'info');
      return;
    }
    if (aSerialIsDone()) {
      useFootPedalStore.getState().disarm();
      useNotificationStore
        .getState()
        .push(i18n.t('panels.machine.production.last_number_reached'), 'info');
      return;
    }
    if (modalDialogOpen() || !canStartRef.current) return;

    const valid = () => {
      const machine = useMachineStore.getState();
      return (
        useFootPedalStore.getState().armed &&
        machine.activeProfileId === profileId &&
        machine.sessionState === 'ready' &&
        machine.machineStatus?.run_state === 'idle' &&
        machine.capabilities?.can_run_job === true &&
        machine.bslFrame === null &&
        machine.activeJobPurpose !== 'frame' &&
        machine.emergencyStopGeneration === stopCount &&
        !modalDialogOpen() &&
        !aSerialIsDone()
      );
    };
    if (!valid()) return;

    // A refused start needs the operator's attention at the screen, so the
    // next press must not try again on its own.
    const refused = () => useFootPedalStore.getState().disarm(true);
    void startRef.current(valid).then((started) => {
      if (!started) refused();
    }, refused);
  }, [triggerNonce, profileId, stopCount]);
}
