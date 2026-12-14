import { useQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { fieldErrors, hasUnplacedProblem } from '../../../shared/api/fieldErrors';
import { Badge } from '../../../shared/ui/Badge';
import { Button } from '../../../shared/ui/Button';
import { FieldError, FormError } from '../../../shared/ui/FormError';
import { IconButton } from '../../../shared/ui/IconButton';
import { Segmented } from '../../../shared/ui/Segmented';
import { Select } from '../../../shared/ui/Select';
import { Skeleton } from '../../../shared/ui/Skeleton';
import { codeMapQuery, symbolsQuery, type CodeSymbol } from '../../codemap/queries';
import { memoryProblem } from '../messages';
import type { Memory } from '../queries';
import {
  CODE_LINKS_MAX,
  codeLinksQuery,
  linkLabel,
  useAddCodeLink,
  useRemoveCodeLink,
  type CodeLink,
  type CodeLinkKind,
} from './queries';
import './code.css';

const TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
// Symbols a search shows at most; a narrower search finds the rest.
const SHOWN_SYMBOLS = 20;
const KINDS = [
  { value: 'symbol' as const, label: 'Symbol' },
  { value: 'file' as const, label: 'File' },
];
const FIELDS = ['repository', 'path', 'symbol', 'kind', 'entry', 'scope'];

interface Repository {
  id: string;
  name: string;
}

function LinkRow({
  link,
  repository,
  busy,
  onRemove,
}: {
  link: CodeLink;
  repository: string;
  busy: boolean;
  onRemove: (() => void) | null;
}) {
  const label = linkLabel(link);
  return (
    <li className="mem-code-link">
      <Badge>{link.kind === 'symbol' ? 'Symbol' : 'File'}</Badge>
      <code className="mem-code-target">{label}</code>
      <span className="muted">{repository}</span>
      {link.missingAt != null && (
        <Badge tone="danger" title={`Gone since ${TIME.format(link.missingAt)}`}>
          Gone
        </Badge>
      )}
      {link.missingAt == null && link.changedAt != null && (
        <Badge tone="waiting" title={`Changed ${TIME.format(link.changedAt)}`}>
          Changed
        </Badge>
      )}
      {onRemove !== null && (
        <IconButton
          icon="remove"
          label={`Remove the link to ${label}`}
          type="button"
          disabled={busy}
          onClick={onRemove}
        />
      )}
    </li>
  );
}

function SymbolResults({
  projectId,
  repository,
  text,
  busy,
  onPick,
}: {
  projectId: string;
  repository: string;
  text: string;
  busy: boolean;
  onPick: (symbol: CodeSymbol) => void;
}) {
  const found = useQuery(symbolsQuery(projectId, repository, text));
  if (found.status === 'pending') return <Skeleton variant="block" height="48px" />;
  if (found.status === 'error') {
    return (
      <p className="form-error" role="alert">
        Could not search the code map.
      </p>
    );
  }
  const symbols = found.data.symbols.slice(0, SHOWN_SYMBOLS);
  if (symbols.length === 0) return <p className="muted">No symbol of that name.</p>;
  const more = found.data.more || found.data.symbols.length > SHOWN_SYMBOLS;
  return (
    <>
      <ul className="mem-code-found" aria-label="Symbols found">
        {symbols.map((symbol) => (
          <li key={symbol.id}>
            <code>{symbol.qualifiedName}</code>
            <span className="muted">
              {symbol.path}:{symbol.line}
            </span>
            <Button
              type="button"
              className="small"
              disabled={busy}
              aria-label={`Link ${symbol.qualifiedName}`}
              onClick={() => {
                onPick(symbol);
              }}
            >
              Link
            </Button>
          </li>
        ))}
      </ul>
      {more && <p className="muted">More symbols match; search for more of the name.</p>}
    </>
  );
}

function AddLink({ memory, repositories }: { memory: Memory; repositories: Repository[] }) {
  const add = useAddCodeLink();
  const [repository, setRepository] = useState(repositories[0]?.id ?? '');
  const [kind, setKind] = useState<CodeLinkKind>('symbol');
  const [text, setText] = useState('');
  const [search, setSearch] = useState<string | null>(null);
  const [path, setPath] = useState('');
  const pathId = useId();
  const searchId = useId();
  const repositoryId = useId();
  const errors = fieldErrors(add.error);
  const pathError = errors['path'];
  const symbolError = errors['symbol'];
  const repositoryError = errors['repository'];
  const name = repositories.find((known) => known.id === repository)?.name ?? '';
  function link(target: { path: string; symbol?: string }) {
    add.mutate(
      {
        id: memory.id,
        version: memory.version,
        link: { repositoryId: repository, kind, path: target.path, symbol: target.symbol ?? null },
      },
      {
        onSuccess: () => {
          setPath('');
        },
      },
    );
  }
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (kind === 'file') {
      if (path.trim() !== '') link({ path });
      return;
    }
    const wanted = text.trim();
    setSearch(wanted === '' ? null : wanted);
  }
  return (
    <form className="mem-code-add" aria-label="Link to code" onSubmit={submit}>
      {repositories.length > 1 && (
        <label htmlFor={repositoryId}>
          Repository
          <Select
            id={repositoryId}
            value={repository}
            options={repositories.map((known) => ({ value: known.id, label: known.name }))}
            onChange={(value) => {
              setRepository(value);
              setSearch(null);
            }}
          />
        </label>
      )}
      <Segmented label="Link to" value={kind} options={KINDS} onChange={setKind} />
      {kind === 'file' ? (
        <label htmlFor={pathId}>
          Path in the repository
          <input
            id={pathId}
            value={path}
            placeholder="src/lib.rs"
            autoComplete="off"
            aria-invalid={pathError === undefined ? undefined : true}
            aria-describedby={pathError === undefined ? undefined : `${pathId}-error`}
            onChange={(event) => {
              setPath(event.target.value);
            }}
          />
          <FieldError id={`${pathId}-error`} message={pathError} />
        </label>
      ) : (
        <label htmlFor={searchId}>
          Symbol name
          <input
            id={searchId}
            value={text}
            placeholder="parse_config"
            autoComplete="off"
            aria-invalid={symbolError === undefined ? undefined : true}
            aria-describedby={symbolError === undefined ? undefined : `${searchId}-error`}
            onChange={(event) => {
              setText(event.target.value);
            }}
          />
          <FieldError id={`${searchId}-error`} message={symbolError} />
        </label>
      )}
      <FieldError id={`${repositoryId}-error`} message={repositoryError} />
      <Button type="submit" disabled={add.isPending}>
        {kind === 'file' ? 'Link the file' : 'Find'}
      </Button>
      {kind === 'symbol' && search !== null && name !== '' && (
        <SymbolResults
          projectId={memory.projectId ?? ''}
          repository={name}
          text={search}
          busy={add.isPending}
          onPick={(symbol) => {
            link({ path: symbol.path, symbol: symbol.qualifiedName });
          }}
        />
      )}
      {hasUnplacedProblem(
        add.error,
        FIELDS.filter((field) => field in errors),
      ) && <FormError message={memoryProblem(add.error, 'Could not link the entry.')} />}
    </form>
  );
}

