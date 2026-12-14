import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { IconButton, iconButtonClass } from '../IconButton';

afterEach(cleanup);

const icon = <svg aria-hidden="true" />;

describe('IconButton', () => {
  it('is a plain button so it never submits a surrounding form', () => {
    const onSubmit = vi.fn((e: React.FormEvent) => e.preventDefault());
    render(<form onSubmit={onSubmit}><IconButton icon={icon} label="Plain" onClick={vi.fn()} /></form>);
    const button = screen.getByRole('button', { name: 'Plain' });
    expect(button).toHaveAttribute('type', 'button');
    fireEvent.click(button);
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it('has no aria-pressed unless pressed is given', () => {
    render(<IconButton icon={icon} label="Plain" onClick={vi.fn()} active />);
    expect(screen.getByRole('button', { name: 'Plain' })).not.toHaveAttribute('aria-pressed');
  });

  it('reports pressed through aria-pressed and draws the active look', () => {
    const { rerender } = render(<IconButton icon={icon} label="Tool" onClick={vi.fn()} pressed size="rail" />);
    const btn = screen.getByRole('button', { name: 'Tool' });
    expect(btn).toHaveAttribute('aria-pressed', 'true');
    expect(btn).toHaveClass('bg-bb-accent/[0.14]', 'text-bb-accent');
    rerender(<IconButton icon={icon} label="Tool" onClick={vi.fn()} pressed={false} size="rail" />);
    expect(btn).toHaveAttribute('aria-pressed', 'false');
    expect(btn).not.toHaveClass('bg-bb-accent/[0.14]');
    expect(btn).toHaveClass('hover:bg-bb-hover');
  });

  it('the rail size is the mockup hit size with an 8 px radius', () => {
    render(<IconButton icon={icon} label="Rail" onClick={vi.fn()} size="rail" />);
    expect(screen.getByRole('button', { name: 'Rail' })).toHaveClass('w-9', 'h-[34px]', 'rounded-[8px]');
  });

  it('other sizes keep their look', () => {
    expect(iconButtonClass('sm', true, false)).toContain('bg-bb-accent/15');
    expect(iconButtonClass('sm', false, false)).toContain('rounded-bb-control');
  });

  it('a disabled button keeps its label as the native title', () => {
    render(<IconButton icon={icon} label="Off" onClick={vi.fn()} disabled size="rail" />);
    const btn = screen.getByRole('button', { name: 'Off' });
    expect(btn).toBeDisabled();
    expect(btn).toHaveAttribute('title', 'Off');
  });

  it('passes testId through as data-testid', () => {
    render(<IconButton icon={icon} label="Tagged" onClick={vi.fn()} testId="tagged-button" />);
    expect(screen.getByRole('button', { name: 'Tagged' })).toHaveAttribute('data-testid', 'tagged-button');
  });

  it('the header size is the 24 px panel header icon with a 6 px radius', () => {
    render(<IconButton icon={icon} label="Header" onClick={vi.fn()} size="header" />);
    expect(screen.getByRole('button', { name: 'Header' })).toHaveClass('w-6', 'h-6', 'rounded-[6px]');
  });
});
