import { render, screen, fireEvent } from '@testing-library/react';
import { describe, it, expect, vi } from 'vitest';
import { MobileTabSwitcher } from './MobileTabSwitcher';
import type { TabMeta } from '../../../shared/types';

const tabs: TabMeta[] = [
  {
    id: 1,
    pinned: false,
    live: true,
    title: 'Example',
    url: 'https://example.com/',
    private: false,
    workspaceId: 'default',
  },
  {
    id: 2,
    pinned: false,
    live: false,
    title: '',
    url: 'https://news.test/',
    private: false,
    workspaceId: 'default',
  },
];

function setup(over = {}) {
  const props = {
    tabs,
    activeId: 1,
    onSwitch: vi.fn(),
    onCloseTab: vi.fn(),
    onNewTab: vi.fn(),
    onNewPrivateTab: vi.fn(),
    onClose: vi.fn(),
    ...over,
  };
  render(<MobileTabSwitcher {...props} />);
  return props;
}

describe('MobileTabSwitcher', () => {
  it('renders a row per tab (title, or host fallback)', () => {
    setup();
    expect(screen.getByText('Example')).toBeInTheDocument();
    expect(screen.getByText('news.test')).toBeInTheDocument();
  });
  it('switches to a tab on row tap', () => {
    const p = setup();
    fireEvent.click(screen.getByRole('button', { name: /switch to news\.test/i }));
    expect(p.onSwitch).toHaveBeenCalledWith(2);
  });
  it('closes a tab via its close button', () => {
    const p = setup();
    fireEvent.click(screen.getByRole('button', { name: /close example/i }));
    expect(p.onCloseTab).toHaveBeenCalledWith(1);
  });
  it('opens a new tab', () => {
    const p = setup();
    fireEvent.click(screen.getByRole('button', { name: /^new tab$/i }));
    expect(p.onNewTab).toHaveBeenCalled();
  });

  it('calls onNewPrivateTab via the new-private-tab button', () => {
    const p = setup();
    fireEvent.click(screen.getByRole('button', { name: /new private tab/i }));
    expect(p.onNewPrivateTab).toHaveBeenCalled();
  });

  it('applies private class and EyeOff icon for private tabs', () => {
    const privateTabs: TabMeta[] = [
      {
        id: 1,
        pinned: false,
        live: true,
        title: 'Incognito',
        url: 'https://incognito.test/',
        private: true,
        workspaceId: 'default',
      },
      {
        id: 2,
        pinned: false,
        live: false,
        title: '',
        url: 'https://news.test/',
        private: false,
        workspaceId: 'default',
      },
    ];
    setup({ tabs: privateTabs });
    const rows = document.querySelectorAll('.mobile-tabs__row');
    expect(rows[0]).toHaveClass('mobile-tabs__row--private');
    expect(rows[1]).not.toHaveClass('mobile-tabs__row--private');
  });

  it('filters rows by title or url as the user types, and says so when nothing matches', () => {
    setup();
    const search = screen.getByPlaceholderText('Search tabs');
    fireEvent.change(search, { target: { value: '  NEWS ' } });
    expect(screen.queryByText('Example')).not.toBeInTheDocument();
    expect(screen.getByText('news.test')).toBeInTheDocument();
    fireEvent.change(search, { target: { value: 'example.com' } });
    expect(screen.getByText('Example')).toBeInTheDocument();
    expect(screen.queryByText('news.test')).not.toBeInTheDocument();
    fireEvent.change(search, { target: { value: 'zzz' } });
    expect(screen.getByText('No open tabs match.')).toBeInTheDocument();
    fireEvent.change(search, { target: { value: '' } });
    expect(screen.queryByText('No open tabs match.')).not.toBeInTheDocument();
    expect(screen.getAllByRole('listitem')).toHaveLength(2);
  });

  it('marks the active row, private rows and sleeping tabs, and closes a tab on its X', () => {
    const p = setup({
      activeId: 3,
      tabs: [
        ...tabs,
        {
          id: 3,
          pinned: false,
          live: true,
          title: 'Secret',
          url: 'https://secret.test/',
          private: true,
          workspaceId: 'default',
        },
      ],
    });
    const rows = screen.getAllByRole('listitem');
    expect(rows[2]).toHaveClass('mobile-tabs__row--active', 'mobile-tabs__row--private');
    expect(rows[2]).toHaveTextContent('Private');
    expect(rows[0]).not.toHaveClass('mobile-tabs__row--active');
    expect(rows[0]).toHaveTextContent('Regular');
    expect(rows[1]).toHaveTextContent('asleep');
    expect(rows[0]).not.toHaveTextContent('asleep');
    fireEvent.click(screen.getByRole('button', { name: 'Close Secret' }));
    expect(p.onCloseTab).toHaveBeenCalledWith(3);
  });

  it('labels untitled tabs with an unparsable or empty url sensibly', () => {
    setup({
      tabs: [
        { ...tabs[1], id: 4, url: 'not a url' },
        { ...tabs[1], id: 5, url: '' },
      ],
    });
    expect(screen.getByRole('button', { name: 'Switch to not a url' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Switch to New tab' })).toBeInTheDocument();
  });
});
