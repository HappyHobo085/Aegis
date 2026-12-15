import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { render, screen, act, fireEvent, waitFor } from '@testing-library/react';
import { CommandPalette } from './CommandPalette';
import type { PaletteResult } from '../lib/commandPaletteData';

const {
  getTabResults,
  getBookmarkResults,
  getHistoryResults,
  getActionResults,
  getSettingsResults,
  getRecent,
  addRecent,
} = vi.hoisted(() => ({
  getTabResults: vi.fn(),
  getBookmarkResults: vi.fn(),
  getHistoryResults: vi.fn(),
  getActionResults: vi.fn(),
  getSettingsResults: vi.fn(),
  getRecent: vi.fn(),
  addRecent: vi.fn(),
}));

vi.mock('../lib/commandPaletteData', () => ({
  getTabResults,
  getBookmarkResults,
  getHistoryResults,
  getActionResults,
  getSettingsResults,
}));

vi.mock('../lib/recentActions', () => ({ getRecent, addRecent }));

vi.mock('../hooks/useChromeSurfaces', () => ({ useChromeSurface: () => {} }));

function result(
  over: Partial<PaletteResult> & Pick<PaletteResult, 'id' | 'title' | 'category'>,
): PaletteResult {
  return { action: vi.fn(), ...over };
}

function actionResult(id: string, title: string, subtitle?: string): PaletteResult {
  return result({ id, title, subtitle, category: 'actions' });
}

const TABS: PaletteResult[] = [
  result({
    id: 'tab:1',
    title: 'Example Domain',
    subtitle: 'https://example.com',
    category: 'tabs',
  }),
  result({
    id: 'tab:2',
    title: 'Rust Book',
    subtitle: 'https://doc.rust-lang.org',
    category: 'tabs',
  }),
];
const BOOKMARKS: PaletteResult[] = [
  result({ id: 'bm:1', title: 'Aegis repo', category: 'bookmarks' }),
];
const HISTORY: PaletteResult[] = [result({ id: 'hist:1', title: 'Old news', category: 'history' })];
const ACTIONS: PaletteResult[] = [actionResult('action.reload', 'Reload', 'Refresh this page')];
const SETTINGS: PaletteResult[] = [
  result({ id: 'settings.sync', title: 'Sync settings', category: 'settings' }),
];

function seedAll() {
  getTabResults.mockResolvedValue(TABS);
  getBookmarkResults.mockResolvedValue(BOOKMARKS);
  getHistoryResults.mockResolvedValue(HISTORY);
  getActionResults.mockReturnValue(ACTIONS);
  getSettingsResults.mockReturnValue(SETTINGS);
}

async function typeQuery(text: string) {
  fireEvent.change(input(), { target: { value: text } });
  await waitFor(() => expect(getTabResults).toHaveBeenCalled());
  await waitFor(() => expect(options().length).toBeGreaterThan(0));
}

async function settle() {
  await waitFor(() => expect(getTabResults).toHaveBeenCalled());
}

const options = () => screen.getAllByRole('option');
const selected = () => screen.getByRole('option', { selected: true });
const input = () => screen.getByRole('searchbox', { name: 'Search commands' });

beforeEach(() => {
  vi.clearAllMocks();
  Element.prototype.scrollIntoView = vi.fn();
  seedAll();
  getRecent.mockReturnValue([]);
});

describe('CommandPalette — visibility and dialog semantics', () => {
  it('renders nothing at all when closed', () => {
    const { container } = render(<CommandPalette open={false} viewId={1} onClose={vi.fn()} />);
    expect(container).toBeEmptyDOMElement();
  });

  it('exposes a modal dialog labelled "Command palette"', () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    const dialog = screen.getByRole('dialog');
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    const labelId = dialog.getAttribute('aria-labelledby');
    expect(labelId).toBeTruthy();
    expect(document.getElementById(labelId!)).toHaveTextContent('Command palette');
  });

  it('names the search field and the list for assistive tech', () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    expect(input()).toBeInTheDocument();
    expect(screen.getByRole('listbox', { name: 'Commands' })).toBeInTheDocument();
  });
});

describe('CommandPalette — results and grouping', () => {
  it('shows a "No results." empty state when nothing matches', () => {
    getActionResults.mockReturnValue([]);
    getSettingsResults.mockReturnValue([]);
    getTabResults.mockResolvedValue([]);
    getBookmarkResults.mockResolvedValue([]);
    getHistoryResults.mockResolvedValue([]);
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    expect(screen.getByText('No results.')).toBeInTheDocument();
    expect(screen.queryAllByRole('option')).toHaveLength(0);
  });

  it('groups results under one header per section, in the fixed section order', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    await typeQuery('e');
    const labels = [...document.querySelectorAll('.command-palette__section-header')].map(
      (el) => el.textContent?.trim() ?? '',
    );
    expect(labels).toEqual(['Tabs', 'Bookmarks', 'History', 'Actions', 'Settings']);
  });

  it('debounces the three async getters but not the two synchronous ones', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    expect(getActionResults).toHaveBeenCalled();
    expect(getSettingsResults).toHaveBeenCalled();
    expect(getTabResults).not.toHaveBeenCalled();

    await settle();
    expect(getTabResults).toHaveBeenCalledTimes(1);
    expect(getBookmarkResults).toHaveBeenCalledTimes(1);
    expect(getHistoryResults).toHaveBeenCalledTimes(1);
  });

  it('marks up the fuzzy-matched characters only for a non-empty query', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    await settle();
    await waitFor(() => expect(options().length).toBeGreaterThan(0));
    expect(document.querySelectorAll('mark.command-palette__highlight')).toHaveLength(0);

    await typeQuery('Exa');
    const marks = [...document.querySelectorAll('mark.command-palette__highlight')].map(
      (m) => m.textContent,
    );
    expect(marks).toEqual(['E', 'x', 'a']);
  });
});

