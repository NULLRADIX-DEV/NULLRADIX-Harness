import { useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { IconButton } from '../../shared/ui/IconButton';
import { Panel } from '../../shared/ui/Panel';
import { Segmented, type SegmentedOption } from '../../shared/ui/Segmented';
import { Select } from '../../shared/ui/Select';
import {
  flatten,
  groupDependencies,
  referenceAt,
  siteRef,
  type DepSection,
  type SectionId,
} from './deps';
import { KindLabel, ListFailed, ListSkeleton } from './parts';
import {
  DEPS_LIMIT,
  DEPS_LIMIT_MAX,
  depsQuery,
  type CodeDependency,
  type CodeDirection,
  type CodeSite,
} from './queries';
import type { ReferencesView } from './route';
import { SymbolGraphView } from './SymbolGraphView';
import { WindowedList } from './WindowedList';

const ROW = 76;

const DIRECTIONS: readonly SegmentedOption<CodeDirection>[] = [
  { value: 'both', label: 'Both' },
  { value: 'in', label: 'Used by' },
  { value: 'out', label: 'Uses' },
];

const VIEWS: readonly SegmentedOption<ReferencesView>[] = [
  { value: 'list', label: 'List' },
  { value: 'graph', label: 'Graph' },
];

const DEPTHS = ['1', '2', '3'].map((depth) => ({
  value: depth,
  label: depth === '1' ? 'Depth 1' : `Depth ${depth}`,
}));

function SiteButton({
  site,
  fallback,
  onSelect,
}: {
  site: CodeSite | null | undefined;
  // the name shown when the reference leads to no symbol of the repository
  fallback: string;
  onSelect: (ref: string, id: number) => void;
}) {
  if (site == null) return <span className="cm-target">{fallback}</span>;
  return (
    <button
      type="button"
      className="cm-link"
      title={siteRef(site)}
      onClick={() => {
        onSelect(siteRef(site), site.id);
      }}
    >
      {site.qualifiedName}
    </button>
  );
}

function Reference({
  dependency,
  section,
  onSelect,
}: {
  dependency: CodeDependency;
  section: SectionId;
  onSelect: (ref: string, id: number) => void;
}) {
  const unproven =
    section === 'by-name' ||
    section === 'after-by-name' ||
    section === 'name-only-callers' ||
    section === 'name-only';
  return (
    <div className={unproven ? 'cm-ref unproven' : 'cm-ref'} data-section={section}>
      <span className="cm-ref-head">
        <KindLabel>{dependency.kind}</KindLabel>
        <span className="cm-meta">{referenceAt(dependency)}</span>
        {dependency.depth > 1 && <Badge size="sm">step {String(dependency.depth)}</Badge>}
        {section === 'by-name' && (
          <Badge size="sm" tone="waiting" title="Found by its name alone; not proven">
            by name
          </Badge>
        )}
        {section === 'after-by-name' && (
          <Badge size="sm" tone="waiting" title="An earlier step was matched by name only">
            via by-name step
          </Badge>
        )}
        {section === 'name-only-callers' && (
          <Badge size="sm" tone="waiting" title="The receiver type is unknown">
            name only
          </Badge>
        )}
      </span>
      <span className="cm-ref-line">
        <SiteButton
          site={dependency.from}
          fallback={dependency.from.qualifiedName}
          onSelect={onSelect}
        />
        {section === 'name-only-callers' ? null : (
          <>
            <span className="cm-arrow" aria-hidden="true" />
            {section === 'external' || section === 'name-only' || section === 'unresolved' ? (
              <span className="cm-target">{dependency.targetName}</span>
            ) : (
              <SiteButton
                site={dependency.to}
                fallback={dependency.targetName}
                onSelect={onSelect}
              />
            )}
          </>
        )}
      </span>
    </div>
  );
}

function SectionTitle({ section }: { section: DepSection }) {
  return (
    <div className={section.proven ? 'cm-section' : 'cm-section unproven'}>
      <h4 className="cm-section-title">
        {section.title} <Badge size="sm">{String(section.rows.length)}</Badge>
        {!section.proven && (
          <Badge size="sm" tone="waiting">
            Not proven
          </Badge>
        )}
      </h4>
      {section.note !== null && <p className="cm-note">{section.note}</p>}
    </div>
  );
}

// What refers to a symbol and what it refers to, with the guesses kept apart from the facts.
export function DependenciesPanel({
  projectId,
  repository,
  symbol,
  pick,
  view,
  onView,
  onSelect,
  onClose,
}: {
  projectId: string;
  repository: string;
  // `path:line` of the symbol
  symbol: string;
  // id of the symbol to take when `symbol` names several, empty for none
  pick: string;
  view: ReferencesView;
  onView: (view: ReferencesView) => void;
  // `id` picks one of the symbols starting at `ref`
  onSelect: (ref: string, id: number) => void;
  onClose: () => void;
}) {
  const [direction, setDirection] = useState<CodeDirection>('both');
  const [depth, setDepth] = useState('1');
  const [limit, setLimit] = useState(DEPS_LIMIT);
  const result = useQuery(
    depsQuery(projectId, repository, symbol, pick, direction, Number(depth), limit),
  );
  const found = result.data?.result ?? null;
  const rows = useMemo(() => (found === null ? [] : flatten(groupDependencies(found))), [found]);
  const missing =
    result.error instanceof ApiProblemError && result.error.code === 'code-symbol-unknown';
  return (
    <Panel className="cm-deps">
      <div className="cm-deps-head">
        <h3 className="cm-deps-title">References</h3>
        <IconButton icon="close" label="Close references" type="button" onClick={onClose} />
      </div>
      <p className="cm-meta cm-deps-symbol">{symbol}</p>
      <div className="cm-deps-controls">
        <Segmented label="Reference view" value={view} options={VIEWS} onChange={onView} />
        <Segmented
          label="Direction"
          value={direction}
          options={DIRECTIONS}
          onChange={setDirection}
        />
        <Select
          aria-label="Depth"
          value={depth}
          options={DEPTHS}
          onChange={(next) => {
            setDepth(next);
          }}
        />
      </div>
      {result.status === 'pending' ? (
        <ListSkeleton label="the references" />
      ) : missing ? (
        <EmptyState
          title="The map has no such symbol."
          hint="It may have changed since the link was made. Search for it again."
        />
      ) : result.status === 'error' ? (
        <ListFailed
          error={result.error}
          what="the references"
          onRetry={() => {
            void result.refetch();
          }}
        />
      ) : found === null ? (
        <EmptyState title="The map is not built yet." />
      ) : found.outcome === 'unknown' ? (
        <EmptyState title="The map has no such symbol." />
      ) : found.outcome === 'ambiguous' ? (
        <>
          <p className="cm-note">Several symbols fit. Pick one.</p>
          <ul className="cm-list" aria-label="Candidates">
            {found.candidates.map((candidate) => (
              <li key={candidate.id}>
                <button
                  type="button"
                  className="cm-row"
                  onClick={() => {
                    onSelect(siteRef(candidate), candidate.id);
                  }}
                >
                  <span className="cm-row-head">
                    <KindLabel>{candidate.kind}</KindLabel>
                    <span className="cm-path">{candidate.qualifiedName}</span>
                  </span>
                  <span className="cm-meta">{siteRef(candidate)}</span>
                </button>
              </li>
            ))}
          </ul>
        </>
      ) : (
        <>
          {found.symbol != null && (
            <p className="cm-note">
              {found.symbol.kind} <strong>{found.symbol.qualifiedName}</strong>{' '}
              <span className="cm-meta">{siteRef(found.symbol)}</span>
            </p>
          )}
          {rows.length === 0 ? (
            <EmptyState
              title="No references."
              hint="Nothing refers to it, or it refers to nothing."
            />
          ) : view === 'graph' ? (
            <SymbolGraphView found={found} onSelect={onSelect} />
          ) : (
            <WindowedList
              items={rows}
              itemKey={(row) => row.key}
              estimate={ROW}
              label="References"
              renderItem={(row) =>
                row.kind === 'title' ? (
                  <SectionTitle section={row.section} />
                ) : (
                  <Reference
                    dependency={row.dependency}
                    section={row.section}
                    onSelect={onSelect}
                  />
                )
              }
            />
          )}
          {(found.more || found.nameOnlyMore) &&
            (limit < DEPS_LIMIT_MAX ? (
              <Button
                type="button"
                className="cm-more"
                onClick={() => {
                  setLimit(DEPS_LIMIT_MAX);
                }}
              >
                Show more references
              </Button>
            ) : (
              <p className="cm-note">More than {String(DEPS_LIMIT_MAX)} references exist.</p>
            ))}
        </>
      )}
    </Panel>
  );
}
