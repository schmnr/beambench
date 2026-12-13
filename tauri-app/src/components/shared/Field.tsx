import { Children, cloneElement, isValidElement, useId } from 'react';
import type { ReactElement, ReactNode } from 'react';

interface FieldProps {
  label: ReactNode;
  hint?: ReactNode;
  error?: string;
  children: ReactNode;
  className?: string;
}

/** One row: label on the left, control on the right. */
export function Field({ label, hint, error, children, className }: FieldProps) {
  const errorId = useId();
  const hintId = useId();
  const describedBy = [error ? errorId : null, hint ? hintId : null].filter(Boolean).join(' ') || undefined;

  const only = Children.count(children) === 1 ? Children.toArray(children)[0] : null;
  const control =
    isValidElement(only) && typeof only.type === 'string'
      ? cloneElement(only as ReactElement<Record<string, unknown>>, {
          'aria-invalid': error ? true : undefined,
          'aria-describedby':
            [(only.props as Record<string, unknown>)['aria-describedby'], describedBy].filter(Boolean).join(' ') ||
            undefined,
        })
      : children;

  return (
    <div className={`flex flex-col gap-1 ${className ?? ''}`}>
      <div className="flex min-h-bb-control items-center gap-2">
        <span className="min-w-0 flex-1 text-label text-bb-text-soft">{label}</span>
        <div
          className={`flex min-w-0 items-center gap-1.5 rounded-bb-control ${
            error ? 'shadow-[0_0_0_1px_rgb(var(--bb-error))]' : ''
          }`}
        >
          {control}
        </div>
      </div>
      {hint ? (
        <p id={hintId} className="m-0 text-hint text-bb-text-muted">
          {hint}
        </p>
      ) : null}
      {error ? (
        <p id={errorId} role="alert" className="m-0 text-hint text-bb-error-fg">
          {error}
        </p>
      ) : null}
    </div>
  );
}
