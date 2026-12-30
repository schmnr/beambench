import { expect, it } from 'vitest';
import { makeLayer, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import { relativeFrameRange } from '../FramePlacement';

it('mirrors the actual job anchor and excludes disabled layers from the estimate', () => {
  const project = makeProject({
    start_from: 'user_origin', user_origin: [130, 0], job_origin: 'center_left',
    workspace: { origin: 'bottom_left', bed_width_mm: 400, bed_height_mm: 400 },
    layers: [makeLayer({ id: 'cut' }), makeLayer({ id: 'hidden', enabled: false })],
    objects: [makeProjectObject({id:'rect', layer_id:'cut',
      bounds: {min:{x:0,y:0}, max:{x:64.471,y:101.37}}}),
    makeProjectObject({id:'other',layer_id:'hidden'})],
  });
  expect(relativeFrameRange(project, null)?.y).toBeCloseTo(-50.685);
  // Explicit selection can frame a visible object on an output-disabled layer.
  expect(relativeFrameRange(project, ['other'])).not.toBeNull();
  expect(relativeFrameRange(project, [])).toBeNull();
  project.job_origin = 'bottom_left';
  expect(relativeFrameRange(project, ['rect'])?.y).toBeCloseTo(0);
  project.workspace.origin = 'top_right';
  expect(relativeFrameRange(project, null)?.x).toBeCloseTo(-64.471);
});
