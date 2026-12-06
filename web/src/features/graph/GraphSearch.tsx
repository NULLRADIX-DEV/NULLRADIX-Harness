import { useState } from 'react';

// A search box that brings the node it finds to the middle of a graph.
export function GraphSearch({
  label,
  maxLength,
  find,
  focusNode,
  onMissed,
}: {
  label: string;
  maxLength: number;
  find: (query: string) => string | null;
  // false when the graph does not hold the node
  focusNode: (key: string) => boolean;
  onMissed: (missed: boolean) => void;
}) {
  const [search, setSearch] = useState('');
  return (
    <form
      role="search"
      onSubmit={(event) => {
        event.preventDefault();
        const key = find(search);
        onMissed(key === null || !focusNode(key));
      }}
    >
      <input
        className="graph-search"
        maxLength={maxLength}
        type="search"
        aria-label={label}
        placeholder={label}
        value={search}
        onChange={(event) => {
          setSearch(event.target.value);
          onMissed(false);
        }}
      />
    </form>
  );
}
