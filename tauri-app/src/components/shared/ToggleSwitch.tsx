interface ToggleSwitchProps {
  active: boolean;
  activeColor?: string;
  onClick: () => void;
  disabled?: boolean;
  testId?: string;
  'aria-label'?: string;
  title?: string;
  /**
   * `switch`: a switch with a constant label ("Output"): role="switch" with
   * aria-checked instead of aria-pressed.
   */
  role?: 'switch';
  /** Id of the element that describes the switch (aria-describedby). */
  describedBy?: string;
}

/** Pill-style switch — the app's boolean control for panel headers and rows. */
export function ToggleSwitch({
  active,
  activeColor,
  onClick,
  disabled,
  testId,
  'aria-label': ariaLabel,
  title,
  role,
  describedBy,
}: ToggleSwitchProps) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={(e) => { e.stopPropagation(); onClick(); }}
      onContextMenu={(e) => { e.preventDefault(); e.stopPropagation(); }}
      className={`relative h-4 w-7 shrink-0 rounded-full p-0 transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${
        active
          ? (activeColor ?? 'bg-bb-accent hover:bg-bb-accent-hover')
          : 'bg-bb-track shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] hover:shadow-[inset_0_0_0_1px_rgb(var(--bb-text-muted))]'
      }`}
      data-testid={testId}
      aria-label={ariaLabel}
      role={role}
      aria-checked={role === 'switch' ? active : undefined}
      aria-pressed={role === 'switch' ? undefined : active}
      aria-describedby={describedBy}
      title={title}
    >
      <span className={`absolute left-[3px] top-[3px] h-2.5 w-2.5 rounded-full transition-transform ${
        active ? 'translate-x-3 bg-bb-on-accent' : 'translate-x-0 bg-bb-text-muted'
      }`} />
    </button>
  );
}
