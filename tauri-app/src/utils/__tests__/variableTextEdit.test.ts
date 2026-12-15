import { describe, expect, it } from 'vitest';
import { defaultVariableTextConfig } from '../variableText';
import { variableTextAfterEdit } from '../variableTextEdit';

const serial = defaultVariableTextConfig('SN-{Serial}', {
  mode: 'serial_number',
  source: { ...defaultVariableTextConfig('').source, current: 42, autoAdvance: true },
});

describe('editing a text that has a variable-text setup', () => {
  it('keeps the setup and takes the typed text as its template while the field is still there', () => {
    const kept = variableTextAfterEdit('Part {Serial} / A', serial);
    expect(kept?.template).toBe('Part {Serial} / A');
    expect(kept?.source.current).toBe(42);
    expect(kept?.source.autoAdvance).toBe(true);
  });

  it('drops the setup when the field was typed away', () => {
    expect(variableTextAfterEdit('Part 42', serial)).toBeUndefined();
  });

  it('leaves plain text plain', () => {
    expect(variableTextAfterEdit('{Serial}', undefined)).toBeUndefined();
    expect(variableTextAfterEdit('{Serial}', { ...serial, mode: 'normal' })).toBeUndefined();
  });
});
