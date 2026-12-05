import { describe, expect, it } from 'vitest';

import { pageOf } from '../src/current-page';

describe('pageOf', () => {
  it.each([
    ['#people', 'people'],
    ['#teams', 'teams'],
    ['#plan-builder', 'plan-builder'],
    ['#settings', 'settings'],
    ['#encryption-key', 'settings'],
  ])('%s opens the %s page', (hash, page) => {
    expect(pageOf(hash)).toBe(page);
  });

  it.each(['', '#home', '#top', '#People', '#constructor', '#__proto__'])(
    '%j names no page: the today view',
    (hash) => {
      expect(pageOf(hash)).toBe('home');
    },
  );
});
