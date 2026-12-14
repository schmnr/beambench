interface TextAreaProps {
  label: string;
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
  rows?: number;
  monospace?: boolean;
  describedBy?: string;
  placeholder?: string;
  maxLength?: number;
  required?: boolean;
}

export function TextArea({
  label,
  value,
  onChange,
  disabled,
  rows = 3,
  monospace = false,
  describedBy,
  placeholder,
  maxLength,
  required,
}: TextAreaProps) {
  return (
    <label className="grid gap-1 text-xs">
      <span className="text-bb-text-muted">{label}</span>
      <textarea
        value={value}
        onChange={(e) => onChange(e.target.value)}
        disabled={disabled}
        rows={rows}
        aria-describedby={describedBy}
        spellCheck={!monospace}
        placeholder={placeholder}
        maxLength={maxLength}
        required={required}
        className={`w-full resize-y rounded-bb-control border border-bb-control-border bg-bb-input px-2 py-1.5 text-label text-bb-text transition-colors hover:border-bb-text-muted disabled:cursor-not-allowed disabled:opacity-50 ${monospace ? 'font-mono' : ''}`}
      />
    </label>
  );
}
