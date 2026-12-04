import type { CodeDependency, CodeDeps, CodeSite, CodeSymbol } from './queries';

export type SectionId =
  | 'exact'
  | 'by-name'
  | 'after-by-name'
  | 'name-only-callers'
  | 'name-only'
  | 'external'
  | 'unresolved';

export interface DepSection {
  id: SectionId;
  title: string;
  // what the person must not read into the rows
  note: string | null;
  rows: CodeDependency[];
  // the rows are not proven references of the symbol
  proven: boolean;
}

const TITLES: Readonly<Record<SectionId, { title: string; note: string | null }>> = {
  exact: { title: 'Exact references', note: null },
  'by-name': {
    title: 'Matched by name only',
    note: 'Not proven: the code names a path the map could not follow, and only the name matched.',
  },
  'after-by-name': {
    title: 'Behind a by-name step',
    note: 'Not proven: an earlier step on the way here was matched by name only, so these may belong to another symbol.',
  },
  'name-only-callers': {
    title: 'Name-only callers',
    note: 'Not proven: these call a method of this name on a value of unknown type. They may or may not call this one.',
  },
  'name-only': {
    title: 'Name-only references',
    note: 'The callee is unknown: the call is on a value of unknown type.',
  },
  external: { title: 'External references', note: 'Outside this repository.' },
  unresolved: {
    title: 'Unresolved references',
    note: 'Meant for code of this repository; none found.',
  },
};

const ORDER: readonly SectionId[] = [
  'exact',
  'by-name',
  'after-by-name',
  'name-only-callers',
  'name-only',
  'external',
  'unresolved',
];

function sectionOf(dependency: CodeDependency): SectionId {
  // a name-only call has its own section; every other guess is told by the daemon
  if (!dependency.proven && dependency.end !== 'name-only' && dependency.resolution !== 'by-name') {
    return 'after-by-name';
  }
  switch (dependency.end) {
    case 'symbol':
      return dependency.resolution === 'by-name' ? 'by-name' : 'exact';
    case 'external':
      return 'external';
    case 'name-only':
      return 'name-only';
    case 'unmatched':
      return 'unresolved';
  }
}

// The references of a symbol in sections that never mix what is proven with what is a guess.
export function groupDependencies(result: CodeDeps): DepSection[] {
  const rows = new Map<SectionId, CodeDependency[]>();
  const add = (id: SectionId, dependency: CodeDependency) => {
    rows.set(id, [...(rows.get(id) ?? []), dependency]);
  };
  for (const dependency of result.dependencies) add(sectionOf(dependency), dependency);
  for (const caller of result.nameOnly) add('name-only-callers', caller);
  return ORDER.flatMap((id) => {
    const found = rows.get(id);
    if (found === undefined) return [];
    return [
      {
        id,
        ...TITLES[id],
        rows: found,
        proven: id === 'exact' || id === 'external' || id === 'unresolved',
      },
    ];
  });
}

// What selects a candidate of an ambiguous answer, or null when the map cannot tell it apart.
export function candidateRef(
  candidate: CodeSymbol,
  candidates: readonly CodeSymbol[],
): string | null {
  const others = candidates.filter((other) => other.id !== candidate.id);
  if (!others.some((other) => siteRef(other) === siteRef(candidate))) return siteRef(candidate);
  if (!others.some((other) => other.qualifiedName === candidate.qualifiedName)) {
    return candidate.qualifiedName;
  }
  return null;
}

// `path:line`, the way the tools and the address name a symbol.
export function siteRef(site: Pick<CodeSite, 'path' | 'line'>): string {
  return `${site.path}:${String(site.line)}`;
}

// Where a reference sits: the file and line of the code that makes it.
export function referenceAt(dependency: CodeDependency): string {
  return `${dependency.from.path}:${String(dependency.line)}`;
}

export type DepRow =
  | { kind: 'title'; key: string; section: DepSection }
  | { kind: 'row'; key: string; section: SectionId; dependency: CodeDependency };

// The sections as one list of rows, which a window can draw.
export function flatten(sections: readonly DepSection[]): DepRow[] {
  return sections.flatMap((section) => [
    { kind: 'title' as const, key: `title:${section.id}`, section },
    ...section.rows.map((dependency, at) => ({
      kind: 'row' as const,
      key: `${section.id}:${String(at)}`,
      section: section.id,
      dependency,
    })),
  ]);
}
