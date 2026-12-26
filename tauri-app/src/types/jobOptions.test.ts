import { expect, it } from 'vitest';
import { matchesRepeat, sessionJobOptions } from './jobOptions';

it('stops repeats if selected objects, order, origin or pauses change', () => {
  const expected = sessionJobOptions({ cut_selected_graphics: true, use_selection_origin: true, pause_between_layers: true }, ['a', 'b']);
  expect(matchesRepeat(expected, { ...expected })).toBe(true);
  for (const selected_object_ids of [[], ['b'], ['b', 'a']]) {
    expect(matchesRepeat(expected, { ...expected, selected_object_ids })).toBe(false);
  }
  for (const key of ['use_selection_origin', 'cut_selected_graphics', 'pause_between_layers']) {
    expect(matchesRepeat(expected, { ...expected, [key]: false })).toBe(false);
  }
});
