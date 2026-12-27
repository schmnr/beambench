import { pointControls } from '../../commands/dialogControl';
import { CameraResetButton } from './CameraResetButton';
import { ToolButton } from '../shared/ToolButton';
import { Plus, Save, Trash2 } from '../../icons';
import { useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useCameraStore } from '../../stores/cameraStore';
import type { CalibrationPoint, CameraCalibration } from '../../types/camera';
import { NumberInput } from '../shared/NumberInput';
import { Button } from '../shared/Button';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogSection } from '../shared/DialogPrimitives';

/** About the size of the old dialog (at least 640 wide); the points scroll inside. */
const INITIAL_WIDTH = 660;
const INITIAL_HEIGHT = 620;
const MIN_WIDTH = 520;
const MIN_HEIGHT = 360;

interface CameraCalibrationDialogProps {
  cameraId: string;
  onClose: () => void;
}

const DEFAULT_POINTS: CalibrationPoint[] = [
  { image_x: 100, image_y: 100, reference_x: 10, reference_y: 10 },
  { image_x: 500, image_y: 100, reference_x: 50, reference_y: 10 },
  { image_x: 100, image_y: 500, reference_x: 10, reference_y: 50 },
];

export function CameraCalibrationDialog({ cameraId, onClose }: CameraCalibrationDialogProps) {
  const { t } = useTranslation();
  const overlayState = useCameraStore((s) => s.overlayState);
  const calibration = useCameraStore((s) => s.calibration);
  const solveCalibration = useCameraStore((s) => s.solveCalibration);
  const saveCalibration = useCameraStore((s) => s.saveCalibration);

  const [points, setPoints] = useState<CalibrationPoint[]>(DEFAULT_POINTS);
  const [solvedCalibration, setSolvedCalibration] = useState<CameraCalibration | null>(calibration);

  const imageWidth = overlayState?.frame?.width_px ?? calibration?.image_width_px ?? 1920;
  const imageHeight = overlayState?.frame?.height_px ?? calibration?.image_height_px ?? 1080;

  const canSolve = useMemo(
    () => points.filter((point) => (
      Number.isFinite(point.image_x)
      && Number.isFinite(point.image_y)
      && Number.isFinite(point.reference_x)
      && Number.isFinite(point.reference_y)
    )).length >= 3,
    [points],
  );

  const updatePoint = (index: number, patch: Partial<CalibrationPoint>) => {
    setSolvedCalibration(null);
    setPoints((current) =>
      current.map((point, pointIndex) =>
        pointIndex === index ? { ...point, ...patch } : point,
      ),
    );
  };

  const addPoint = () => {
    setSolvedCalibration(null);
    setPoints((current) => [
      ...current,
      { image_x: 0, image_y: 0, reference_x: 0, reference_y: 0 },
    ]);
  };

  const removePoint = (index: number) => {
    setSolvedCalibration(null);
    setPoints((current) => current.filter((_, pointIndex) => pointIndex !== index));
  };

  const handleSolve = async () => {
    const next = await solveCalibration(cameraId, {
      image_width_px: imageWidth,
      image_height_px: imageHeight,
      points,
    });
    setSolvedCalibration(next);
  };

  const handleSave = async () => {
    if (!solvedCalibration) return;
    try {
      await saveCalibration(cameraId, solvedCalibration);
      onClose();
    } catch {
      // Store already surfaced the error; keep the dialog open for retry/inspection.
    }
  };

  const handleReset = () => {
    setSolvedCalibration(null);
  };

  const table = pointControls(points, updatePoint, addPoint, removePoint);
  // Escape never closed this dialog, so the frame keeps it that way.
  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...table, state: { points, imageWidth, imageHeight, solvedCalibration },
        actions: { ...table.actions, solve: canSolve ? handleSolve : undefined },
        apply: solvedCalibration ? handleSave : undefined,
      }}
      title={t('dialog.camera_calibration.title')}
      titleId="camera-calibration-dialog-title"
      testId="camera-calibration-dialog"
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={onClose}
      closeOnBackdropClick
      closeOnEscape={false}
    >
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto px-[18px] py-3 text-label">
        <p className="text-bb-text-muted">
          {t('dialog.camera_calibration.help')}
        </p>

        <p className="text-hint text-bb-text-muted">
          {t('dialog.camera_calibration.frame_size', { width: imageWidth, height: imageHeight })}
        </p>

        <div className="space-y-3">
          {points.map((point, index) => (
            <DialogSection
              key={index}
              title={t('dialog.camera_calibration.point', { index: index + 1 })}
              actions={points.length > 3 ? (
                <ToolButton label={t('dialog.camera_calibration.remove')} icon={<Trash2 size={16} aria-hidden />}
                  tone="quiet" onClick={() => removePoint(index)} />
              ) : undefined}
            >
              <div className="grid grid-cols-2 gap-x-4 gap-y-1">
                <NumberInput label={t('dialog.camera_calibration.image_x')} value={point.image_x} onChange={(value) => updatePoint(index, { image_x: value })} step={1} />
                <NumberInput label={t('dialog.camera_calibration.image_y')} value={point.image_y} onChange={(value) => updatePoint(index, { image_y: value })} step={1} />
                <NumberInput label={t('dialog.camera_calibration.ref_x')} value={point.reference_x} onChange={(value) => updatePoint(index, { reference_x: value })} step={0.1} />
                <NumberInput label={t('dialog.camera_calibration.ref_y')} value={point.reference_y} onChange={(value) => updatePoint(index, { reference_y: value })} step={0.1} />
              </div>
            </DialogSection>
          ))}
        </div>

        <div data-camera-actions tabIndex={-1} role="group" aria-label={t('panels.machine.camera.advanced_actions')}
          className="flex flex-wrap items-center justify-center gap-1.5">
          <ToolButton label={t('dialog.camera_calibration.add_point')} icon={<Plus size={16} aria-hidden />}
            onClick={addPoint} />
          <Button tone="primary" disabled={!canSolve} onClick={() => void handleSolve()}>
            {t('dialog.camera_calibration.solve')}
          </Button>
          <ToolButton label={t('dialog.camera_calibration.save_calibration')} icon={<Save size={16} aria-hidden />}
            disabled={!solvedCalibration} onClick={() => void handleSave()} />
          <CameraResetButton type="calibration" label={t('dialog.camera_calibration.reset_saved')} onReset={handleReset} />
        </div>

        {solvedCalibration && (
          <div className="space-y-0.5 rounded-bb-panel bg-bb-panel p-3 text-bb-text-muted shadow-bb-panel">
            <div>{t('dialog.camera_calibration.quality', { value: (solvedCalibration.quality_score * 100).toFixed(1) })}</div>
            <div>{t('dialog.camera_calibration.rmse', { value: solvedCalibration.rmse_px.toFixed(3) })}</div>
            <div>{t('dialog.camera_calibration.scale', { value: solvedCalibration.transform.scale.toFixed(5) })}</div>
            <div>{t('dialog.camera_calibration.rotation', { value: solvedCalibration.transform.rotation_deg.toFixed(3) })}</div>
            <div>
              {t('dialog.camera_calibration.translation', { x: solvedCalibration.transform.translation_x.toFixed(3), y: solvedCalibration.transform.translation_y.toFixed(3) })}
            </div>
          </div>
        )}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