// The files and symbols an entry points at; a change of that code makes the entry due.
export function MemoryCodeLinks({ memory }: { memory: Memory }) {
  const projectId = memory.projectId ?? null;
  const links = useQuery(codeLinksQuery(memory.id));
  const map = useQuery({ ...codeMapQuery(projectId ?? ''), enabled: projectId !== null });
  const remove = useRemoveCodeLink();
  if (projectId === null) {
    return (
      <p className="muted">
        Entries of General take no code links. Give the entry a project to link it to code.
      </p>
    );
  }
  if (links.status === 'pending') return <Skeleton variant="block" height="64px" />;
  if (links.status === 'error') {
    return <FormError message={memoryProblem(links.error, 'Could not load the code links.')} />;
  }
  const repositories: Repository[] = (map.data?.repositories ?? []).map((item) => item.repository);
  const nameOf = (id: string) => repositories.find((known) => known.id === id)?.name ?? '';
  const open = memory.state !== 'rejected';
  return (
    <section className="mem-code" aria-label="Code links">
      {links.data.length === 0 ? (
        <p className="muted">
          No code links yet. Link the files or symbols this entry is about, and it becomes due for
          review when they change.
        </p>
      ) : (
        <ul className="mem-code-links" aria-label="Linked code">
          {links.data.map((link) => (
            <LinkRow
              key={link.id}
              link={link}
              repository={nameOf(link.repositoryId)}
              busy={remove.isPending}
              onRemove={
                open
                  ? () => {
                      remove.mutate({ id: memory.id, version: memory.version, link: link.id });
                    }
                  : null
              }
            />
          ))}
        </ul>
      )}
      <FormError message={memoryProblem(remove.error, 'Could not remove the link.')} />
      {open && links.data.length < CODE_LINKS_MAX && repositories.length > 0 && (
        <AddLink memory={memory} repositories={repositories} />
      )}
      {open && links.data.length >= CODE_LINKS_MAX && (
        <p className="muted">The entry holds {CODE_LINKS_MAX} links, the most it can.</p>
      )}
      {open && map.status === 'success' && repositories.length === 0 && (
        <p className="muted">No board of the project works in a repository yet.</p>
      )}
    </section>
  );
}
