import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Section } from '../shared/Panel';
import { Button } from '../shared/Button';

interface ContextualToolSectionProps {
  title: string;
  icon: ReactNode;
  children: ReactNode;
  testId: string;
  /** Section class from the Properties card (flush in a tool card, a block in the selection flow). */
  className?: string;
}

/**
 * Shared in-panel shell for canvas tools and selection modifiers: a Section whose
 * heading collapses the body (open by default, kept per mount).
 */
export function ContextualToolSection({
  title,
  icon,
  children,
  testId,
  className,
}: ContextualToolSectionProps) {
  const [expanded, setExpanded] = useState(true);
  const sectionRef = useRef<HTMLDivElement>(null);

  // Contextual controls are appended after the object's regular properties and
  // can otherwise open below the visible part of a long inspector. Reveal the
  // section whenever a new tool workflow mounts (or replaces another one).
  useEffect(() => {
    const section = sectionRef.current;
    if (!section || typeof section.scrollIntoView !== 'function') return;
    const frame = window.requestAnimationFrame(() => {
      section.scrollIntoView({
        behavior: window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth',
        block: 'start',
        inline: 'nearest',
      });
    });
    return () => window.cancelAnimationFrame(frame);
  }, [testId]);

  return (
    <Section
      ref={sectionRef}
      testId={testId}
      title={title}
      icon={icon}
      expanded={expanded}
      onToggleExpanded={() => setExpanded((current) => !current)}
      className={`scroll-mt-2 ${className ?? ''}`}
    >
      {children}
    </Section>
  );
}

export interface ContextualToolActionsProps {
  onCancel: () => void;
  onApply: () => void;
  applyDisabled?: boolean;
  applyTestId?: string;
}

/** Cancel (quiet) then Apply (primary), at the end of a modifier section. */
export function ContextualToolActions({
  onCancel,
  onApply,
  applyDisabled = false,
  applyTestId,
}: ContextualToolActionsProps) {
  const { t } = useTranslation();
  return (
    <div className="flex justify-end gap-1.5 pt-1">
      <Button tone="quiet" onClick={onCancel}>
        {t('common.cancel')}
      </Button>
      <Button tone="primary" data-testid={applyTestId} onClick={onApply} disabled={applyDisabled}>
        {t('common.apply')}
      </Button>
    </div>
  );
}
