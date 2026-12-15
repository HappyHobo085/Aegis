import { describe, it, expect } from 'vitest';
import { saveErrorText } from './saveError';

describe('saveErrorText', () => {
  it('passes the core’s own sentence through unchanged', () => {
    expect(saveErrorText('homeUrl must be http(s), got "file"')).toBe(
      'homeUrl must be http(s), got "file"',
    );
  });

  it('reads the message out of a real Error', () => {
    expect(saveErrorText(new Error('searchEngines may hold at most 32 entries'))).toBe(
      'searchEngines may hold at most 32 entries',
    );
  });

  it('falls back to a sentence for a rejection that carries no text', () => {
    expect(saveErrorText(undefined)).toBe('The change was not saved.');
    expect(saveErrorText(null)).toBe('The change was not saved.');
    expect(saveErrorText({ code: 500 })).toBe('The change was not saved.');
  });

  it('does not treat a blank reason as a reason', () => {
    expect(saveErrorText('')).toBe('The change was not saved.');
    expect(saveErrorText('   ')).toBe('The change was not saved.');
    expect(saveErrorText(new Error('   '))).toBe('The change was not saved.');
  });
});
