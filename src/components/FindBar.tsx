// Design notes: src/DESIGN-NOTES.md § components/FindBar.tsx
import { useRef, useEffect } from 'react';
import { ChevronUp, ChevronDown, X } from 'lucide-react';
import type { FindState } from '../../shared/types';

export function FindBar({
  state,
  onQueryChange,
  onNext,
  onPrev,
  onClose,
}: {
  state: FindState;
  onQueryChange(q: string): void;
  onNext(): void;
  onPrev(): void;
  onClose(): void;
}): React.JSX.Element {
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  function handleKeyDown(e: React.KeyboardEvent<HTMLInputElement>): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      onClose();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (e.shiftKey) {
        onPrev();
      } else {
        onNext();
      }
    }
  }

  const noMatches = state.matchCount === 0;
  const countText = noMatches ? 'No matches' : `${state.activeMatchIndex}/${state.matchCount}`;

  return (
    <div className="find-bar">
      <input
        ref={inputRef}
        className="find-bar__input"
        type="text"
        aria-label="Find in page"
        value={state.query}
        onChange={(e) => onQueryChange(e.target.value)}
        onKeyDown={handleKeyDown}
        placeholder="Find in page…"
        spellCheck={false}
        autoComplete="off"
      />
      <span className="find-bar__count" role="status" aria-live="polite">
        {countText}
      </span>
      <button
        type="button"
        className="find-bar__nav"
        aria-label="Find previous"
        disabled={noMatches}
        onClick={onPrev}
      >
        <ChevronUp size={16} aria-hidden="true" />
      </button>
      <button
        type="button"
        className="find-bar__nav"
        aria-label="Find next"
        disabled={noMatches}
        onClick={onNext}
      >
        <ChevronDown size={16} aria-hidden="true" />
      </button>
      <button type="button" className="find-bar__close" aria-label="Close find" onClick={onClose}>
        <X size={16} aria-hidden="true" />
      </button>
    </div>
  );
}
