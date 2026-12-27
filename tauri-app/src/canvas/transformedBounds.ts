import type { Bounds, ProjectObject } from '../types/project';
import { computeTransformedBoundsWorld } from './alignment';

type BoundsRevision = {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
  a: number;
  b: number;
  c: number;
  d: number;
  tx: number;
  ty: number;
};

type CachedTransformedBounds = {
  revision: BoundsRevision;
  bounds: Bounds;
};

let transformedBoundsCache = new WeakMap<ProjectObject, CachedTransformedBounds>();

function getBoundsRevision(obj: ProjectObject): BoundsRevision {
  return {
    minX: obj.bounds.min.x,
    minY: obj.bounds.min.y,
    maxX: obj.bounds.max.x,
    maxY: obj.bounds.max.y,
    a: obj.transform.a,
    b: obj.transform.b,
    c: obj.transform.c,
    d: obj.transform.d,
    tx: obj.transform.tx,
    ty: obj.transform.ty,
  };
}

function matchesRevision(a: BoundsRevision, b: BoundsRevision): boolean {
  return (
    a.minX === b.minX &&
    a.minY === b.minY &&
    a.maxX === b.maxX &&
    a.maxY === b.maxY &&
    a.a === b.a &&
    a.b === b.b &&
    a.c === b.c &&
    a.d === b.d &&
    a.tx === b.tx &&
    a.ty === b.ty
  );
}

export function getCachedTransformedBoundsWorld(obj: ProjectObject): Bounds {
  const revision = getBoundsRevision(obj);
  const cached = transformedBoundsCache.get(obj);
  if (cached && matchesRevision(cached.revision, revision)) {
    return cached.bounds;
  }

  // `computeTransformedBoundsWorld` returns `obj.bounds` by reference for the
  // identity-transform fast-exit. Deep-copy before storing: otherwise any
  // later in-place mutation of `obj.bounds` (e.g. during a drag) silently
  // mutates the cached entry, and a subsequent call with a different obj
  // sharing the same id but matching the *stored* revision snapshot would
  // incorrectly return the mutated-but-still-matching bounds.
  const bounds = computeTransformedBoundsWorld(obj);
  transformedBoundsCache.set(obj, {
    revision,
    bounds: {
      min: { x: bounds.min.x, y: bounds.min.y },
      max: { x: bounds.max.x, y: bounds.max.y },
    },
  });
  return bounds;
}

export function resetTransformedBoundsCacheForTests(): void {
  transformedBoundsCache = new WeakMap<ProjectObject, CachedTransformedBounds>();
}
