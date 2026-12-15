import { describe, it, expect, vi, beforeEach } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';

const start = vi.fn();
const stop = vi.fn();
let picked: ((p: { rule: string }) => void) | null = null;
let state: ((s: { active: boolean }) => void) | null = null;
const unsubscribe = vi.fn();
const unsubscribeState = vi.fn();
const onPicked = vi.fn((cb: (p: { rule: string }) => void) => {
  picked = cb;
  return unsubscribe;
});
const onState = vi.fn((cb: (s: { active: boolean }) => void) => {
  state = cb;
  return unsubscribeState;
});

vi.mock('../lib/ipcClient', () => ({
  aegis: {
    picker: {
      start: (...a: unknown[]) => start(...a),
      stop: (...a: unknown[]) => stop(...a),
      onPicked: (...a: unknown[]) => onPicked(...(a as [(p: { rule: string }) => void])),
      onState: (...a: unknown[]) => onState(...(a as [(s: { active: boolean }) => void])),
    },
  },
}));

vi.mock('../lib/toast', () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));
import { toast } from '../lib/toast';

import { PickerButton } from './PickerButton';

const btn = (): HTMLElement => screen.getByRole('button', { name: /pick element to hide/i });

beforeEach(() => {
  vi.clearAllMocks();
  picked = null;
  state = null;
  start.mockResolvedValue({ ok: true, active: true });
  stop.mockResolvedValue({ ok: true, active: false });
});

const emitPicked = (rule: string): void => {
  expect(picked, 'component never subscribed to picker.picked').not.toBeNull();
  picked?.({ rule });
};

const emitState = (active: boolean): void => {
  expect(state, 'component never subscribed to picker.state').not.toBeNull();
  state?.({ active });
};

describe('PickerButton', () => {
  it('renders a button to pick an element to hide', () => {
    render(<PickerButton />);
    expect(btn()).toBeInTheDocument();
  });

  it('subscribes to picker.picked on mount', () => {
    render(<PickerButton />);
    expect(onPicked).toHaveBeenCalledTimes(1);
  });

  it('subscribes to picker.state on mount', () => {
    render(<PickerButton />);
    expect(onState).toHaveBeenCalledTimes(1);
  });

  it('clicking calls aegis.picker.start', async () => {
    render(<PickerButton />);
    await userEvent.click(btn());
    expect(start).toHaveBeenCalledTimes(1);
  });

  it('toasts the rule from the picker.picked EVENT, not from start()s return value', async () => {
    render(<PickerButton />);
    await userEvent.click(btn());
    await waitFor(() => expect(start).toHaveBeenCalled());
    expect(start.mock.results[0]?.value).toBeDefined();
    expect(toast.success).not.toHaveBeenCalled();

    emitPicked('example.com##.ad');
    expect(toast.success).toHaveBeenCalledWith(expect.stringContaining('example.com##.ad'));
  });

  it('does NOT toast from start() even if a rule appears on its reply', async () => {
    start.mockResolvedValue({ ok: true, active: true, rule: 'sneaky.test##.ad' });
    render(<PickerButton />);
    await userEvent.click(btn());
    await waitFor(() => expect(start).toHaveBeenCalled());
    expect(toast.success).not.toHaveBeenCalled();
  });

  it('does not toast when the pick is cancelled (no rule event ever arrives)', async () => {
    render(<PickerButton />);
    await userEvent.click(btn());
    await waitFor(() => expect(start).toHaveBeenCalled());
    expect(toast.success).not.toHaveBeenCalled();
  });

  it('stays usable while the user is still choosing (the event is not awaited)', async () => {
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    await waitFor(() => expect(b).toBeEnabled());
    expect(b).toBeEnabled();
    emitPicked('late.test##.ad');
    expect(toast.success).toHaveBeenCalledWith(expect.stringContaining('late.test##.ad'));
  });

  it('unsubscribes on unmount so a late pick cannot toast into nothing', () => {
    const { unmount } = render(<PickerButton />);
    expect(onPicked).toHaveBeenCalledTimes(1);
    unmount();
    expect(unsubscribe).toHaveBeenCalledTimes(1);
  });

  it('unsubscribes from picker.state on unmount too', () => {
    const { unmount } = render(<PickerButton />);
    expect(onState).toHaveBeenCalledTimes(1);
    unmount();
    expect(unsubscribeState).toHaveBeenCalledTimes(1);
  });

  it('disables itself only while the start() round trip is in flight', async () => {
    let resolveStart: (v: { ok: boolean; active: boolean }) => void = () => {};
    start.mockReturnValue(
      new Promise<{ ok: boolean; active: boolean }>((res) => {
        resolveStart = res;
      }),
    );
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    expect(b).toBeDisabled();
    resolveStart({ ok: true, active: true });
    await waitFor(() => expect(b).toBeEnabled());
  });

  it('is not pressed before anything is armed', () => {
    render(<PickerButton />);
    expect(btn()).toHaveAttribute('aria-pressed', 'false');
  });

  it('is pressed once the core reports the overlay is armed', async () => {
    render(<PickerButton />);
    await userEvent.click(btn());
    await waitFor(() => expect(btn()).toHaveAttribute('aria-pressed', 'true'));
  });

  it('a second click calls picker.stop, not picker.start', async () => {
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'true'));

    await userEvent.click(b);
    await waitFor(() => expect(stop).toHaveBeenCalledTimes(1));
    expect(start).toHaveBeenCalledTimes(1);
  });

  it('clicking while armed un-presses it', async () => {
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'true'));
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'false'));
  });

  it('the picker can be re-armed after a stop', async () => {
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'true'));
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'false'));

    await userEvent.click(b);
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'true'));
  });

  it('an Escape in the page un-presses the button', async () => {
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'true'));

    emitState(false);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'false'));
    await userEvent.click(b);
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2));
    expect(stop).not.toHaveBeenCalled();
  });

  it('a pick in the page un-presses the button', async () => {
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'true'));

    emitState(false);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'false'));
  });

  it('does NOT press itself when the core had nowhere to inject', async () => {
    start.mockResolvedValue({ ok: false, active: false });
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    await waitFor(() => expect(start).toHaveBeenCalled());
    expect(b).toHaveAttribute('aria-pressed', 'false');
  });

  it('a stop is pressed off by the core even if the reply said nothing', async () => {
    stop.mockResolvedValue({ ok: false, active: false });
    render(<PickerButton />);
    const b = btn();
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'true'));
    await userEvent.click(b);
    await waitFor(() => expect(b).toHaveAttribute('aria-pressed', 'false'));
  });
});
