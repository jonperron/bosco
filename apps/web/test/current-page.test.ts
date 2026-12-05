import { describe, expect, it } from 'vitest';

import { pageOf, personIdOf, personPageHash } from '../src/current-page';

const SAM = '00000000-0000-4000-8000-000000000011';

describe('pageOf', () => {
  it.each([
    ['#people', 'people'],
    ['#teams', 'teams'],
    ['#tasks', 'tasks'],
    ['#plan-builder', 'plan-builder'],
    ['#settings', 'settings'],
    ['#encryption-key', 'settings'],
    [`#person-${SAM}`, 'person'],
  ])('%s opens the %s page', (hash, page) => {
    expect(pageOf(hash)).toBe(page);
  });

  it.each([
    '',
    '#home',
    '#top',
    '#People',
    '#constructor',
    '#__proto__',
    '#person-',
    '#person-42',
    `#person-${SAM}x`,
    `#person-${SAM}/export`,
  ])('%j names no page: the today view', (hash) => {
    expect(pageOf(hash)).toBe('home');
  });
});

describe('personIdOf', () => {
  it('reads the person id of a person page', () => {
    expect(personIdOf(`#person-${SAM}`)).toBe(SAM);
    expect(personIdOf(personPageHash(SAM))).toBe(SAM);
    // A hand-typed or pasted link may carry the id in capitals: same person.
    expect(personIdOf(`#person-${SAM.toUpperCase()}`)).toBe(SAM.toUpperCase());
  });

  it.each(['#people', '#person-42', `#person-${SAM}?x=1`, `person-${SAM}`])(
    '%j is not a person page',
    (hash) => {
      expect(personIdOf(hash)).toBeNull();
    },
  );
});
