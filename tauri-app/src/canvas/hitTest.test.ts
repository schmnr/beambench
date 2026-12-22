import { describe, it, expect, vi } from 'vitest';
import { hitTestPoint, hitTestRect, hitTestHandle, hitTestSelectionEdge, hitTestSnapPoint } from './hitTest';
import type { ProjectObject, Transform2D, Bounds, TransformLocks } from '../types/project';
import type { ViewportParams } from './ViewportTransform';
import { makeProjectObject } from '../test-utils/projectFixtures';
import { worldToScreen } from './ViewportTransform';
import { ROTATE_KNOB_OFFSET, ROTATE_KNOB_RADIUS } from './constants';
import * as alignment from './alignment';

const identity: Transform2D = { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 };

const defaultVp: ViewportParams = {
  offset: { x: 200, y: 200 },
  zoom: 100,
  canvasWidth: 800,
  canvasHeight: 600,
};

function makeObj(
  id: string,
  bounds: Bounds,
  z_index: number = 0,
  opts?: { visible?: boolean; locked?: boolean },
  layerId: string = 'layer1',
): ProjectObject {
  return makeProjectObject({
    id,
    name: id,
    visible: opts?.visible ?? true,
    locked: opts?.locked ?? false,
    transform: identity,
    bounds,
    layer_id: layerId,
    z_index,
    data: { type: 'shape', kind: 'rectangle', width: bounds.max.x - bounds.min.x, height: bounds.max.y - bounds.min.y, corner_radius: 0 },
  });
}

describe('hitTestPoint', () => {
  it('returns the topmost object at a screen point', () => {
    const objects = [
      makeObj('a', { min: { x: 100, y: 100 }, max: { x: 200, y: 200 } }, 1),
      makeObj('b', { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } }, 2),
    ];

    // Screen point that hits both objects — should return 'b' (higher z_index)
    // Object 'b' bounds min at (150,150) world:
    //   screenX = (150 - 200) * 2 + 400 = -100 + 400 = 300
    //   screenY = (150 - 200) * 2 + 300 = -100 + 300 = 200
    // Object 'b' bounds max at (250,250) world:
    //   screenX = (250 - 200) * 2 + 400 = 100 + 400 = 500
    //   screenY = (250 - 200) * 2 + 300 = 100 + 300 = 400
    const hit = hitTestPoint({ x: 350, y: 250 }, objects, defaultVp);
    expect(hit?.id).toBe('b');
  });

  it('matches the visible layer stack before comparing object z-order', () => {
    const bounds = { min: { x: 100, y: 100 }, max: { x: 300, y: 300 } };
    const foreground = makeObj('foreground', bounds, 1, undefined, 'foreground-layer');
    const background = makeObj('background', bounds, 99, undefined, 'background-layer');

    const hit = hitTestPoint(
      { x: 400, y: 300 },
      [background, foreground],
      defaultVp,
      false,
      [{ id: 'foreground-layer' }, { id: 'background-layer' }],
    );

    expect(hit?.id).toBe('foreground');
  });

  it('returns null when no object is hit', () => {
    const objects = [
      makeObj('a', { min: { x: 100, y: 100 }, max: { x: 200, y: 200 } }, 1),
    ];
    const hit = hitTestPoint({ x: 0, y: 0 }, objects, defaultVp);
    expect(hit).toBeNull();
  });

  it('skips invisible objects', () => {
    const objects = [
      makeObj('a', { min: { x: 100, y: 100 }, max: { x: 300, y: 300 } }, 1, { visible: false }),
    ];
    // The object covers a large area but is invisible
    const hit = hitTestPoint({ x: 400, y: 300 }, objects, defaultVp);
    expect(hit).toBeNull();
  });

  it('skips locked objects', () => {
    const objects = [
      makeObj('a', { min: { x: 100, y: 100 }, max: { x: 300, y: 300 } }, 1, { locked: true }),
    ];
    const hit = hitTestPoint({ x: 400, y: 300 }, objects, defaultVp);
    expect(hit).toBeNull();
  });

  it('includes locked objects when requested', () => {
    const objects = [
      makeObj('a', { min: { x: 100, y: 100 }, max: { x: 300, y: 300 } }, 1, { locked: true }),
    ];
    const hit = hitTestPoint({ x: 400, y: 300 }, objects, defaultVp, true);
    expect(hit?.id).toBe('a');
  });

  it('can hit-test a zero-width ruler guide by line proximity', () => {
    const guide = makeProjectObject({
      id: 'guide',
      name: 'Guide',
      visible: true,
      locked: false,
      transform: identity,
      bounds: { min: { x: 150, y: 100 }, max: { x: 150, y: 200 } },
      layer_id: 'layer1',
      z_index: 1,
      data: {
        type: 'vector_path',
        path_data: 'M 0 0 L 0 100',
        closed: false,
        ruler_guide_axis: 'vertical',
      },
    });

    const hit = hitTestPoint({ x: 302, y: 100 }, [guide], defaultVp);
    expect(hit?.id).toBe('guide');
  });

  it('gives ruler guides a wider hit target than ordinary bounds tests', () => {
    const guide = makeProjectObject({
      id: 'guide',
      name: 'Guide',
      visible: true,
      locked: false,
      transform: identity,
      bounds: { min: { x: 150, y: 100 }, max: { x: 150, y: 200 } },
      layer_id: 'layer1',
      z_index: 1,
      data: {
        type: 'vector_path',
        path_data: 'M 0 0 L 0 100',
        closed: false,
        ruler_guide_axis: 'vertical',
      },
    });

    const hit = hitTestPoint({ x: 309, y: 100 }, [guide], defaultVp);
    expect(hit?.id).toBe('guide');
  });

  it('can hit-test a zero-width open vector segment by stroke proximity', () => {
    const segment = makeProjectObject({
      id: 'segment',
      name: 'Vertical Segment',
      visible: true,
      locked: false,
      transform: identity,
      bounds: { min: { x: 150, y: 100 }, max: { x: 150, y: 200 } },
      layer_id: 'layer1',
      z_index: 1,
      data: {
        type: 'vector_path',
        path_data: 'M 0 0 L 0 100',
        closed: false,
        ruler_guide_axis: null,
      },
    });

    const hit = hitTestPoint({ x: 303, y: 100 }, [segment], defaultVp);
    expect(hit?.id).toBe('segment');
  });

  it('can hit-test a zero-height open vector segment by stroke proximity', () => {
    const segment = makeProjectObject({
      id: 'segment',
      name: 'Horizontal Segment',
      visible: true,
      locked: false,
      transform: identity,
      bounds: { min: { x: 150, y: 100 }, max: { x: 250, y: 100 } },
      layer_id: 'layer1',
      z_index: 1,
      data: {
        type: 'vector_path',
        path_data: 'M 0 0 L 100 0',
        closed: false,
        ruler_guide_axis: null,
      },
    });

    const hit = hitTestPoint({ x: 400, y: 103 }, [segment], defaultVp);
    expect(hit?.id).toBe('segment');
  });
});

