import { describe, expect, it } from 'vitest';
import en from '../en.json';

type Labels = Record<string, string>;
const bundles = (
  import.meta as ImportMeta & {
    glob?: (pattern: string, opts: { eager: true; import: 'default' }) => Record<string, unknown>;
  }
).glob!('../*.json', { eager: true, import: 'default' });
const labelsOf = (bundle: unknown) =>
  (bundle as { dialog: { device_settings: Labels } }).dialog.device_settings;
const keys = ['bsl_usb_device', 'bsl_identification_only'] as const;

describe('BSL discovery labels', () => {
  const english = labelsOf(en);
  const others = Object.keys(bundles).filter((path) => !path.endsWith('/en.json'));

  it('has English wording', () => {
    expect(english.bsl_usb_device).toBe('BSL-family USB device');
    expect(english.bsl_identification_only).toBe('USB identification only. Live BSL control is not available.');
  });

  it('covers every other locale', () => {
    expect(others.length).toBeGreaterThanOrEqual(22);
  });

  it.each(others)('%s translates both labels', (path) => {
    const locale = labelsOf(bundles[path]);
    for (const key of keys) {
      expect(locale[key], key).toBeTruthy();
      expect(locale[key], key).not.toBe(english[key]);
      expect(locale[key]).toContain('BSL');
      expect(locale[key]).not.toMatch(/[–—]/);
    }
  });
});
