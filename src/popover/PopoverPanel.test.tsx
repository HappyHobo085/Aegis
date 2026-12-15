import { describe, it, expect, vi, beforeEach } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';

vi.mock('../lib/surfaceApi', () => ({ picked: vi.fn().mockResolvedValue(undefined) }));

import { picked } from '../lib/surfaceApi';
import { PopoverPanel } from './PopoverPanel';
import type { PopoverSurfacePayload } from '../../shared/types';

const mockPicked = picked as ReturnType<typeof vi.fn>;

function payload(kind: string, extra: Record<string, unknown> = {}): PopoverSurfacePayload {
  return {
    id: 'test' as PopoverSurfacePayload['id'],
    rect: { x: 10, y: 20, width: 300, height: 200 },
    payload: { kind: kind as PopoverSurfacePayload['payload']['kind'], ...extra },
  };
}

beforeEach(() => {
  mockPicked.mockClear();
  mockPicked.mockResolvedValue(undefined);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});

describe('the popover surface panel router', () => {
  it('renders the payload it was given', () => {
    render(<PopoverPanel shown={payload('test', { note: 'hello' })} />);
    expect(screen.getByText(/popover surface: test/)).toBeTruthy();
    expect(screen.getByText(/"note": "hello"/)).toBeTruthy();
  });

  it('reports a row through picked(), never through ipc', async () => {
    const user = userEvent.setup();
    render(<PopoverPanel shown={payload('test')} />);
    await user.click(screen.getByRole('button', { name: /pick index 0/ }));
    expect(mockPicked).toHaveBeenCalledWith({ id: 'test', index: 0 });
  });

  it('routes the omnibox kind to the real dropdown, not to the gate panel', () => {
    render(
      <PopoverPanel
        shown={payload('address-omnibox', {
          suggestions: [
            {
              id: 'h1',
              kind: 'history',
              title: 'A page',
              url: 'https://example.com/',
              target: 'https://example.com/',
              titleMatches: [],
              urlMatches: [],
            },
          ],
          activeIndex: -1,
        })}
      />,
    );
    expect(screen.getByRole('listbox')).toBeTruthy();
    expect(screen.getAllByRole('option')).toHaveLength(1);
  });

  it('renders nothing for a kind it has no panel for, and says so', () => {
    const { container } = render(<PopoverPanel shown={payload('not-a-popover')} />);
    expect(container.querySelector('.popover')).toBeNull();
    expect(console.error).toHaveBeenCalledWith(
      expect.stringContaining('no panel for kind not-a-popover'),
    );
  });

  it('renders every popover that has moved onto the surface, from a minimal valid payload', () => {
    const SUGGESTION = {
      id: 'h1',
      kind: 'history',
      title: 'A page',
      url: 'https://example.com/',
      target: 'https://example.com/',
      titleMatches: [],
      urlMatches: [],
    };
    const minimal: Record<string, Record<string, unknown>> = {
      'address-omnibox': { suggestions: [SUGGESTION], activeIndex: -1 },
      'address-site': {
        host: 'example.com',
        origin: 'https://example.com',
        httpsOnly: true,
        privateMode: false,
        permissions: [],
        canClear: true,
        canForget: false,
      },
      'adblock-shield': { enabled: true, host: 'example.com' },
      'zoom-indicator': { factor: 1.5 },
    };

    for (const kind of Object.keys(minimal)) {
      const { container } = render(
        <PopoverPanel
          shown={{
            id: kind as PopoverSurfacePayload['id'],
            rect: { x: 0, y: 0, width: 300, height: 200 },
            payload: { kind: kind as PopoverSurfacePayload['payload']['kind'], ...minimal[kind] },
          }}
        />,
      );
      expect(
        container.querySelector(
          '.omnibox, .site-identity, .adblock-shield__popover, .zoom-indicator__popover',
        ),
        `${kind} is registered but rendered nothing from its minimal payload`,
      ).not.toBeNull();
    }
  });

  it('does not throw on a payload whose kind is not even a string', () => {
    const shown = payload('test');
    (shown.payload as { kind: unknown }).kind = { evil: true };
    expect(() => render(<PopoverPanel shown={shown} />)).not.toThrow();
  });
});
