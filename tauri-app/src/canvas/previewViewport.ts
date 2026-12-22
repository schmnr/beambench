import type { Workspace } from '../types/project';
import type { ViewportParams } from './ViewportTransform';

/**
 * Preview data is generated from the machine execution plan. Bottom-left
 * workspaces flip canvas Y into machine Y and top-right workspaces flip
 * canvas X into machine X, so render those previews with matching viewport
 * axes instead of mutating the plan geometry.
 */
export function previewViewportForWorkspace(
  vp: ViewportParams,
  workspace: Workspace | null | undefined,
): ViewportParams {
  if (workspace?.origin === 'bottom_left') {
    return {
      ...vp,
      offset: {
        x: vp.offset.x,
        y: workspace.bed_height_mm - vp.offset.y,
      },
      yAxis: 'up',
    };
  }
  if (workspace?.origin === 'top_right') {
    return {
      ...vp,
      offset: {
        x: workspace.bed_width_mm - vp.offset.x,
        y: vp.offset.y,
      },
      xAxis: 'left',
    };
  }
  return vp;
}
