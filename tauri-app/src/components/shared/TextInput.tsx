import { useState, type Ref } from 'react';
import { useFieldControl } from './Field';

interface TextInputProps {
  label: string;
  value: string;
  onChange: (value: string) => void;
  onBlur?: () => void;
  onKeyDown?: (event: React.KeyboardEvent<HTMLInputElement>) => void;
  disabled?: boolean;
  commitOnBlur?: boolean;
  /** Focus the field when it appears (an inline name field opened by a button). */
  autoFocus?: boolean;
  'data-testid'?: string;
  /** Native type for text-like values (the keyboard and validation follow it). Default text. */
  type?: 'text' | 'email' | 'url' | 'password' | 'search' | 'number';
  /** Native constraints for numeric drafts that can be empty while editing. */
  min?: number;
  step?: number | 'any';
  inputMode?: 'decimal' | 'numeric';
  /** Native autocomplete hint, such as `off` for an address or token the browser should not offer. */
  autoComplete?: string;
  /**
   * No visible label: the field alone, named by `label` (its placeholder usually
   * says the same), for a field whose row already says what it is for.
   */
  labelHidden?: boolean;
  placeholder?: string;
  maxLength?: number;
  required?: boolean;
  inputRef?: Ref<HTMLInputElement>;
  /** Label above a full-width field, for free text in a form. Default: label left, field right. */
  stacked?: boolean;
  /** Width of the field in a row or inside a Field. Default `w-32`. */
  inputWidthClassName?: string;
}

const FIELD_CLASS =
  'h-bb-control rounded-bb-control border border-bb-control-border bg-bb-input px-2 text-label text-bb-text transition-colors hover:border-bb-text-muted disabled:cursor-not-allowed disabled:opacity-50';

const STACKED_WIDTH = 'w-full min-w-0';

/**
 * A text field. Inside a `Field` it renders only the input, named and
 * described by the Field (its own `label` is then not shown).
 */
export function TextInput({
  label,
  value,
  onChange,
  onBlur,
  onKeyDown,
  disabled,
  commitOnBlur = false,
  autoFocus,
  'data-testid': testId,
  type = 'text',
  min,
  step,
  inputMode,
  placeholder,
  maxLength,
  required,
  inputRef,
  stacked = false,
  inputWidthClassName = 'w-32',
  autoComplete,
  labelHidden = false,
}: TextInputProps) {
  const [draft, setDraft] = useState<string | null>(null);
  const field = useFieldControl();
  const input = (className: string) => (
    <input
      {...(field ?? {})}
      ref={inputRef}
      type={type}
      min={min}
      step={step}
      inputMode={inputMode}
      value={commitOnBlur ? draft ?? value : value}
      onChange={(e) => commitOnBlur ? setDraft(e.target.value) : onChange(e.target.value)}
      onBlur={() => {
        if (commitOnBlur && draft !== null && draft !== value) onChange(draft);
        setDraft(null);
        onBlur?.();
      }}
      onKeyDown={(event) => {
        onKeyDown?.(event);
        if (commitOnBlur && !event.defaultPrevented && event.key === 'Enter' && !event.nativeEvent.isComposing) {
          event.currentTarget.blur();
        }
      }}
      disabled={disabled}
      autoFocus={autoFocus}
      placeholder={placeholder}
      maxLength={maxLength}
      required={required}
      autoComplete={autoComplete}
      aria-label={labelHidden && !field ? label : undefined}
      data-testid={testId}
      className={`${FIELD_CLASS} ${className}`}
    />
  );
  if (field || labelHidden) return input(inputWidthClassName);
  if (stacked) {
    return (
      <label className="grid gap-1 text-label">
        <span className="text-bb-text-muted">{label}</span>
        {input(STACKED_WIDTH)}
      </label>
    );
  }
  return (
    <label className="flex min-h-8 items-center justify-between gap-3 text-xs">
      <span className="text-bb-text-muted shrink-0">{label}</span>
      {input(inputWidthClassName)}
    </label>
  );
}
