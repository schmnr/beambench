import { useId, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { RotateCcw, Trash2 } from '../../icons';
import { useCameraStore } from '../../stores/cameraStore';
import { useMachineStore } from '../../stores/machineStore';
import { DialogButton, DialogFooter } from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { ToolButton } from '../shared/ToolButton';

interface CameraResetProps {
  type: 'alignment' | 'calibration';
  disabled?: boolean;
  label?: string;
  onReset?: () => void;
}

export function CameraResetButton(props: CameraResetProps) {
  const profile = useMachineStore(s => s.activeProfileId);
  const camera = useCameraStore(s => s.selectedCameraId);
  const saved = useCameraStore(s => s[props.type]);
  // A prompt belongs to one saved result. Changing cameras, profiles or saves dismisses it.
  return <ResetAction key={JSON.stringify([profile, camera, props.type, saved?.solved_at])}
    {...props} disabled={props.disabled || !saved} />;
}

function ResetAction({ type, disabled, label, onReset }: CameraResetProps) {
  const { t } = useTranslation();
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const [confirming, setConfirming] = useState(false);
  const [pending, setPending] = useState(false);
  const alignment = type === 'alignment';
  const action = t(alignment ? 'panels.machine.camera.reset_alignment' : 'panels.machine.camera.reset_calibration');
  const reset = useCameraStore(s => alignment ? s.resetAlignment : s.resetCalibration);

  const retryFocus = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (pending || !retryFocus.current) return;
    // Do not steal focus if the user moved on while the reset was running.
    if (document.activeElement === retryFocus.current) trigger.current?.focus();
    retryFocus.current = null;
  }, [pending]);

  function cancel() {
    setConfirming(false);
    trigger.current?.focus();
  }

  async function confirm() {
    if (disabled || pending) return;
    // The reset control can disappear or become disabled on success.
    const actions = trigger.current?.closest<HTMLElement>('[data-camera-actions]') ?? null;
    actions?.focus();
    setConfirming(false);
    setPending(true);
    try {
      if (await reset()) onReset?.();
      else retryFocus.current = actions;
    } finally {
      setPending(false);
    }
  }

  return <>
    <ToolButton ref={trigger} label={label ?? action} aria-haspopup="dialog"
      icon={alignment ? <RotateCcw size={16} aria-hidden /> : <Trash2 size={16} aria-hidden />}
      disabled={disabled || pending} onClick={() => setConfirming(true)} />
    {confirming && createPortal(
      <MovableResizableDialogFrame
        title={action} titleId={id} fitContent initialWidth={400} initialHeight={260}
        minWidth={300} minHeight={160} onRequestClose={cancel} closeOnBackdropClick
        initialFocus={() => cancelRef.current}
        footer={<DialogFooter>
          <DialogButton ref={cancelRef} aria-describedby={id + '-message'} onClick={cancel}>{t('common.cancel')}</DialogButton>
          <DialogButton tone="danger" disabled={disabled || pending} onClick={() => void confirm()}>
            {action}
          </DialogButton>
        </DialogFooter>}
      >
        <p id={id + '-message'} className="overflow-y-auto px-[18px] py-4 text-label text-bb-text-soft">
          {t(alignment ? 'panels.machine.camera.confirm_reset_alignment' : 'panels.machine.camera.confirm_reset_calibration')}
        </p>
      </MovableResizableDialogFrame>,
      document.body,
    )}
  </>;
}
