import { useMemo } from 'react';
import { cameraWorkAreaPlacement, type CameraWorkAreaPlacement } from '../../canvas/cameraOverlay';
import { selectAlignmentPreview, useCameraStore } from '../../stores/cameraStore';
import { useProjectStore } from '../../stores/projectStore';

/**
 * Where the canvas places the saved camera picture on the work area, or null.
 * With `cameraId`, null also when the saved placement belongs to another camera.
 */
export function useCameraWorkArea(cameraId?: string): CameraWorkAreaPlacement | null {
  const overlay = useCameraStore((s) => s.overlayState);
  const preview = useCameraStore(selectAlignmentPreview);
  const alignment = useCameraStore((s) => s.alignment);
  const calibration = useCameraStore((s) => s.calibration);
  const workspace = useProjectStore((s) => s.project?.workspace);
  return useMemo(() => {
    if (cameraId && overlay?.selected_camera_id && overlay.selected_camera_id !== cameraId) return null;
    return cameraWorkAreaPlacement({ overlay, alignment, calibration, workspace, preview });
  }, [alignment, calibration, cameraId, overlay, workspace, preview]);
}

/** True when a picture of this size has the shape the placement was made for. */
export function fitsCameraWorkArea(placement: CameraWorkAreaPlacement, widthPx: number, heightPx: number): boolean {
  const expected = placement.sourceWidthPx / placement.sourceHeightPx;
  return widthPx > 0 && heightPx > 0 && Math.abs(widthPx / heightPx - expected) < 0.01 * expected;
}
