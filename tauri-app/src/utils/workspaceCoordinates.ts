import type { DeviceCapabilities, MachineStatus, SessionState } from '../types/machine';
import type { Point2D, Workspace } from '../types/project';

/** Some status adapters carry zero-filled coordinates even when the controller cannot report them. */
export function reportedPosition(
  state: {
    sessionState: SessionState;
    capabilities: DeviceCapabilities | null;
    machineStatus: MachineStatus | null;
  },
  coordinate: 'work_position' | 'machine_position',
) {
  if (!state.capabilities?.reports_absolute_position ||
      !['ready', 'running', 'paused', 'alarm'].includes(state.sessionState)) {
    return null;
  }
  return state.machineStatus?.[coordinate] ?? null;
}

export function canvasToMachinePoint(point: Point2D, workspace: Workspace): Point2D {
  if (workspace.origin !== 'bottom_left') return point;
  return {
    x: point.x,
    y: workspace.bed_height_mm - point.y,
  };
}

export function machineToCanvasPoint(point: Point2D, workspace: Workspace): Point2D {
  return canvasToMachinePoint(point, workspace);
}
