import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { Section } from '../shared/Panel';
import { Button } from '../shared/Button';
import { DialogButton, DialogFooter, DIALOG_TONE } from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';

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

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** Dialog size per modifier; the frame keeps it inside the window and the body scrolls. */
export interface ContextualDialogSize {
  width: number;
  height: number;
  minWidth: number;
  minHeight: number;
}

/**
 * A modifier shown either as a Properties section or as a modal dialog on the
 * shared movable frame. The same controls and actions in both.
 */
export function ContextualToolPresentation({
  presentation,
  title,
  icon,
  testId,
  dialogSize,
  className,
  onClose,
  actions,
  children,
}: {
  presentation: 'dialog' | 'properties';
  title: string;
  icon: ReactNode;
  testId: string;
  dialogSize: ContextualDialogSize;
  className?: string;
  onClose: () => void;
  actions: ContextualToolActionsProps;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  const bodyRef = useRef<HTMLDivElement>(null);
  const isDialog = presentation === 'dialog';

  // The frame focuses its backdrop; these dialogs have always opened on their first control.
  useEffect(() => {
    if (!isDialog) return;
    bodyRef.current?.querySelector<HTMLElement>(FOCUSABLE)?.focus();
  }, [isDialog]);

  if (!isDialog) {
    return (
      <ContextualToolSection title={title} icon={icon} testId={testId} className={className}>
        {children}
        <ContextualToolActions {...actions} />
      </ContextualToolSection>
    );
  }

  return createPortal(
    <MovableResizableDialogFrame
      title={title}
      titleId={titleId}
      initialWidth={dialogSize.width}
      initialHeight={dialogSize.height}
      minWidth={dialogSize.minWidth}
      minHeight={dialogSize.minHeight}
      onRequestClose={onClose}
      closeOnBackdropClick
      footer={
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.quiet} onClick={actions.onCancel}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.primary}
            data-testid={actions.applyTestId}
            onClick={actions.onApply}
            disabled={actions.applyDisabled}
          >
            {t('common.apply')}
          </DialogButton>
        </DialogFooter>
      }
    >
      <div ref={bodyRef} className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto px-[18px] py-3">
        {children}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
