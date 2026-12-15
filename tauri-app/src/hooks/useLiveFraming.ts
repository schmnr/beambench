import { useEffect, useRef } from 'react';
import i18n from '../i18n';
import { backendErrorMessage, localizeBackendMessage } from '../i18n/errors';
import { machineService } from '../services/machineService';
import { useMachineStore, type FramedInputs } from '../stores/machineStore';
import { useProjectStore } from '../stores/projectStore';
import { useUiStore } from '../stores/uiStore';

/** How long the artwork must rest before the frame is asked to follow it. */
export const LIVE_FRAME_SETTLE_MS = 150;

function sameSelection(a: string[] | null, b: string[] | null) {
  return a === b || (!!a && !!b && a.length === b.length && a.every((id, index) => id === b[index]));
}

/**
 * While a galvo frame is running, have its outline follow the artwork: a
 * nudge, a resize, another frame shape or another selection reaches the positioning light
 * without stopping the frame. An outline the laser cannot trace leaves the
 * frame as it is and says why. Opening another project stops the frame.
 *
 * Mounted once for the app, so the frame is followed whichever panels are open.
 */
export function useLiveFraming() {
  const project = useProjectStore((s) => s.project);
  const mode = useMachineStore((s) => s.frameMode);
  const speed = useUiStore((s) => s.moveWindowJogFeedRateMmMin);
  const selectedOnly = useMachineStore((s) => s.frameSelectedOnly);
  const selectedIds = useProjectStore((s) => s.selectedObjectIds);
  // Only what Selection only frames is watched: a click on the canvas does
  // not disturb a frame of the whole job.
  const selection = selectedOnly ? selectedIds : null;
  const bslFrame = useMachineStore((s) => s.bslFrame);
  const lapFrame = useMachineStore((s) => {
    const frame = s.jobProgress?.continuous_frame;
    const jcz = s.controllerSelection.mode === 'known_driver' && s.controllerSelection.driver === 'jcz_galvo';
    return jcz && frame && !frame.finishing ? frame.id : null;
  });
  const frameKey = bslFrame ? `bsl:${bslFrame.id}` : lapFrame ? `jcz:${lapFrame}` : null;
  const sequence = useRef(0);

  useEffect(() => {
    const machine = useMachineStore.getState();
    const framed = machine.framed;
    if (!frameKey || framed?.frameId !== (bslFrame?.id ?? lapFrame)) return;
    if ((project?.metadata.project_id ?? null) !== framed.projectId) {
      // The outline of a project that is no longer open is not left running.
      if (bslFrame) void machine.emergencyStop(i18n.t('panels.machine.laser.framing_stopped'));
      else if (lapFrame) void machine.finishFraming(lapFrame);
      return;
    }
    // The BSL driver frames at its own speed.
    const wanted: FramedInputs = {
      ...framed,
      project,
      mode,
      selection: selection && [...selection],
      speed: bslFrame ? framed.speed : speed,
    };
    if (framed.project === wanted.project && framed.mode === wanted.mode &&
      framed.speed === wanted.speed && sameSelection(framed.selection, wanted.selection)) {
      return;
    }
    const timer = setTimeout(() => {
      const current = ++sequence.current;
      useMachineStore.getState().setFramed(wanted);
      const update = bslFrame
        ? machineService.updateBslFrame(bslFrame.id, bslFrame.projectId, wanted.mode, wanted.selection ?? undefined)
        : machineService.updateFrame(lapFrame!, wanted.mode, wanted.selection ?? undefined, wanted.speed);
      const stillFraming = () => {
        const now = useMachineStore.getState();
        return current === sequence.current && (bslFrame
          ? now.bslFrame?.id === bslFrame.id
          : now.jobProgress?.continuous_frame?.id === lapFrame && !now.jobProgress.continuous_frame.finishing);
      };
      update.then(
        () => { if (stillFraming()) useMachineStore.getState().setFrameNotice(null); },
        (e: unknown) => {
          if (stillFraming()) {
            useMachineStore.getState().setFrameNotice(localizeBackendMessage(backendErrorMessage(e)));
          }
        },
      );
    }, LIVE_FRAME_SETTLE_MS);
    return () => clearTimeout(timer);
  }, [frameKey, bslFrame, lapFrame, project, mode, speed, selection]);

  // A notice belongs to the frame it was about.
  useEffect(() => {
    if (!frameKey) useMachineStore.getState().setFrameNotice(null);
  }, [frameKey]);
}
