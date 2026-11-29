import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { Link, useLocation, useNavigate } from 'react-router';
import { GROUPS, SECTIONS, sectionMatches } from './sections';
import { UnsavedContext } from './unsaved';
import './settings.css';

const LEAVE_MESSAGE = 'This section has unsaved changes. Leave without saving?';

function hashId(hash: string): string {
  try {
    return decodeURIComponent(hash.slice(1));
  } catch {
    return '';
  }
}

export function SettingsPage() {
  const location = useLocation();
  const navigate = useNavigate();
  const [query, setQuery] = useState('');
  const dirty = useRef(false);
  const navRef = useRef<HTMLElement>(null);
  const filterRef = useRef<HTMLInputElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const headingId = useId();
  const shown = useRef<string | null>(null);

  const requested = hashId(location.hash);
  const active = SECTIONS.find((section) => section.id === requested) ?? SECTIONS[0];
  const report = useCallback((value: boolean) => {
    dirty.current = value;
  }, []);

  // a click or key focuses the heading; a plain load leaves the focus alone
  const activeId = active?.id;
  useEffect(() => {
    const previous = shown.current;
    shown.current = activeId ?? null;
    if (previous === null || previous === activeId) return;
    const heading = headingRef.current;
    if (!heading) return;
    heading.focus();
    const scroller = heading.closest('.shell-main');
    if (scroller) scroller.scrollTop = 0;
  }, [activeId]);

  if (!active) return null;
  const visible = SECTIONS.filter((section) => sectionMatches(section, query));
  const group = GROUPS.find((candidate) => candidate.id === active.group);
  const Active = active.Component;

  const target = (id: string) => ({
    pathname: location.pathname,
    search: location.search,
    hash: id,
  });

  function links(): HTMLAnchorElement[] {
    return Array.from(navRef.current?.querySelectorAll<HTMLAnchorElement>('a') ?? []);
  }

  function moveFocus(event: KeyboardEvent<HTMLElement>) {
    const all = links();
    const index = all.findIndex((link) => link === document.activeElement);
    const moves: Record<string, number> = {
      ArrowDown: Math.min(all.length - 1, index + 1),
      ArrowUp: index <= 0 ? -1 : index - 1,
      Home: 0,
      End: all.length - 1,
    };
    const next = moves[event.key];
    if (next === undefined) return;
    event.preventDefault();
    if (next === -1) filterRef.current?.focus();
    else all[next]?.focus();
  }

  function filterKey(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Escape') {
      setQuery('');
    } else if (event.key === 'Enter') {
      event.preventDefault();
      const first = visible[0];
      if (first && first.id !== active?.id && (!dirty.current || window.confirm(LEAVE_MESSAGE))) {
        void navigate(target(first.id), { replace: true });
      }
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      links()[0]?.focus();
    }
  }

  return (
    <UnsavedContext value={report}>
      <div className="page settings-page">
        <h1 className="page-title">Settings</h1>
        <div className="settings-layout">
          <nav ref={navRef} className="settings-nav" aria-label="Settings sections">
            <input
              ref={filterRef}
              type="search"
              className="settings-filter"
              aria-label="Filter settings"
              placeholder="Filter settings"
              value={query}
              autoComplete="off"
              onChange={(event) => {
                setQuery(event.target.value);
              }}
              onKeyDown={filterKey}
            />
            <div className="settings-nav-links">
              {GROUPS.map((candidate) => {
                const items = visible.filter((section) => section.group === candidate.id);
                if (items.length === 0) return null;
                return (
                  <div key={candidate.id} className="settings-nav-group">
                    <span className="settings-nav-label" id={`${headingId}-${candidate.id}`}>
                      {candidate.title}
                    </span>
                    <ul aria-labelledby={`${headingId}-${candidate.id}`} onKeyDown={moveFocus}>
                      {items.map((section) => (
                        <li key={section.id}>
                          <Link
                            to={target(section.id)}
                            replace
                            aria-current={section.id === active.id ? 'page' : undefined}
                            onClick={(event) => {
                              if (section.id === active.id) {
                                headingRef.current?.focus();
                                return;
                              }
                              if (dirty.current && !window.confirm(LEAVE_MESSAGE)) {
                                event.preventDefault();
                              }
                            }}
                          >
                            {section.title}
                          </Link>
                        </li>
                      ))}
                    </ul>
                  </div>
                );
              })}
            </div>
            {visible.length === 0 && (
              <p className="muted" role="status">
                No settings match.
              </p>
            )}
          </nav>
          <div className="settings-content" role="region" aria-labelledby={headingId}>
            <header className="settings-head">
              {group && <span className="settings-eyebrow">{group.title}</span>}
              <h2 id={headingId} ref={headingRef} tabIndex={-1}>
                {active.title}
              </h2>
              <p className="muted">{active.hint}</p>
            </header>
            <Active key={active.id} />
          </div>
        </div>
      </div>
    </UnsavedContext>
  );
}
