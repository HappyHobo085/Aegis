import { describe, it, expect, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useDialog } from './useDialog';

function Dialog({ onClose }: { onClose: () => void }) {
  const ref = useDialog<HTMLDivElement>(onClose);
  return (
    <div>
      <button type="button">outside-before</button>
      <div ref={ref} role="dialog" aria-modal="true">
        <button type="button">first</button>
        <button type="button">last</button>
      </div>
    </div>
  );
}

describe('useDialog', () => {
  it('focuses the first focusable element on mount', () => {
    render(<Dialog onClose={vi.fn()} />);
    expect(screen.getByRole('button', { name: 'first' })).toHaveFocus();
  });

  it('calls onClose when Escape is pressed', async () => {
    const onClose = vi.fn();
    render(<Dialog onClose={onClose} />);
    await userEvent.keyboard('{Escape}');
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('traps Tab from the last element back to the first', async () => {
    render(<Dialog onClose={vi.fn()} />);
    const last = screen.getByRole('button', { name: 'last' });
    last.focus();
    await userEvent.tab();
    expect(screen.getByRole('button', { name: 'first' })).toHaveFocus();
  });

  it('traps Shift+Tab from the first element to the last', async () => {
    render(<Dialog onClose={vi.fn()} />);
    screen.getByRole('button', { name: 'first' }).focus();
    await userEvent.tab({ shift: true });
    expect(screen.getByRole('button', { name: 'last' })).toHaveFocus();
  });

  it('restores focus to the previously-focused element on unmount', async () => {
    const { rerender } = render(
      <div>
        <button type="button" data-testid="trigger">
          trigger
        </button>
      </div>,
    );
    const trigger = screen.getByTestId('trigger');
    trigger.focus();
    expect(trigger).toHaveFocus();
    rerender(
      <div>
        <button type="button" data-testid="trigger">
          trigger
        </button>
        <Dialog onClose={vi.fn()} />
      </div>,
    );
    expect(screen.getByRole('button', { name: 'first' })).toHaveFocus();
    rerender(
      <div>
        <button type="button" data-testid="trigger">
          trigger
        </button>
      </div>,
    );
    expect(trigger).toHaveFocus();
  });

  describe('always-mounted dialogs (the `open` prop)', () => {
    function PersistentDialog({ open }: { open: boolean }) {
      const ref = useDialog<HTMLDivElement>(() => {}, {}, open);
      if (!open) return null;
      return (
        <div ref={ref} role="dialog" aria-modal="true">
          <button type="button">first</button>
          <button type="button">last</button>
        </div>
      );
    }

    it('captures the focused element on EACH open, not just the first', () => {
      const outsideA = document.createElement('button');
      outsideA.textContent = 'outside-a';
      const outsideB = document.createElement('button');
      outsideB.textContent = 'outside-b';
      document.body.append(outsideA, outsideB);

      try {
        const { rerender } = render(<PersistentDialog open={false} />);

        outsideA.focus();
        expect(outsideA).toHaveFocus();
        rerender(<PersistentDialog open />);
        expect(screen.getByRole('button', { name: 'first' })).toHaveFocus();
        rerender(<PersistentDialog open={false} />);
        expect(outsideA).toHaveFocus();

        outsideB.focus();
        expect(outsideB).toHaveFocus();
        rerender(<PersistentDialog open />);
        expect(screen.getByRole('button', { name: 'first' })).toHaveFocus();
        rerender(<PersistentDialog open={false} />);
        expect(outsideB).toHaveFocus();
      } finally {
        outsideA.remove();
        outsideB.remove();
      }
    });

    it('restores focus to the element focused at the LAST open, not <body>', () => {
      const trigger = document.createElement('button');
      document.body.appendChild(trigger);
      try {
        const { rerender } = render(<PersistentDialog open={false} />);
        rerender(<PersistentDialog open />);
        expect(screen.getByRole('button', { name: 'first' })).toHaveFocus();
        rerender(<PersistentDialog open={false} />);

        trigger.focus();
        rerender(<PersistentDialog open />);
        expect(screen.getByRole('button', { name: 'first' })).toHaveFocus();
        rerender(<PersistentDialog open={false} />);
        expect(trigger).toHaveFocus();
        expect(document.body).not.toHaveFocus();
      } finally {
        trigger.remove();
      }
    });
  });
});
