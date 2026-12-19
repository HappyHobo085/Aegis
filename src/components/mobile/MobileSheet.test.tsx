import { render, screen, fireEvent } from '@testing-library/react';
import { describe, it, expect, vi } from 'vitest';
import { MobileSheet } from './MobileSheet';

describe('MobileSheet', () => {
  it('renders the title + body and closes via the back button', () => {
    const onClose = vi.fn();
    render(
      <MobileSheet title="History" onClose={onClose}>
        <p>body</p>
      </MobileSheet>,
    );
    expect(screen.getByRole('dialog', { name: 'History' })).toBeInTheDocument();
    expect(screen.getByText('body')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /close/i }));
    expect(onClose).toHaveBeenCalled();
  });

  const renderSheet = () => {
    const onClose = vi.fn();
    render(
      <MobileSheet title="History" onClose={onClose}>
        <p>body</p>
      </MobileSheet>,
    );
    const bar = screen.getByRole('heading', { name: 'History' }).parentElement as HTMLElement;
    bar.setPointerCapture = vi.fn();
    return { onClose, bar, dialog: screen.getByRole('dialog', { name: 'History' }) };
  };

  it('follows a downward drag on the header bar and closes when released past 80px', () => {
    const { onClose, bar, dialog } = renderSheet();
    fireEvent.pointerDown(bar, { clientY: 100, pointerId: 1 });
    expect(bar.setPointerCapture).toHaveBeenCalledWith(1);
    fireEvent.pointerMove(bar, { clientY: 150 });
    expect(dialog.style.transform).toBe('translateY(50px)');
    fireEvent.pointerMove(bar, { clientY: 200 });
    expect(dialog.style.transform).toBe('translateY(100px)');
    fireEvent.pointerUp(bar);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(dialog.style.transform).toBe('');
  });

  it('snaps back without closing when released at or under 80px', () => {
    const { onClose, bar, dialog } = renderSheet();
    fireEvent.pointerDown(bar, { clientY: 100, pointerId: 1 });
    fireEvent.pointerMove(bar, { clientY: 180 });
    expect(dialog.style.transform).toBe('translateY(80px)');
    fireEvent.pointerUp(bar);
    expect(onClose).not.toHaveBeenCalled();
    expect(dialog.style.transform).toBe('');
  });

  it('ignores upward drags and moves without a pointer-down, and cancel ends the drag', () => {
    const { onClose, bar, dialog } = renderSheet();
    fireEvent.pointerMove(bar, { clientY: 300 });
    expect(dialog.style.transform).toBe('');
    fireEvent.pointerDown(bar, { clientY: 100, pointerId: 1 });
    fireEvent.pointerMove(bar, { clientY: 40 });
    expect(dialog.style.transform).toBe('');
    fireEvent.pointerMove(bar, { clientY: 120 });
    expect(dialog.style.transform).toBe('translateY(20px)');
    fireEvent.pointerCancel(bar);
    expect(dialog.style.transform).toBe('');
    fireEvent.pointerMove(bar, { clientY: 400 });
    expect(dialog.style.transform).toBe('');
    expect(onClose).not.toHaveBeenCalled();
  });
});
