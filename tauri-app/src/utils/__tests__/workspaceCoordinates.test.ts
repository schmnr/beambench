import { describe, expect, it } from 'vitest';
import { canvasToDisplayPoint, canvasToMachinePoint, displayToCanvasPoint, machineToCanvasPoint } from '../workspaceCoordinates';
import type { Workspace } from '../../types/project';

const topLeftWorkspace: Workspace = {
  bed_width_mm: 400,
  bed_height_mm: 300,
  origin: 'top_left',
};

const bottomLeftWorkspace: Workspace = {
  bed_width_mm: 400,
  bed_height_mm: 300,
  origin: 'bottom_left',
};

const topRightWorkspace: Workspace = {
  bed_width_mm: 900,
  bed_height_mm: 600,
  origin: 'top_right',
};

describe('workspace coordinate conversion', () => {
  it('keeps top-left workspace coordinates unchanged', () => {
    expect(canvasToMachinePoint({ x: 25, y: 40 }, topLeftWorkspace)).toEqual({ x: 25, y: 40 });
    expect(machineToCanvasPoint({ x: 25, y: 40 }, topLeftWorkspace)).toEqual({ x: 25, y: 40 });
  });

  it('flips Y across the bed height for bottom-left workspaces', () => {
    expect(canvasToMachinePoint({ x: 25, y: 40 }, bottomLeftWorkspace)).toEqual({ x: 25, y: 260 });
    expect(machineToCanvasPoint({ x: 25, y: 260 }, bottomLeftWorkspace)).toEqual({ x: 25, y: 40 });
  });

  it('flips X across the bed width for top-right workspaces', () => {
    expect(canvasToMachinePoint({ x: 100, y: 50 }, topRightWorkspace)).toEqual({ x: 800, y: 50 });
    expect(machineToCanvasPoint({ x: 800, y: 50 }, topRightWorkspace)).toEqual({ x: 100, y: 50 });
    expect(canvasToDisplayPoint({ x: 900, y: 0 }, topRightWorkspace)).toEqual({ x: 0, y: 0 });
    expect(displayToCanvasPoint({ x: 800, y: 50 }, topRightWorkspace)).toEqual({ x: 100, y: 50 });
  });

  it('counts displayed positions from the middle of the bed when centered', () => {
    expect(canvasToDisplayPoint({ x: 200, y: 150 }, topLeftWorkspace, true)).toEqual({ x: 0, y: 0 });
    expect(canvasToDisplayPoint({ x: 210, y: 140 }, topLeftWorkspace, true)).toEqual({ x: 10, y: -10 });
    // Bottom-left counts Y upward, so a point above the middle is positive.
    expect(canvasToDisplayPoint({ x: 210, y: 140 }, bottomLeftWorkspace, true)).toEqual({ x: 10, y: 10 });
    expect(displayToCanvasPoint({ x: 10, y: 10 }, bottomLeftWorkspace, true)).toEqual({ x: 210, y: 140 });
    expect(displayToCanvasPoint({ x: 10, y: -10 }, topLeftWorkspace, true)).toEqual({ x: 210, y: 140 });
  });

  it('keeps corner-based display positions when not centered', () => {
    expect(canvasToDisplayPoint({ x: 25, y: 40 }, bottomLeftWorkspace)).toEqual({ x: 25, y: 260 });
    expect(displayToCanvasPoint({ x: 25, y: 260 }, bottomLeftWorkspace)).toEqual({ x: 25, y: 40 });
  });
});
