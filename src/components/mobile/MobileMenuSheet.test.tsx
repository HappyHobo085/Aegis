import { render, screen, fireEvent } from '@testing-library/react';
import { describe, it, expect, vi } from 'vitest';
import { MobileMenuSheet } from './MobileMenuSheet';

function setup(over = {}) {
  const props = {
    onClose: vi.fn(),
    onBack: vi.fn(),
    onForward: vi.fn(),
    canGoBack: true,
    canGoForward: false,
    onHome: vi.fn(),
    onDownloads: vi.fn(),
    onSettings: vi.fn(),
    isCurrentSaved: false,
    canBookmark: true,
    onToggleBookmark: vi.fn(),
    onFind: vi.fn(),
    zoomPercent: '100%',
    onZoomIn: vi.fn(),
    onZoomOut: vi.fn(),
    onZoomReset: vi.fn(),
    ...over,
  };
  render(<MobileMenuSheet {...props} />);
  return props;
}

describe('MobileMenuSheet', () => {
  it('launches Home, Downloads, Settings', () => {
    const p = setup();
    fireEvent.click(screen.getByRole('button', { name: /^home$/i }));
    expect(p.onHome).toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: /downloads/i }));
    expect(p.onDownloads).toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: /settings/i }));
    expect(p.onSettings).toHaveBeenCalled();
  });
  it('has Back/Forward, disabled per the canGo flags', () => {
    const p = setup({ canGoBack: true, canGoForward: false });
    const back = screen.getByRole('button', { name: /back/i });
    const fwd = screen.getByRole('button', { name: /forward/i });
    expect(fwd).toBeDisabled();
    fireEvent.click(back);
    expect(p.onBack).toHaveBeenCalled();
  });
  it('shows the bookmark toggle and reflects saved state', () => {
    const p = setup({ isCurrentSaved: true });
    expect(screen.getByRole('button', { name: /remove bookmark/i })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /remove bookmark/i }));
    expect(p.onToggleBookmark).toHaveBeenCalled();
  });
  it('disables bookmarking when not bookmarkable', () => {
    setup({ canBookmark: false });
    expect(screen.getByRole('button', { name: /bookmark this page/i })).toBeDisabled();
  });
  it('fires Forward when it is available and Back is disabled when it is not', () => {
    const p = setup({ canGoBack: false, canGoForward: true });
    expect(screen.getByRole('button', { name: /back/i })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: /forward/i }));
    expect(p.onForward).toHaveBeenCalledTimes(1);
  });
  it('bookmarks the current page when it is not yet saved', () => {
    const p = setup({ isCurrentSaved: false });
    fireEvent.click(screen.getByRole('button', { name: /bookmark this page/i }));
    expect(p.onToggleBookmark).toHaveBeenCalledTimes(1);
  });
  it('opens find in page', () => {
    const p = setup();
    fireEvent.click(screen.getByRole('button', { name: /find in page/i }));
    expect(p.onFind).toHaveBeenCalledTimes(1);
  });
  it('shows the zoom level and drives zoom out, in and reset independently', () => {
    const p = setup({ zoomPercent: '125%' });
    expect(screen.getByText('125%')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Zoom out' }));
    expect([p.onZoomOut, p.onZoomIn, p.onZoomReset].map((f) => f.mock.calls.length)).toEqual([
      1, 0, 0,
    ]);
    fireEvent.click(screen.getByRole('button', { name: 'Zoom in' }));
    fireEvent.click(screen.getByRole('button', { name: 'Reset zoom' }));
    expect([p.onZoomOut, p.onZoomIn, p.onZoomReset].map((f) => f.mock.calls.length)).toEqual([
      1, 1, 1,
    ]);
  });
});
