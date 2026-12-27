// Reuse the desktop's geometry, marking and shortcut rules without an app store.
import './surface';
import { useAppStore } from './desktop';
import { selectSimilarObjectIds } from '../../../tauri-app/src/utils/selectionSimilar';
import { computePointSnap } from '../../../tauri-app/src/canvas/alignment';
import {
  buildGapMeasurement,
  buildObjectMeasurementMetrics,
} from '../../../tauri-app/src/canvas/measurement';
import {
  hitTestPointAll,
  hitTestRect,
  hitTestRectContained,
} from '../../../tauri-app/src/canvas/hitTest';
import { worldToScreen, pxPerMm } from '../../../tauri-app/src/canvas/ViewportTransform';
import { gridSpacingForUnit } from '../../../tauri-app/src/utils/lengthUnits';
import {
  getCommandMetadata,
  getEffectiveHotkey,
  hotkeyConflictsWithCommand,
  isReservedHotkey,
} from '../../../tauri-app/src/commands/commandRegistry';
import { normalizeHotkey } from '../../../tauri-app/src/utils/hotkeyMatch';
import { markingRows, pinSource } from '../../../tauri-app/src/utils/marking';

function evaluate(r: any) {
  if (r.kind === 'hotkeys') {
    const commands = getCommandMetadata().filter((c) => c.editable);
    const bindings = Object.create(null);
    for (const [id, spec] of Object.entries(r.bindings)) {
      if (!commands.some((c) => c.id === id)) throw Error('Unknown shortcut command ' + id);
      if (spec === '') continue;
      const hotkey = normalizeHotkey(spec as string);
      if (!hotkey || isReservedHotkey(hotkey))
        throw Error('Incomplete or reserved shortcut ' + spec);
      if (r.macros.some((m: string) => normalizeHotkey(m) === hotkey))
        throw Error('Shortcut conflicts with a macro ' + hotkey);
      bindings[id] = hotkey;
    }
    for (const id of Object.keys(bindings)) {
      const conflict = hotkeyConflictsWithCommand(id, bindings[id], bindings);
      if (conflict) throw Error('Shortcut for ' + id + ' conflicts with ' + conflict.id);
    }
    return {
      bindings,
      commands: commands.map((c) => ({ ...c, current: getEffectiveHotkey(c.id, bindings) })),
    };
  }
  const { objects, layers } = r.project;
  if (r.kind === 'marking')
    return markingRows(layers, r.plan).map(({ layer, entry }) => ({
      layer: layer.name,
      hidden: layer.visible === false,
      entry: pinSource(entry, r.profile),
      inherited_frequency: entry.galvo?.frequency_khz == null,
      inherited_pulse: entry.galvo?.pulse_width_ns == null,
    }));
  if (r.kind === 'similar')
    return selectSimilarObjectIds(r.project, r.anchor, r.criterion, r.isolation);
  if (r.kind === 'objects' || r.kind === 'gap') {
    const selected = r.ids.map((id: string) => objects.find((o: any) => o.id === id));
    if (!selected.length || selected.some((o: any) => !o)) throw Error('Select existing artwork');
    if (r.kind === 'objects')
      return selected.map((o: any) => buildObjectMeasurementMetrics(o, objects));
    if (selected.length !== 2 || selected[0] === selected[1])
      throw Error('Choose two different objects');
    return buildGapMeasurement(selected[0], selected[1], objects);
  }
  const { state, settings } = r;
  useAppStore.settings = settings;
  const vp = {
    zoom: state.zoom,
    offset: { x: state.offset[0], y: state.offset[1] },
    canvasWidth: 1280,
    canvasHeight: 900,
  };
  const points = r.points.map(([x, y]: number[]) => ({ x, y }));
  if (r.kind === 'point')
    return hitTestPointAll(worldToScreen(points[0], vp), objects, vp, true, layers).map(
      (o) => o.id,
    );
  if (r.kind === 'box') {
    const a = worldToScreen(points[0], vp),
      b = worldToScreen(points.at(-1), vp);
    const test = a.x > b.x ? hitTestRect : hitTestRectContained;
    return test(
      {
        min: { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y) },
        max: { x: Math.max(a.x, b.x), y: Math.max(a.y, b.y) },
      },
      objects,
      vp,
      true,
      layers,
    ).map((o) => o.id);
  }
  const [ox, oy] = settings.origin;
  const grid = gridSpacingForUnit(settings.spacing, settings.unit);
  const visible = objects.filter(
    (o: any) =>
      o.visible !== false && layers.some((l: any) => l.id === o.layer_id && l.visible !== false),
  );
  return points.map((p: any) => {
    if (state.snap_to_objects) {
      const snap = computePointSnap(p, visible, settings.snap / pxPerMm(vp.zoom), objects);
      if (snap.guides.length) return [p.x + snap.dx, p.y + snap.dy];
    }
    return state.grid && state.snap_to_grid && grid > 0
      ? [ox + Math.round((p.x - ox) / grid) * grid, oy + Math.round((p.y - oy) / grid) * grid]
      : [p.x, p.y];
  });
}
Object.assign(globalThis, {
  editor: (input: string) => JSON.stringify(evaluate(JSON.parse(input))),
});