describe('CommandPalette — the listbox is reachable from the search field', () => {
  it('points the field at the listbox, and announces the row the arrow keys land on', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    await typeQuery('e');
    const box = screen.getByRole('listbox', { name: 'Commands' });

    expect(input()).toHaveAttribute('aria-controls', box.id);
    expect(box.id).not.toBe('');

    expect(input().getAttribute('aria-activedescendant')).toBe(options()[0].id);

    await act(async () => {
      fireEvent.keyDown(input(), { key: 'ArrowDown' });
    });
    expect(selected()).toBe(options()[1]);
    expect(input().getAttribute('aria-activedescendant')).toBe(options()[1].id);
    expect(document.getElementById(input().getAttribute('aria-activedescendant')!)).toBe(
      options()[1],
    );
  });

  it('announces nothing while there is nothing to announce', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    await typeQuery('e');
    await act(async () => {
      fireEvent.keyDown(input(), { key: 'ArrowDown' });
      fireEvent.keyDown(input(), { key: 'ArrowDown' });
    });
    expect(input().hasAttribute('aria-activedescendant')).toBe(true);

    getActionResults.mockReturnValue([]);
    getSettingsResults.mockReturnValue([]);
    getTabResults.mockResolvedValue([]);
    getBookmarkResults.mockResolvedValue([]);
    getHistoryResults.mockResolvedValue([]);
    await act(async () => {
      fireEvent.change(input(), { target: { value: 'zzz' } });
    });
    await waitFor(() => expect(screen.queryAllByRole('option')).toHaveLength(0));
    expect(input().hasAttribute('aria-activedescendant')).toBe(false);
  });

  it('gives every option a distinct id, and owns them directly', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    await typeQuery('e');
    const ids = options().map((o) => o.id);
    expect(ids.every((id) => id !== '')).toBe(true);
    expect(new Set(ids).size).toBe(ids.length);

    const box = screen.getByRole('listbox', { name: 'Commands' });
    const unroled = [...box.children].filter((c) => c.tagName === 'LI' && !c.getAttribute('role'));
    expect(unroled).toHaveLength(0);
  });
});

describe('CommandPalette — keyboard navigation', () => {
  it('starts on the first option and wraps in both directions', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    await typeQuery('e');
    expect(selected()).toBe(options()[0]);

    await act(async () => {
      fireEvent.keyDown(input(), { key: 'ArrowDown' });
    });
    expect(selected()).toBe(options()[1]);

    await act(async () => {
      fireEvent.keyDown(input(), { key: 'ArrowUp' });
      fireEvent.keyDown(input(), { key: 'ArrowUp' });
    });
    expect(selected()).toBe(options()[options().length - 1]);
  });

  it('selects an option on hover, mirroring what Enter would run', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    await typeQuery('e');
    const third = options()[2];
    expect(third).toHaveAttribute('aria-selected', 'false');
    await act(async () => {
      fireEvent.mouseEnter(third);
    });
    expect(third).toHaveAttribute('aria-selected', 'true');
  });
});

describe('CommandPalette — activation', () => {
  it('runs the selected result, records it as recent, and closes', async () => {
    const onClose = vi.fn();
    getTabResults.mockResolvedValue([]);
    getBookmarkResults.mockResolvedValue([]);
    getHistoryResults.mockResolvedValue([]);
    getSettingsResults.mockReturnValue([]);
    render(<CommandPalette open viewId={1} onClose={onClose} />);
    await typeQuery('Reload');

    const target = selected();
    expect(target).toHaveTextContent('Reload');

    await act(async () => {
      fireEvent.keyDown(input(), { key: 'Enter' });
    });

    expect(ACTIONS[0].action).toHaveBeenCalledTimes(1);
    expect(addRecent).toHaveBeenCalledWith('action.reload');
    expect(onClose).toHaveBeenCalled();
  });

  it('closes on Escape without running anything', async () => {
    const onClose = vi.fn();
    render(<CommandPalette open viewId={1} onClose={onClose} />);
    await typeQuery('e');
    await act(async () => {
      fireEvent.keyDown(input(), { key: 'Escape' });
    });
    expect(onClose).toHaveBeenCalled();
    expect(ACTIONS[0].action).not.toHaveBeenCalled();
    expect(addRecent).not.toHaveBeenCalled();
  });

  it('closes on a scrim click but NOT on a click inside the dialog', async () => {
    const onClose = vi.fn();
    const { container } = render(<CommandPalette open viewId={1} onClose={onClose} />);
    const dialog = screen.getByRole('dialog');

    await act(async () => {
      fireEvent.click(dialog);
    });
    expect(onClose).not.toHaveBeenCalled();

    await act(async () => {
      fireEvent.click(container.querySelector('.command-palette__scrim')!);
    });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('keeps Tab inside the dialog instead of walking out of it', async () => {
    render(<CommandPalette open viewId={1} onClose={vi.fn()} />);
    await settle();
    input().focus();
    const event = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
    await act(async () => {
      input().dispatchEvent(event);
    });
    expect(event.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(input());
  });
});
