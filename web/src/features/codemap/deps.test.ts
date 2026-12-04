import { describe, expect, it } from 'vitest';
import { dependency, deps, site, symbol } from '../../test/codeMapServer';
import { candidateRef, flatten, groupDependencies, referenceAt, siteRef } from './deps';

const exact = dependency();
const byName = dependency({ resolution: 'by-name', targetName: 'build' });
const external = dependency({ end: 'external', to: null, resolution: null, targetName: 'serde' });
const nameOnly = dependency({ end: 'name-only', to: null, resolution: null, targetName: 'run' });
const unmatched = dependency({ end: 'unmatched', to: null, resolution: null, targetName: 'ghost' });
const caller = dependency({ end: 'name-only', to: null, resolution: null, targetName: 'build' });

describe('groupDependencies', () => {
  it('keeps every kind of reference in a section of its own', () => {
    const sections = groupDependencies(
      deps({
        dependencies: [exact, byName, external, nameOnly, unmatched],
        nameOnly: [caller],
      }),
    );
    expect(sections.map((section) => section.id)).toEqual([
      'exact',
      'by-name',
      'name-only-callers',
      'name-only',
      'external',
      'unresolved',
    ]);
    for (const section of sections) expect(section.rows).toHaveLength(1);
    expect(sections[0]?.rows[0]).toBe(exact);
    expect(sections[1]?.rows[0]).toBe(byName);
    expect(sections[2]?.rows[0]).toBe(caller);
  });

  it('marks the by-name and name-only sections as not proven, the others as proven', () => {
    const sections = groupDependencies(
      deps({ dependencies: [exact, byName, external, nameOnly, unmatched], nameOnly: [caller] }),
    );
    const proven = Object.fromEntries(sections.map((section) => [section.id, section.proven]));
    expect(proven).toEqual({
      exact: true,
      'by-name': false,
      'name-only-callers': false,
      'name-only': false,
      external: true,
      unresolved: true,
    });
    const notes = sections.filter((section) => !section.proven).map((section) => section.note);
    expect(notes.every((note) => note !== null)).toBe(true);
  });

  it('leaves out the sections that have no rows', () => {
    expect(groupDependencies(deps({ dependencies: [exact] })).map((section) => section.id)).toEqual(
      ['exact'],
    );
    expect(groupDependencies(deps())).toEqual([]);
  });

  it('never puts a by-name symbol among the exact ones', () => {
    const [first, second] = groupDependencies(deps({ dependencies: [byName, exact, byName] }));
    expect(first?.id).toBe('exact');
    expect(first?.rows).toEqual([exact]);
    expect(second?.id).toBe('by-name');
    expect(second?.rows).toEqual([byName, byName]);
  });
});

describe('steps behind a by-name step', () => {
  const behindExact = dependency({ depth: 2, proven: false });
  const behindExternal = dependency({
    depth: 2,
    end: 'external',
    to: null,
    resolution: null,
    targetName: 'serde',
    proven: false,
  });
  const behindName = dependency({ depth: 2, resolution: 'by-name', proven: false });

  it('puts an exact step the daemon did not prove into a section of its own', () => {
    const sections = groupDependencies(
      deps({ dependencies: [exact, behindExact, behindExternal, byName] }),
    );
    expect(sections.map((section) => section.id)).toEqual(['exact', 'by-name', 'after-by-name']);
    expect(sections[0]?.rows).toEqual([exact]);
    expect(sections[2]?.rows).toEqual([behindExact, behindExternal]);
    expect(sections[2]?.proven).toBe(false);
    expect(sections[2]?.note).toContain('Not proven');
  });

  it('keeps a by-name step in the by-name section however deep it is', () => {
    const sections = groupDependencies(deps({ dependencies: [behindName, behindExact] }));
    expect(sections.map((section) => [section.id, section.rows.length])).toEqual([
      ['by-name', 1],
      ['after-by-name', 1],
    ]);
  });

  it('leaves a name-only call in its own section', () => {
    const unproven = dependency({
      end: 'name-only',
      to: null,
      resolution: null,
      proven: false,
    });
    expect(groupDependencies(deps({ dependencies: [unproven] }))[0]?.id).toBe('name-only');
  });
});

describe('candidateRef', () => {
  const first = symbol({ id: 1, qualifiedName: 'a::build', path: 'src/a.rs', line: 2 });
  const second = symbol({ id: 2, qualifiedName: 'b::build', path: 'src/a.rs', line: 2 });
  const third = symbol({ id: 3, qualifiedName: 'a::build', path: 'src/b.rs', line: 9 });

  it('selects by place when no other candidate starts there', () => {
    expect(candidateRef(third, [first, second, third])).toBe('src/b.rs:9');
  });

  it('selects by qualified name when another candidate starts on the same line', () => {
    expect(candidateRef(second, [first, second])).toBe('b::build');
  });

  it('has no way to select what shares both place and name with another', () => {
    const twin = symbol({ id: 4, qualifiedName: 'a::build', path: 'src/a.rs', line: 2 });
    expect(candidateRef(first, [first, twin])).toBeNull();
  });
});

describe('flatten', () => {
  it('puts a title before the rows of each section, with keys that differ', () => {
    const rows = flatten(groupDependencies(deps({ dependencies: [exact, exact, external] })));
    expect(rows.map((row) => row.kind)).toEqual(['title', 'row', 'row', 'title', 'row']);
    expect(new Set(rows.map((row) => row.key)).size).toBe(rows.length);
  });
});

describe('references', () => {
  it('names a symbol as path:line', () => {
    expect(siteRef(site({ path: 'src/a.ts', line: 7 }))).toBe('src/a.ts:7');
  });

  it('places a reference at the file of its caller and the line of the call', () => {
    expect(referenceAt(dependency({ from: site({ path: 'src/b.rs' }), line: 44 }))).toBe(
      'src/b.rs:44',
    );
  });
});
