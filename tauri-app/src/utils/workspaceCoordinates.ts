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
  if (state.machineStatus?.position_unavailable || !state.capabilities?.reports_absolute_position ||
      !['ready', 'running', 'paused', 'alarm'].includes(state.sessionState)) {
    return null;
  }
  if (state.machineStatus?.[`${coordinate}_unavailable`]) return null;
  const position = state.machineStatus?.[coordinate];
  return position && Number.isFinite(position.x) && Number.isFinite(position.y) ? position : null;
}

export function canvasToMachinePoint(point: Point2D, workspace: Workspace): Point2D {
  return {
    x: workspace.origin === 'top_right' ? workspace.bed_width_mm - point.x : point.x,
    y: workspace.origin === 'bottom_left' ? workspace.bed_height_mm - point.y : point.y,
  };
}

export function machineToCanvasPoint(point: Point2D, workspace: Workspace): Point2D {
  return canvasToMachinePoint(point, workspace);
}

/**
 * The position people read and type. It counts from the workspace origin
 * corner, or from the middle of the bed when `centered` (a galvo's field
 * middle), the same as the rulers.
 */
export function canvasToDisplayPoint(point: Point2D, workspace: Workspace, centered = false): Point2D {
  const machine = canvasToMachinePoint(point, workspace);
  if (!centered) return machine;
  return { x: machine.x - workspace.bed_width_mm / 2, y: machine.y - workspace.bed_height_mm / 2 };
}

export function displayToCanvasPoint(point: Point2D, workspace: Workspace, centered = false): Point2D {
  const machine = centered
    ? { x: point.x + workspace.bed_width_mm / 2, y: point.y + workspace.bed_height_mm / 2 }
    : point;
  return machineToCanvasPoint(machine, workspace);
}
