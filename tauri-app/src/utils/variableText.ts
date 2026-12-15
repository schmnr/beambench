import i18n from '../i18n';
import type { VariableTextConfig, VariableTextMode, VariableTextSource } from '../types/variableText';

export function defaultVariableTextSource(): VariableTextSource {
  return {
    csvPath: null,
    csvData: [],
    fieldDefaults: {
      _serial_padding: '1',
    },
    current: 1,
    start: 1,
    end: 1,
    advanceBy: 1,
    autoAdvance: false,
    totalCopies: 1,
  };
}

/** True once a number that stops at a last value has passed it. */
export function serialRangeDone(source: VariableTextSource): boolean {
  if (!source.autoAdvance || source.last === null || source.last === undefined) return false;
  const current = source.current ?? 1;
  return (source.advanceBy ?? 1) < 0 ? current < source.last : current > source.last;
}

export function templateHasVariableText(text: string): boolean {
  return /\{(Serial(?::[^}]*)?|Const:[^}]+|Date(?::[^}]*)?|CSV:[^}]+|Cut:[^}]+)\}/.test(text);
}

export function defaultVariableTextConfig(
  template: string,
  partial?: Partial<VariableTextConfig>,
): VariableTextConfig {
  return {
    template,
    mode: partial?.mode ?? null,
    offset: partial?.offset ?? 0,
    source: {
      ...defaultVariableTextSource(),
      ...(partial?.source ?? {}),
    },
  };
}

export function wrapSequenceValue(value: number, start: number, end: number): number {
  const low = Math.min(start, end);
  const high = Math.max(start, end);
  const size = Math.max(1, high - low + 1);
  return low + ((((value - low) % size) + size) % size);
}

export function stepVariableTextCurrent(source: VariableTextSource, direction: 1 | -1): number {
  return wrapSequenceValue(
    (source.current ?? source.currentRow ?? 1) + direction * (source.advanceBy ?? 1),
    source.start ?? 1,
    source.end ?? source.start ?? 1,
  );
}

export function resetVariableTextCurrent(source: VariableTextSource): number {
  return source.start ?? 1;
}

export function detectVariableTextWarnings(
  template: string,
  mode: VariableTextMode | null | undefined,
): string[] {
  const warnings: string[] = [];
  const hasSerial = /\{Serial(?::[^}]*)?\}/.test(template);
  const hasDate = /\{Date(?::[^}]*)?\}/.test(template);
  const hasCsv = /\{CSV:[^}]+\}/.test(template);
  const hasCut = /\{Cut:[^}]+\}/.test(template);
  const hasConst = /\{Const:[^}]+\}/.test(template);
  const hasAny = hasSerial || hasDate || hasCsv || hasCut || hasConst;

  if (hasSerial && mode !== 'serial_number') warnings.push(i18n.t('notifications.variable_text.serial_outside_mode', { placeholder: '{Serial}' }));
  if (hasDate && mode !== 'date_time') warnings.push(i18n.t('notifications.variable_text.date_outside_mode', { placeholder: '{Date:...}' }));
  if (hasCsv && mode !== 'merge_csv') warnings.push(i18n.t('notifications.variable_text.csv_outside_mode', { placeholder: '{CSV:...}' }));
  if (hasCut && mode !== 'cut_setting') warnings.push(i18n.t('notifications.variable_text.cut_outside_mode', { placeholder: '{Cut:...}' }));
  if (!hasAny && mode && mode !== 'normal') warnings.push(i18n.t('notifications.variable_text.no_placeholders'));

  return warnings;
}
