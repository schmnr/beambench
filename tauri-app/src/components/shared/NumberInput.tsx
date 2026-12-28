import { useLayoutEffect, useState } from 'react';
import { numericExpression } from './numericExpression';
import { NumberStepper } from './NumberStepper';

const CLIPBOARD_TEXT = 'text/plain';

interface NumberInputProps {
  label: string;
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  inputWidthClassName?: string;
  onKeyDown?: (event: React.KeyboardEvent<HTMLInputElement>) => void;
  /**
   * `change` reports every edit (dialogs that preview live). `blur` reports
   * once, when the field is left or Enter is pressed, clamped to min/max:
   * for fields that save to the project, so typing `0.15` does not save 0,
   * 0.1 and then 0.15 as separate undo steps. Stepper arrows commit at once.
   */
  commit?: 'change' | 'blur';
  /** Test id for the number field. */
  testId?: string;
  /** Let a long label wrap onto a second line instead of pushing the field out of a narrow column. */
  wrapLabel?: boolean;
}

export function NumberInput({
  label,
  value,
  onChange,
  min,
  max,
  step = 1,
  disabled,
  inputWidthClassName = 'w-24',
  onKeyDown,
  commit = 'change',
  testId,
  wrapLabel = false,
}: NumberInputProps) {
  const [draft, setDraft] = useState<string | null>(null);
  // Before the browser can deliver a keystroke, or a later reset would wipe it.
  useLayoutEffect(() => setDraft(null), [value, disabled]);

  const expression = draft?.startsWith('=') ?? false;
  const commitValue = (text: string) => {
    setDraft(null);
    if (text.trim() === '') return;
    let next = numericExpression(text, value);
    if (next === null) return;
    if (min !== undefined) next = Math.max(min, next);
    if (max !== undefined) next = Math.min(max, next);
    if (next !== value) onChange(next);
  };

  return (
    <label className="flex min-h-8 items-center justify-between gap-3 text-xs">
      <span className={wrapLabel ? 'min-w-0 [overflow-wrap:anywhere] text-bb-text-muted' : 'text-bb-text-muted shrink-0'}>{label}</span>
      <NumberStepper
        expression={expression}
        onPaste={(event) => {
          const text = event.clipboardData.getData(CLIPBOARD_TEXT).trim();
          if (!expression && /[=+*/()-]/.test(text) && numericExpression(text, value) !== null && !Number.isFinite(Number(text))) {
            event.preventDefault();
            setDraft(text.startsWith('=') ? text : '=' + text);
          }
        }}
        value={draft ?? value}
        onChange={(e) => {
          if (expression && e.target.dataset.stepping !== 'true') {
            setDraft(e.target.value === '' ? null : e.target.value.startsWith('=') ? e.target.value : '=' + e.target.value);
          } else if (commit === 'change') {
            onChange(Number(e.target.value));
          } else if (e.target.dataset.stepping === 'true') {
            // The stepper arrows set the value programmatically: commit now.
            commitValue(e.target.value);
          } else {
            setDraft(e.target.value);
          }
        }}
        onBlur={(commit === 'blur' || expression) && draft !== null ? () => commitValue(draft) : undefined}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        data-testid={testId}
        onKeyDown={(event) => {
          if (!expression && !event.nativeEvent.isComposing && !event.ctrlKey && !event.metaKey && !event.altKey &&
              ['=', '*', '/', '+', '('].includes(event.key)) {
            event.preventDefault();
            const start = event.key === '=' ? '' : event.key === '(' ? '(' : (event.currentTarget.value || String(value)) + event.key;
            setDraft('=' + start);
            return;
          }
          if ((commit === 'blur' || expression) && draft !== null) {
            if (event.key === 'Enter') {
              if (expression) event.preventDefault();
              commitValue(draft);
            }
            if (event.key === 'Escape') setDraft(null);
          }
          onKeyDown?.(event);
        }}
        containerClassName={wrapLabel ? 'w-fit shrink-0' : undefined}
        className={`${inputWidthClassName} h-bb-control rounded-bb-control border border-bb-control-border bg-bb-input px-2 text-right text-label tabular-nums text-bb-text transition-colors hover:border-bb-text-muted disabled:cursor-not-allowed disabled:opacity-50`}
      />
    </label>
  );
}
