import { useLayoutEffect, useState, type ComponentProps } from 'react';
import { RangeInput } from './RangeInput';

type CommitRangeInputProps = Omit<ComponentProps<typeof RangeInput>, 'onChange' | 'onCommit'> & {
  /** May return a promise that settles once the project has the value. */
  onCommit: (value: number) => unknown;
};

const COMMIT_ON_BLUR = 'blur' as const;

/** Follows the drag on screen and saves once, on release: one Undo step per change. */
export function CommitRangeInput({ value, onCommit, numberCommit = COMMIT_ON_BLUR, ...props }: CommitRangeInputProps) {
  const [live, setLive] = useState<number | null>(null);
  useLayoutEffect(() => setLive(null), [value]);

  const commit = (next: number) => {
    const release = () => setLive((current) => (current === next ? null : current));
    // Hold the new value until the project has it, so the slider does not jump back.
    const saving = next === value ? undefined : onCommit(next);
    if (saving instanceof Promise) void saving.then(release, release);
    else release();
  };

  return (
    <RangeInput
      {...props}
      value={live ?? value}
      onChange={setLive}
      onCommit={commit}
      numberCommit={numberCommit}
    />
  );
}
