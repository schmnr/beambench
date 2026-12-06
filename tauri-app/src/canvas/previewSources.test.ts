import { expect, it } from 'vitest';
import { makeLayer } from '../test-utils/projectFixtures';
import { previewSourceLookup } from './previewSources';

it('resolves profile defaults and stable IDs by kind, including a legacy primary entry', () => {
  const layer = makeLayer();
  layer.entries.push({ ...layer.entries[0], id: 'blue-pass', galvo: { source_id: 'B' } });
  const lookup = previewSourceLookup([layer], {
    field_width_mm: 100, field_height_mm: 100, flip_x: false, flip_y: false, swap_xy: false,
    sources: [{ id: 'B', kind: 'diode' }, { id: 'A', kind: 'fiber' }],
  });
  expect(lookup(layer.id, '')).toBe('diode');
  expect(lookup(layer.id, 'blue-pass')).toBe('diode');
  expect(lookup(layer.id, 'deleted')).toBe('unknown');
  expect(lookup(layer.id, undefined)).toBe('unknown');
  expect(previewSourceLookup([layer])(layer.id, '')).toBe('unknown');
  expect(previewSourceLookup([layer])(layer.id, 'blue-pass')).toBe('unknown');
});
