interface ReadoutProps {
  items: ReadonlyArray<{ label: string; value: string }>;
}

/** Inset block of large numerals. */
export function Readout({ items }: ReadoutProps) {
  return (
    <dl
      className="m-0 grid rounded-[9px] bg-bb-track shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))]"
      style={{ gridTemplateColumns: `repeat(${Math.max(items.length, 1)}, minmax(0, 1fr))` }}
    >
      {items.map((item, index) => (
        <div
          key={`${item.label}-${index}`}
          className={`flex flex-col px-2.5 pb-[7px] pt-1.5 ${
            index > 0 ? 'shadow-[inset_1px_0_0_rgb(var(--bb-button-border))]' : ''
          }`}
        >
          <dt className="text-hint font-bold text-bb-text-soft">{item.label}</dt>
          <dd className="m-0 text-readout tracking-[-0.02em] tabular-nums text-bb-text">{item.value}</dd>
        </div>
      ))}
    </dl>
  );
}
