import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { createRef } from 'react';
import { TextInput } from '../TextInput';
import { TextArea } from '../TextArea';
import { Field } from '../Field';

afterEach(cleanup);

describe('TextInput deferred names', () => {
  it('keeps typing intact while the saved value is unchanged and commits once on blur', () => {
    const save = vi.fn();
    const { rerender } = render(<TextInput label="Name" value="Rectangle" onChange={save} commitOnBlur />);
    const input = screen.getByRole('textbox');
    fireEvent.change(input, { target: { value: 'P' } });
    rerender(<TextInput label="Name" value="Rectangle" onChange={save} commitOnBlur />);
    expect(input).toHaveProperty('value', 'P');
    fireEvent.change(input, { target: { value: 'Panel' } });
    expect(save).not.toHaveBeenCalled();
    fireEvent.blur(input);
    expect(save).toHaveBeenCalledExactlyOnceWith('Panel');
    rerender(<TextInput label="Name" value="Panel" onChange={save} commitOnBlur />);
    expect(input).toHaveProperty('value', 'Panel');
  });

  it('commits on Enter without interrupting IME composition', () => {
    const save = vi.fn();
    render(<TextInput label="Name" value="Rectangle" onChange={save} commitOnBlur />);
    const input = screen.getByRole('textbox');
    input.focus();
    fireEvent.change(input, { target: { value: 'Panel' } });
    fireEvent.keyDown(input, { key: 'Enter', isComposing: true });
    expect(save).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(save).toHaveBeenCalledExactlyOnceWith('Panel');
  });

  it('does not carry a draft into a different selected object', () => {
    const save = vi.fn();
    const { rerender } = render(<TextInput key="one" label="Name" value="Rectangle" onChange={save} commitOnBlur />);
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Draft' } });
    rerender(<TextInput key="two" label="Name" value="Circle" onChange={save} commitOnBlur />);
    expect(screen.getByRole('textbox')).toHaveProperty('value', 'Circle');
    fireEvent.blur(screen.getByRole('textbox'));
    expect(save).not.toHaveBeenCalled();
  });

  it('preserves immediate updates for ordinary controlled fields', () => {
    const change = vi.fn();
    render(<TextInput label="Name" value="Rectangle" onChange={change} />);
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Panel' } });
    expect(change).toHaveBeenCalledExactlyOnceWith('Panel');
  });

  it('shows an optional placeholder and input width, keeping the default width otherwise', () => {
    const { rerender } = render(<TextInput label="Name" value="" onChange={vi.fn()} />);
    const input = screen.getByRole('textbox', { name: 'Name' });
    expect(input).not.toHaveAttribute('placeholder');
    expect(input.className).toContain('w-32');
    rerender(<TextInput label="Name" value="" onChange={vi.fn()} placeholder="Test · A1" inputWidthClassName="min-w-0 flex-1" />);
    expect(input).toHaveAttribute('placeholder', 'Test · A1');
    expect(input.className).toContain('min-w-0 flex-1');
    expect(input.className).not.toContain('w-32');
  });
});

describe('TextInput autoFocus', () => {
  it('focuses the field when it appears only when asked', () => {
    const { unmount } = render(<TextInput label="Name" value="" onChange={vi.fn()} autoFocus />);
    expect(document.activeElement).toBe(screen.getByRole('textbox', { name: 'Name' }));
    unmount();
    render(<TextInput label="Name" value="" onChange={vi.fn()} />);
    expect(document.activeElement).not.toBe(screen.getByRole('textbox', { name: 'Name' }));
  });
});

describe('TextInput form options', () => {
  it('passes type, placeholder, length limit, required and a ref to the input', () => {
    const ref = createRef<HTMLInputElement>();
    render(<TextInput label="Email" value="" onChange={vi.fn()} type="email" placeholder="you@example.com"
      maxLength={20} required inputRef={ref} />);
    const input = screen.getByLabelText('Email');
    expect(input).toHaveProperty('type', 'email');
    expect(input.getAttribute('placeholder')).toBe('you@example.com');
    expect(input.getAttribute('maxlength')).toBe('20');
    expect(input).toHaveProperty('required', true);
    expect(ref.current).toBe(input);
  });

  it('keeps the plain row field when no option is given', () => {
    render(<TextInput label="Name" value="" onChange={vi.fn()} />);
    const input = screen.getByLabelText('Name');
    expect(input).toHaveProperty('type', 'text');
    expect(input.hasAttribute('placeholder')).toBe(false);
    expect(input.hasAttribute('maxlength')).toBe(false);
    expect(input.className).toContain('w-32');
  });

  it('stacks the label above a full-width field', () => {
    render(<TextInput label="Title" value="" onChange={vi.fn()} stacked />);
    const input = screen.getByLabelText('Title');
    expect(input.className).toContain('w-full');
  });

  it('inside a Field renders only the input, named and described by the Field', () => {
    const change = vi.fn();
    render(
      <Field label="Brand and model" error="Enter the model.">
        <TextInput label="Brand and model" value="" onChange={change} inputWidthClassName="w-64" />
      </Field>,
    );
    const input = screen.getByRole('textbox', { name: 'Brand and model' });
    expect(screen.getAllByText('Brand and model')).toHaveLength(1);
    expect(input.getAttribute('aria-invalid')).toBe('true');
    expect(input.getAttribute('aria-describedby')).toBe(screen.getByRole('alert').id);
    expect(input.className).toContain('w-64');
    fireEvent.change(input, { target: { value: 'Acme' } });
    expect(change).toHaveBeenCalledExactlyOnceWith('Acme');
  });
});

describe('TextInput password, autocomplete and hidden label', () => {
  it('passes a password type and an autocomplete hint to the input', () => {
    render(<TextInput label="Token" value="" onChange={() => {}} type="password" autoComplete="off" />);
    const input = screen.getByLabelText('Token');
    expect(input).toHaveAttribute('type', 'password');
    expect(input).toHaveAttribute('autocomplete', 'off');
  });

  it('leaves autocomplete unset when not given', () => {
    render(<TextInput label="Name" value="" onChange={() => {}} />);
    expect(screen.getByRole('textbox', { name: 'Name' })).not.toHaveAttribute('autocomplete');
  });

  it('renders only the field, named by its label, when the label is hidden', () => {
    const { container } = render(
      <TextInput label="Command" value="" onChange={() => {}} placeholder="Command" labelHidden inputWidthClassName="flex-1" />,
    );
    const input = screen.getByRole('textbox', { name: 'Command' });
    expect(container.querySelector('label')).toBeNull();
    expect(container.firstElementChild).toBe(input);
    expect(input).toHaveClass('flex-1');
  });
});

describe('TextArea form options', () => {
  it('passes placeholder, length limit and required to the text area', () => {
    render(<TextArea label="Notes" value="" onChange={vi.fn()} placeholder="Anything else" maxLength={50} required />);
    const area = screen.getByLabelText('Notes');
    expect(area.getAttribute('placeholder')).toBe('Anything else');
    expect(area.getAttribute('maxlength')).toBe('50');
    expect(area).toHaveProperty('required', true);
  });
});
