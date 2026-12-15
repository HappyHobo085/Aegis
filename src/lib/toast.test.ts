import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import {
  toast,
  subscribeToasts,
  __resetToasts,
  dismissToast,
  pauseToast,
  resumeToast,
  confirm,
  registerConfirmHandler,
  type ToastItem,
} from './toast';

describe('toast actions', () => {
  beforeEach(() => __resetToasts());

  it('attaches an action to the toast', () => {
    let latest: ToastItem[] = [];
    const off = subscribeToasts((t) => (latest = t));
    toast.info('saved', { action: { label: 'Undo', onClick: () => {} } });
    expect(latest[0].action?.label).toBe('Undo');
    off();
  });

  it('respects a custom duration', () => {
    vi.useFakeTimers();
    let latest: ToastItem[] = [];
    const off = subscribeToasts((t) => (latest = t));
    toast.info('x', { durationMs: 6000 });
    vi.advanceTimersByTime(4000);
    expect(latest).toHaveLength(1);
    vi.advanceTimersByTime(2000);
    expect(latest).toHaveLength(0);
    off();
    vi.useRealTimers();
  });
});

describe('the auto-dismiss timer', () => {
  let latest: ToastItem[] = [];
  let off = () => {};

  beforeEach(() => {
    __resetToasts();
    latest = [];
    off = subscribeToasts((t) => (latest = t));
    vi.useFakeTimers();
  });

  afterEach(() => {
    off();
    vi.useRealTimers();
  });

  it('clears the pending timer when a toast is dismissed by hand', () => {
    toast.info('manual');
    const id = latest[0].id;
    expect(vi.getTimerCount()).toBe(1);

    dismissToast(id);

    expect(vi.getTimerCount()).toBe(0);
    expect(latest).toHaveLength(0);
  });

  it('suspends the countdown on pause and restarts it on resume', () => {
    toast.info('hovered', { durationMs: 4000 });
    const id = latest[0].id;

    pauseToast(id);
    expect(vi.getTimerCount()).toBe(0);
    expect(latest).toHaveLength(1);

    vi.advanceTimersByTime(60_000);
    expect(latest).toHaveLength(1);

    resumeToast(id);
    expect(vi.getTimerCount()).toBe(1);

    vi.advanceTimersByTime(4000);
    expect(latest).toHaveLength(0);
  });

  it('ignores a resume for a toast whose timer is still running', () => {
    toast.info('not paused');
    const id = latest[0].id;

    resumeToast(id);
    expect(vi.getTimerCount()).toBe(1);

    vi.advanceTimersByTime(4000);
    expect(latest).toHaveLength(0);
  });

  it('is a no-op to resume a toast that no longer exists', () => {
    expect(vi.getTimerCount()).toBe(0);
    resumeToast(4242);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('pausing a toast that has already gone is harmless', () => {
    pauseToast(4242);
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe('confirm', () => {
  beforeEach(() => __resetToasts());
  afterEach(() => registerConfirmHandler(null));

  it('routes to the registered handler, with the destructive flag when given', async () => {
    const handler = vi.fn().mockReturnValue(true);
    registerConfirmHandler(handler);

    expect(await confirm('Delete this workspace?')).toBe(true);
    expect(handler).toHaveBeenCalledWith('Delete this workspace?');

    expect(await confirm('Delete?', { destructive: true })).toBe(true);
    expect(handler).toHaveBeenLastCalledWith('Delete?', true);

    expect(handler).toHaveBeenCalledTimes(2);
  });

  it('falls back to the platform dialog when no handler is registered', async () => {
    const native = vi.spyOn(window, 'confirm').mockReturnValue(true);
    try {
      await expect(confirm('Proceed?')).resolves.toBe(true);
      expect(native).toHaveBeenCalledWith('Proceed?');
    } finally {
      native.mockRestore();
    }
  });
});
