import type { ReactNode, Ref } from 'react';
import { ChevronDown, ChevronRight } from '../../icons';

interface PartProps {
  title?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}

export function Panel({ title, actions, children, className }: PartProps) {
  return (
    <section
      className={`flex min-h-0 flex-col overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel ${className ?? ''}`}
    >
      {title !== undefined || actions ? (
        <header className="flex items-center gap-2 px-3.5 pt-2.5 text-title text-bb-text">
          {title !== undefined ? <h3 className="min-w-0 flex-1 text-title">{title}</h3> : <span className="flex-1" />}
          {actions}
        </header>
      ) : null}
      {children}
    </section>
  );
}

interface SectionProps extends PartProps {
  /** Marks the wide layout's bottom-bar group this section belongs to. */
  bottomSection?: string;
  /** Short note at the right of the heading row. */
  hint?: ReactNode;
  /** Test id for the section. */
  testId?: string;
  /** Test id for the heading row (title, hint and actions). */
  headerTestId?: string;
  /** A small icon before the title, drawn dim (never accent). */
  icon?: ReactNode;
  /**
   * With `onToggleExpanded`, the title is a button that shows or hides the body
   * (`aria-expanded`). The caller keeps the state.
   */
  expanded?: boolean;
  onToggleExpanded?: () => void;
  /** The section element (to scroll it into view). */
  ref?: Ref<HTMLDivElement>;
  /** Heading level of the title: 5 for a section nested inside another section. Default 4. */
  headingLevel?: 4 | 5;
}

export function Section({
  title,
  actions,
  hint,
  bottomSection,
  testId,
  headerTestId,
  icon,
  expanded = true,
  onToggleExpanded,
  ref,
  headingLevel = 4,
  children,
  className,
}: SectionProps) {
  const Heading = headingLevel === 5 ? 'h5' : 'h4';
  const iconMark = icon ? <span aria-hidden="true" className="flex shrink-0 text-bb-text-dim">{icon}</span> : null;
  let heading: ReactNode = null;
  if (title !== undefined && onToggleExpanded) {
    heading = (
      <Heading className="m-0 min-w-0 flex-1 text-label font-medium text-bb-text-muted">
        <button
          type="button"
          aria-expanded={expanded}
          onClick={onToggleExpanded}
          className="flex w-full items-center gap-1.5 text-left transition-colors hover:text-bb-text"
        >
          {iconMark}
          <span className="min-w-0 flex-1">{title}</span>
          {expanded
            ? <ChevronDown size={12} aria-hidden className="shrink-0 text-bb-text-dim" />
            : <ChevronRight size={12} aria-hidden className="shrink-0 text-bb-text-dim" />}
        </button>
      </Heading>
    );
  } else if (title !== undefined) {
    heading = iconMark ? (
      <Heading className="m-0 flex items-center gap-1.5 text-label font-medium text-bb-text-muted">
        {iconMark}
        {title}
      </Heading>
    ) : (
      <Heading className="m-0 text-label font-medium text-bb-text-muted">{title}</Heading>
    );
  }
  return (
    <div
      ref={ref}
      data-bottom-section={bottomSection}
      data-testid={testId}
      className={`flex flex-col gap-[7px] px-3.5 py-[9px] [&+&]:shadow-[inset_0_1px_0_rgb(var(--bb-border))] ${className ?? ''}`}
    >
      {title !== undefined || actions || hint ? (
        <div data-testid={headerTestId} className="flex min-h-[18px] flex-wrap items-center justify-between gap-x-2 gap-y-0.5">
          {heading}
          {hint ? <span className="ml-auto text-hint text-bb-text-dim">{hint}</span> : null}
          {actions}
        </div>
      ) : null}
      {onToggleExpanded && !expanded ? null : children}
    </div>
  );
}
