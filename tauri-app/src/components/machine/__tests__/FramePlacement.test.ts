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

it('places an off-center job from its guide and never includes the guide in the frame', () => {
  const project = makeProject({
    start_from: 'user_origin', origin_guide: 'plate', job_origin: 'center',
    workspace: {origin:'top_left',bed_width_mm:300,bed_height_mm:300},
    layers: [makeLayer({id:'cut'}),makeLayer({id:'fixture',is_tool_layer:true,visible:true})],
    objects: [
      makeProjectObject({id:'mark',layer_id:'cut',bounds:{min:{x:0,y:0},max:{x:10,y:10}}}),
      makeProjectObject({id:'plate',layer_id:'fixture',bounds:{min:{x:0,y:0},max:{x:60,y:40}},
        data:{type:'shape',kind:'rectangle',width:60,height:40,corner_radius:0}}),
    ],
  });
  expect(relativeFrameRange(project,null)).toEqual({x:-30,y:-20,width:10,height:10});
  expect(relativeFrameRange(project,['plate'])).toBeNull();
  project.workspace.origin = 'top_right';
  expect(relativeFrameRange(project,['plate','mark'])?.x).toBe(20);
  project.workspace.origin = 'bottom_left';
  expect(relativeFrameRange(project,null)?.y).toBe(10);
  project.objects[1].visible = false;
  expect(relativeFrameRange(project,null)).toBeNull();
});
