import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';
import { bslStatusOnlyProfile } from '../galvoSource';

it('recognizes restricted BSL profiles by preset ID even without updated source metadata', () => {
  const catalog = JSON.parse(readFileSync('../crates/beambench-service/assets/laser-catalog.json', 'utf8'));
  let restricted = 0;
  for (const preset of catalog.declarative_profiles) {
    const expected = preset.controller_family === 'bsl' &&
      ['uv', 'co2'].includes(preset.source_capabilities?.source_kind);
    if (expected) restricted++;
    expect(bslStatusOnlyProfile({
      firmware_type: preset.controller_family, preset_id: preset.id, galvo: null,
    }), preset.id).toBe(expected);
  }
  expect(restricted).toBeGreaterThan(0);
});
