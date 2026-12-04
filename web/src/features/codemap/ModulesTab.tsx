import { useInfiniteQuery } from '@tanstack/react-query';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { ListFailed, ListSkeleton, count } from './parts';
import { modulesQuery, type CodeModule } from './queries';
import { WindowedList } from './WindowedList';

const ROW = 72;

function ModuleRow({ module, onOpen }: { module: CodeModule; onOpen: (folder: string) => void }) {
  return (
    <button
      type="button"
      className="cm-row"
      onClick={() => {
        onOpen(module.folder);
      }}
    >
      <span className="cm-row-head">
        <span className="cm-path">{module.folder}</span>
        <span className="cm-meta">
          {count(module.files, 'file')}, {count(module.symbols, 'symbol')}
        </span>
      </span>
      {module.dependsOn.length > 0 && (
        <span className="cm-chips" aria-label={`${module.folder} depends on`}>
          {module.dependsOn.map((link) => (
            <span key={link.folder} className="tag" title={`${String(link.edges)} references`}>
              {link.folder} ({String(link.edges)})
            </span>
          ))}
        </span>
      )}
    </button>
  );
}

// The folders of a repository as modules, by name, with what each refers to.
export function ModulesTab({
  projectId,
  repository,
  onOpenFolder,
}: {
  projectId: string;
  repository: string;
  onOpenFolder: (folder: string) => void;
}) {
  const list = useInfiniteQuery(modulesQuery(projectId, repository));
  const { fetchNextPage, refetch } = list;
  // a page that fails to load keeps the folders read before it
  if (list.data === undefined) {
    return list.status === 'error' ? (
      <ListFailed
        error={list.error}
        what="the folders"
        onRetry={() => {
          void refetch();
        }}
      />
    ) : (
      <ListSkeleton label="folders" />
    );
  }
  const modules = list.data.pages.flatMap((page) => page.modules);
  if (modules.length === 0) {
    return <EmptyState title="The map holds no files." hint="Index the repository again." />;
  }
  return (
    <>
      <WindowedList
        items={modules}
        itemKey={(module) => module.folder}
        estimate={ROW}
        label="Folders"
        renderItem={(module) => <ModuleRow module={module} onOpen={onOpenFolder} />}
      />
      {list.isFetchNextPageError && (
        <ListFailed
          error={list.error}
          what="more folders"
          onRetry={() => {
            void fetchNextPage();
          }}
        />
      )}
      {list.hasNextPage && (
        <Button
          type="button"
          className="cm-more"
          disabled={list.isFetchingNextPage}
          onClick={() => {
            void fetchNextPage();
          }}
        >
          {list.isFetchingNextPage ? 'Loading...' : 'Load more'}
        </Button>
      )}
    </>
  );
}
