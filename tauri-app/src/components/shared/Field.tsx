import { Children, cloneElement, createContext, isValidElement, useContext, useId } from 'react';
import type { ReactElement, ReactNode } from 'react';

interface FieldProps {
  label: ReactNode;
  hint?: ReactNode;
  error?: string;
  children: ReactNode;
  className?: string;
}

export interface FieldControlProps {
  id: string;
  'aria-describedby'?: string;
  'aria-invalid'?: true;
}

const FieldControlContext = createContext<FieldControlProps | null>(null);

/**
 * For a custom control or a control-plus-unit group rendered inside a Field:
 * spread the result onto the element that should be named by the label.
 * Returns null outside a Field.
 */
export function useFieldControl(): FieldControlProps | null {
  return useContext(FieldControlContext);
}

/** One row: label on the left, control on the right. */
export function Field({ label, hint, error, children, className }: FieldProps) {
  const generatedId = useId();
  const errorId = useId();
  const hintId = useId();
  const describedBy = [error ? errorId : null, hint ? hintId : null].filter(Boolean).join(' ') || undefined;

  const only = Children.count(children) === 1 ? Children.toArray(children)[0] : null;
  const onlyProps = isValidElement(only) ? (only.props as Record<string, unknown>) : null;
  const ownId = onlyProps && typeof onlyProps.id === 'string' ? onlyProps.id : undefined;
  const controlId = ownId ?? generatedId;

  const wiring: FieldControlProps = {
    id: controlId,
    ...(describedBy ? { 'aria-describedby': describedBy } : {}),
    ...(error ? { 'aria-invalid': true as const } : {}),
  };

  const control =
    isValidElement(only) && onlyProps
      ? cloneElement(only as ReactElement<Record<string, unknown>>, {
          id: controlId,
          'aria-invalid': error ? true : onlyProps['aria-invalid'],
          'aria-describedby':
            [onlyProps['aria-describedby'], describedBy].filter(Boolean).join(' ') || undefined,
        })
      : children;

  return (
    <FieldControlContext.Provider value={wiring}>
      <div className={`flex flex-col gap-1 ${className ?? ''}`}>
        <div className="flex min-h-bb-control items-center gap-2">
          <label htmlFor={controlId} className="min-w-0 flex-1 text-label text-bb-text-soft">
            {label}
          </label>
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
    </FieldControlContext.Provider>
  );
}