describe('hitTestRect', () => {
  it('returns objects whose screen bounds intersect the given rect', () => {
    const objects = [
      makeObj('a', { min: { x: 100, y: 100 }, max: { x: 200, y: 200 } }, 1),
      makeObj('b', { min: { x: 300, y: 300 }, max: { x: 400, y: 400 } }, 2),
    ];

    // Object 'a' screen bounds: (200, 100) to (400, 300)
    // A rect that covers part of 'a' but not 'b'
    const hits = hitTestRect(
      { min: { x: 250, y: 150 }, max: { x: 350, y: 250 } },
      objects,
      defaultVp,
    );
    expect(hits.map((o) => o.id)).toEqual(['a']);
  });

  it('returns empty array when nothing intersects', () => {
    const objects = [
      makeObj('a', { min: { x: 100, y: 100 }, max: { x: 200, y: 200 } }, 1),
    ];
    const hits = hitTestRect(
      { min: { x: 0, y: 0 }, max: { x: 50, y: 50 } },
      objects,
      defaultVp,
    );
    expect(hits).toEqual([]);
  });

  it('can include locked objects for marquee selection', () => {
    const objects = [
      makeObj('a', { min: { x: 100, y: 100 }, max: { x: 200, y: 200 } }, 1, { locked: true }),
    ];
    expect(hitTestRect(
      { min: { x: 250, y: 150 }, max: { x: 350, y: 250 } },
      objects,
      defaultVp,
    )).toEqual([]);
    expect(hitTestRect(
      { min: { x: 250, y: 150 }, max: { x: 350, y: 250 } },
      objects,
      defaultVp,
      true,
    ).map((object) => object.id)).toEqual(['a']);
  });
});

