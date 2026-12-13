import { useRef } from 'react';
import { NumberInput } from './NumberInput';

interface RangeInputProps {
  label: string;
  value: number;
  onChange: (value: number) => void;
  onCommit?: (value: number) => void;
  min: number;
  max: number;
  step?: number;
  numberCommit?: 'blur' | 'change';
  // Slider endpoints need not align with the numeric field's step size.
  sliderStep?: number | 'any';
  disabled?: boolean;
  inputWidthClassName?: string;
  testId?: string;
}

export function rangeTrackBackground(value: number, min: number, max: number): string {
  const percent = max > min
    ? Math.min(100, Math.max(0, ((value - min) / (max - min)) * 100))
    : 0;
  // Solid accent fill up to the value, recessed track after it.
  return `linear-gradient(to right, rgb(var(--bb-accent)) 0%, rgb(var(--bb-accent)) ${percent}%, rgb(var(--bb-track)) ${percent}%, rgb(var(--bb-track)) 100%)`;
}

/** Number field plus the cut-settings slider for bounded parameters. */
export function RangeInput({
  label,
  value,
  onChange,
  onCommit,
  min,
  max,
  step = 1,
  numberCommit,
  sliderStep = step,
  disabled,
  inputWidthClassName,
  testId,
}: RangeInputProps) {
  const commitPendingRef = useRef(false);

  const markChanged = (nextValue: number) => {
    commitPendingRef.current = true;
    onChange(nextValue);
  };

  const commitIfPending = (nextValue: number) => {
    if (!onCommit || !commitPendingRef.current) return;
    commitPendingRef.current = false;
    onCommit(nextValue);
  };

  return (
    <div className="flex flex-col gap-1.5">
      <NumberInput
        label={label}
        commit={numberCommit}
        value={value}
        onChange={(nextValue) => {
          markChanged(nextValue);
          commitIfPending(nextValue);
        }}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        inputWidthClassName={inputWidthClassName}
      />
      <input
        type="range"
        min={min}
        max={max}
        step={sliderStep}
        value={value}
        onChange={(event) => markChanged(Number(event.target.value))}
        onPointerUp={(event) => commitIfPending(Number(event.currentTarget.value))}
        onKeyUp={(event) => {
          if (
            event.key.startsWith('Arrow')
            || event.key === 'Home'
            || event.key === 'End'
            || event.key === 'PageUp'
            || event.key === 'PageDown'
          ) {
            commitIfPending(Number(event.currentTarget.value));
          }
        }}
        onBlur={(event) => commitIfPending(Number(event.currentTarget.value))}
        disabled={disabled}
        aria-label={label}
        className="bb-range w-full disabled:cursor-not-allowed disabled:opacity-50"
        style={{ background: rangeTrackBackground(value, min, max) }}
        data-testid={testId}
      />
    </div>
  );
}
