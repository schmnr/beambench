import RBush from 'rbush';
import type { Bounds, ProjectObject } from '../types/project';
import type { ViewportParams } from './ViewportTransform';
import { screenToWorld, screenToWorldDist } from './ViewportTransform';
import { getCachedTransformedBoundsWorld, resetTransformedBoundsCacheForTests } from './transformedBounds';
import {
  isObjectVisibleInLayerStack,
  sortObjectsForHitTesting,
  type LayerStackLayer,
} from './layerStack';

export type SceneIndexItem = {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
  objectId: string;
  object: ProjectObject;
  zIndex: number;
};

type SceneIndexSnapshot = {
  tree: RBush<SceneIndexItem>;
  itemsById: Map<string, SceneIndexItem>;
};

let sceneIndexCache = new WeakMap<ReadonlyArray<ProjectObject>, SceneIndexSnapshot>();

function buildSceneIndex(objects: ReadonlyArray<ProjectObject>): SceneIndexSnapshot {
  const tree = new RBush<SceneIndexItem>();
  const itemsById = new Map<string, SceneIndexItem>();
  const items: SceneIndexItem[] = [];

  for (const obj of objects) {
    const bounds = getCachedTransformedBoundsWorld(obj);
    const item: SceneIndexItem = {
      minX: bounds.min.x,
      minY: bounds.min.y,
      maxX: bounds.max.x,
      maxY: bounds.max.y,
      objectId: obj.id,
      object: obj,
      zIndex: obj.z_index,
    };
    items.push(item);
    itemsById.set(obj.id, item);
  }

  tree.load(items);
  return { tree, itemsById };
}

function getSceneIndex(objects: ReadonlyArray<ProjectObject>): SceneIndexSnapshot {
  const cached = sceneIndexCache.get(objects);
  if (cached) {
    // The scene index is intentionally keyed by the objects array identity, so snapshots
    // are treated as settled-state caches. Tools that mutate bounds in place during an
    // active drag should not rely on this snapshot until the drag has settled and the
    // authoritative object list is replaced or the cache is rebuilt.
    return cached;
  }
  const snapshot = buildSceneIndex(objects);
  sceneIndexCache.set(objects, snapshot);
  return snapshot;
}

function normalizeBounds(min: { x: number; y: number }, max: { x: number; y: number }): Bounds {
  return {
    min: { x: Math.min(min.x, max.x), y: Math.min(min.y, max.y) },
    max: { x: Math.max(min.x, max.x), y: Math.max(min.y, max.y) },
  };
}

function sortTopmostFirst(
  items: SceneIndexItem[],
  layers?: LayerStackLayer[],
): ProjectObject[] {
  const objects = items.map((item) => item.object);
  if (layers) return sortObjectsForHitTesting(objects, layers);
  return items.sort((a, b) => b.zIndex - a.zIndex).map((item) => item.object);
}

export function queryWorldBoundsCandidates(
  worldBounds: Bounds,
  objects: ReadonlyArray<ProjectObject>,
  layers?: LayerStackLayer[],
): ProjectObject[] {
  const snapshot = getSceneIndex(objects);
  // Visibility is deliberately evaluated at query time. Layer/object toggles
  // can update in place while the spatial snapshot remains cached.
  const visibleItems = snapshot.tree.search({
    minX: worldBounds.min.x,
    minY: worldBounds.min.y,
    maxX: worldBounds.max.x,
    maxY: worldBounds.max.y,
  }).filter((item) => isObjectVisibleInLayerStack(item.object, layers));
  return sortTopmostFirst(
    visibleItems,
    layers,
  );
}

export function queryPointCandidates(
  screenPt: { x: number; y: number },
  objects: ReadonlyArray<ProjectObject>,
  vp: ViewportParams,
  tolerancePx = 6,
  layers?: LayerStackLayer[],
): ProjectObject[] {
  const world = screenToWorld(screenPt, vp);
  const toleranceMm = screenToWorldDist(tolerancePx, vp.zoom);
  return queryWorldBoundsCandidates(
    {
      min: { x: world.x - toleranceMm, y: world.y - toleranceMm },
      max: { x: world.x + toleranceMm, y: world.y + toleranceMm },
    },
    objects,
    layers,
  );
}

export function queryRectCandidates(
  screenRect: { min: { x: number; y: number }; max: { x: number; y: number } },
  objects: ReadonlyArray<ProjectObject>,
  vp: ViewportParams,
  layers?: LayerStackLayer[],
): ProjectObject[] {
  const worldMin = screenToWorld(screenRect.min, vp);
  const worldMax = screenToWorld(screenRect.max, vp);
  const worldBounds = normalizeBounds(worldMin, worldMax);
  return queryWorldBoundsCandidates(worldBounds, objects, layers);
}

export function resetSceneIndexCachesForTests(): void {
  resetTransformedBoundsCacheForTests();
  sceneIndexCache = new WeakMap<ReadonlyArray<ProjectObject>, SceneIndexSnapshot>();
}