describe('hitTestHandle', () => {
  it('returns null when no objects are selected', () => {
    const result = hitTestHandle({ x: 0, y: 0 }, [], defaultVp);
    expect(result).toBeNull();
  });

  it('returns the handle id when a handle is hit', () => {
    const obj = makeObj('a', { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } }, 1);
    // 'a' screen top-left: (150-200)*2+400=300, (150-200)*2+300=200
    // NW handle should be near (300, 200)
    const result = hitTestHandle({ x: 300, y: 200 }, [obj], defaultVp);
    expect(result).toBe('nw');
  });

  it('rotates from anywhere on the knob above the selection', () => {
    const obj = makeObj('a', { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } }, 1);
    // Top edge midpoint is (400, 200); the knob is centred above it.
    const knobY = 200 - ROTATE_KNOB_OFFSET;
    expect(hitTestHandle({ x: 400, y: knobY }, [obj], defaultVp)).toBe('rotate');
    expect(hitTestHandle({ x: 400 + ROTATE_KNOB_RADIUS, y: knobY }, [obj], defaultVp)).toBe('rotate');
    expect(hitTestHandle({ x: 400, y: 200 }, [obj], defaultVp)).toBe('n');
  });

  it('no longer rotates from outside the corners', () => {
    const obj = makeObj('a', { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } }, 1);
    expect(hitTestHandle({ x: 282, y: 182 }, [obj], defaultVp)).toBeNull();
  });

  it('resizes from the full length of a side bar, also when the object is turned', () => {
    const bounds = { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } };
    expect(hitTestHandle({ x: 408, y: 200 }, [makeObj('a', bounds, 1)], defaultVp)).toBe('n');
    const turned = { ...makeObj('a', bounds, 1), transform: { a: 0, b: 1, c: -1, d: 0, tx: 0, ty: 0 } };
    expect(hitTestHandle({ x: 500, y: 308 }, [turned], defaultVp)).toBe('n');
  });

  it('grabs the end of a side bar, not the corner beside it, on a small turned object', () => {
    const c = Math.SQRT1_2;
    const small = {
      ...makeObj('a', { min: { x: 194, y: 194 }, max: { x: 206, y: 206 } }, 1),
      transform: { a: c, b: c, c: -c, d: c, tx: 0, ty: 0 },
    };
    // The bar on the 24 px edge starts 8 px from the corner.
    const grab = (x: number, y: number) => hitTestHandle({ x, y }, [small], defaultVp);
    const corner = worldToScreen({ x: 200, y: 200 - 12 * c }, defaultVp);
    expect(grab(corner.x, corner.y)).toBe('nw');
    expect(grab(corner.x + 5.7, corner.y + 5.7)).toBe('n');
  });

  it('returns the center move handle at the midpoint of a selected flat line', () => {
    const segment = makeProjectObject({
      id: 'segment',
      name: 'Horizontal Segment',
      visible: true,
      locked: false,
      transform: identity,
      bounds: { min: { x: 150, y: 100 }, max: { x: 250, y: 100 } },
      layer_id: 'layer1',
      z_index: 1,
      data: {
        type: 'vector_path',
        path_data: 'M 0 0 L 100 0',
        closed: false,
        ruler_guide_axis: null,
      },
    });

    const result = hitTestHandle({ x: 400, y: 100 }, [segment], defaultVp);
    expect(result).toBe('center');
  });

  it('returns null when point is not near any handle', () => {
    const obj = makeObj('a', { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } }, 1);
    const result = hitTestHandle({ x: 0, y: 0 }, [obj], defaultVp);
    expect(result).toBeNull();
  });
});

describe('hitTestSelectionEdge', () => {
  it('returns null when move is locked', () => {
    const obj = makeObj('a', { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } }, 1);
    // Screen top-left of obj: ((150-200)*2+400, (150-200)*2+300) = (300, 200)
    // Clicking right on the left edge should normally return a world point
    const locks: TransformLocks = { move_enabled: false, size_enabled: true, rotate_enabled: true, shear_enabled: true };
    const result = hitTestSelectionEdge({ x: 300, y: 250 }, [obj], defaultVp, locks);
    expect(result).toBeNull();
  });
});

describe('hitTestSnapPoint', () => {
  it('returns null when move is locked', () => {
    const obj = makeObj('a', { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } }, 1);
    // Screen top-left corner: (300, 200) — this is a snap point
    const locks: TransformLocks = { move_enabled: false, size_enabled: true, rotate_enabled: true, shear_enabled: true };
    const result = hitTestSnapPoint({ x: 300, y: 200 }, [obj], defaultVp, locks);
    expect(result).toBeNull();
  });

  it('uses cheap vector snap-point hit targets instead of full snap-point expansion for heavy vectors', () => {
    const expensiveSnapSpy = vi.spyOn(alignment, 'getObjectSnapPoints');
    const heavyPath = `M 0 0 ${Array.from({ length: 4000 }, (_, index) => `L ${index + 1} ${index % 17}`).join(' ')}`;
    const obj = makeProjectObject({
      id: 'heavy-vector',
      name: 'Heavy Vector',
      transform: identity,
      bounds: { min: { x: 150, y: 150 }, max: { x: 250, y: 250 } },
      layer_id: 'layer1',
      z_index: 1,
      data: {
        type: 'vector_path',
        path_data: heavyPath,
        closed: false,
      },
    });

    const result = hitTestSnapPoint({ x: 300, y: 200 }, [obj], defaultVp);
    expect(result).not.toBeNull();
    expect(expensiveSnapSpy).not.toHaveBeenCalled();
  });
});
