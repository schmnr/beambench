import type { CutEntry } from '../types/project';

type Defaults = Pick<CutEntry, 'speed_mm_min' | 'power_percent' | 'power_min_percent'>;

function storageKey(profile: string, color: string, operation: string) {
  return JSON.stringify(['beambench.layer.v1', profile, color.toLowerCase(), operation]);
}

// Never inherit custom commands, output state, focus or source settings.
function parameters(entry: Defaults): Defaults | undefined {
  const {speed_mm_min, power_percent, power_min_percent} = entry;
  if (![speed_mm_min, power_percent, power_min_percent].every(Number.isFinite)
    || speed_mm_min <= 0 || power_min_percent < 0 || power_percent > 100 || power_min_percent > power_percent) return;
  return { speed_mm_min, power_percent, power_min_percent };
}

export function colorDefault(profile: string | null, color: string, operation: string) {
  if (!profile || operation === 'tool') return;
  try {
    const value = localStorage.getItem(storageKey(profile, color, operation));
    if (value) return parameters(JSON.parse(value));
  } catch { /* Unavailable or malformed preferences leave machine defaults unchanged. */ }
}

export function setColorDefault(profile: string, color: string, entry: CutEntry, clear: boolean) {
  const key = storageKey(profile, color, entry.operation);
  if (clear) localStorage.removeItem(key);
  else {
    const values = parameters(entry);
    if (values && entry.operation !== 'tool') localStorage.setItem(key, JSON.stringify(values));
  }
}
