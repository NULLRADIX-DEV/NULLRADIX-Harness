import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from 'react';
import { Link, useBlocker, useLocation, useNavigate } from 'react-router';
import { LineIcon } from '../../shared/ui/icons';
import { SectionContext, type SectionState } from './sectionContext';
import {
  GROUPS,
  SECTIONS,
  sectionMatches,
  sectionOfHash,
  subPageOfMatch,
  type ShownSection,
} from './sections';
import { LeaveDialog } from './LeaveDialog';
import { UnsavedContext, type UnsavedApi } from './unsaved';
import './settings.css';

const LEAVE_MESSAGE = 'This page has unsaved changes. They are lost when you leave.';

const FIRST: ShownSection = { section: SECTIONS[0], sub: undefined };

function SectionIcon({ path }: { path: string }) {
  return (
    <LineIcon>
      <path d={path} />
    </LineIcon>
  );
}

export function SettingsPage() {
  const location = useLocation();
  const navigate = useNavigate();
  const [query, setQuery] = useState('');
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const [flagged, setFlagged] = useState<readonly string[]>([]);
  const [asking, setAsking] = useState<{ message: string; leave: () => void } | null>(null);
  const unsaved = useRef(new Set<string>());
  const shownId = useRef('');
  const navRef = useRef<HTMLElement>(null);
  const filterRef = useRef<HTMLInputElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const headingId = useId();
  const labelsId = useId();
  const focused = useRef<string | null>(null);
  const focusStays = useRef(false);

  // another hash, such as a confirmation link, leaves the section as it is
  const named = sectionOfHash(location.hash);
  const [last, setLast] = useState<ShownSection>(named ?? FIRST);
  if (named && (named.section.id !== last.section.id || named.sub !== last.sub)) setLast(named);
  const { section: active, sub } = named ?? last;
  const key = `${active.id}/${sub ?? ''}`;

  const report = useCallback((reporter: string, dirty: boolean) => {
    if (dirty) unsaved.current.add(reporter);
    else unsaved.current.delete(reporter);
  }, []);
  const flagSubs = useCallback((ids: readonly string[]) => {
    setFlagged((previous) =>
      previous.length === ids.length && previous.every((id, at) => id === ids[at]) ? previous : ids,
    );
  }, []);

  useEffect(() => {
    shownId.current = active.id;
  }, [active.id]);

  // back, forward, a typed address and the main navigation all pass here
  const blocker = useBlocker(({ currentLocation, nextLocation }) => {
    if (unsaved.current.size === 0) return false;
    if (nextLocation.pathname !== currentLocation.pathname) return true;
    const target = sectionOfHash(nextLocation.hash);
    return target !== null && target.section.id !== shownId.current;
  });
  const ask = useCallback((message: string, leave: () => void) => {
    setAsking({ message, leave });
  }, []);
  const unsavedApi = useMemo<UnsavedApi>(() => ({ report, ask }), [report, ask]);
  const leaving =
    blocker.state === 'blocked'
      ? {
          message: LEAVE_MESSAGE,
          stay: () => {
            blocker.reset();
          },
          leave: () => {
            blocker.proceed();
          },
        }
      : asking && {
          message: asking.message,
          stay: () => {
            setAsking(null);
          },
          leave: () => {
            setAsking(null);
            asking.leave();
          },
        };

  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (unsaved.current.size > 0) event.preventDefault();
    };
    window.addEventListener('beforeunload', warn);
    return () => {
      window.removeEventListener('beforeunload', warn);
    };
  }, []);

  const showShownLink = useCallback(() => {
    navRef.current
      ?.querySelector('a[aria-current="page"]')
      ?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }, []);

  // a click or key focuses the heading; a plain load leaves the focus alone
  useEffect(() => {
    const previous = focused.current;
    focused.current = key;
    showShownLink();
    if (focusStays.current) {
      focusStays.current = false;
      return;
    }
    if (previous === null || previous === key) return;
    const heading = headingRef.current;
    if (!heading) return;
    heading.focus();
    const scroller = heading.closest('.shell-main');
    if (scroller) scroller.scrollTop = 0;
  }, [key, showShownLink]);

  // the strip of a narrow window keeps the shown page in view when the window is resized
  useEffect(() => {
    let mounted = true;
    if ('fonts' in document) {
      void document.fonts.ready.then(() => {
        if (mounted) showShownLink();
      });
    }
    window.addEventListener('resize', showShownLink);
    return () => {
      mounted = false;
      window.removeEventListener('resize', showShownLink);
    };
  }, [showShownLink]);

  const openSub = useCallback(
    (id: string) => {
      // the section asking for the sub-page puts the focus itself
      focusStays.current = true;
      void navigate(
        { pathname: location.pathname, search: location.search, hash: `${active.id}/${id}` },
        { replace: true },
      );
    },
    [navigate, location.pathname, location.search, active.id],
  );
  const state = useMemo<SectionState>(
    () => ({ headingId, sub, slot, flagSubs, openSub }),
    [headingId, sub, slot, flagSubs, openSub],
  );

  const visible = SECTIONS.filter((section) => sectionMatches(section, query));
  const group = GROUPS.find((candidate) => candidate.id === active.group);
  const subPage = active.subs?.find((candidate) => candidate.id === sub);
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
      if (!first) return;
      const page = subPageOfMatch(first, query);
      const hash = page ? `${first.id}/${page}` : first.id;
      if (first.id !== active.id) void navigate(target(hash), { replace: true });
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      links()[0]?.focus();
    }
  }

  return (
    <UnsavedContext value={unsavedApi}>
      <SectionContext value={state}>
        <div className="page settings-page">
          <h1 className="page-title settings-nav-title">Settings</h1>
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
                      <span className="side-label" id={`${labelsId}-${candidate.id}`}>
                        {candidate.title}
                      </span>
                      <ul aria-labelledby={`${labelsId}-${candidate.id}`} onKeyDown={moveFocus}>
                        {items.map((section) => {
                          const open = section.id === active.id;
                          const subs = open ? section.subs : undefined;
                          return (
                            <li key={section.id}>
                              <Link
                                to={target(section.id)}
                                replace
                                className={open ? 'active' : undefined}
                                aria-current={open ? (section.subs ? 'true' : 'page') : undefined}
                                onClick={() => {
                                  if (open && !section.subs) headingRef.current?.focus();
                                }}
                              >
                                <SectionIcon path={section.icon} />
                                <span>{section.title}</span>
                              </Link>
                              {subs && (
                                <ul
                                  className="settings-subnav"
                                  aria-label={`${section.title} pages`}
                                >
                                  {subs.map((page) => (
                                    <li key={page.id}>
                                      <Link
                                        to={target(`${section.id}/${page.id}`)}
                                        replace
                                        className={page.id === sub ? 'active' : undefined}
                                        aria-current={page.id === sub ? 'page' : undefined}
                                        onClick={() => {
                                          if (page.id === sub) headingRef.current?.focus();
                                        }}
                                      >
                                        <SectionIcon path={page.icon} />
                                        <span>{page.label}</span>
                                        {flagged.includes(page.id) && (
                                          <>
                                            <span className="settings-flag" aria-hidden="true" />
                                            <span className="visually-hidden">, has errors</span>
                                          </>
                                        )}
                                      </Link>
                                    </li>
                                  ))}
                                </ul>
                              )}
                            </li>
                          );
                        })}
                      </ul>
                    </div>
                  );
                })}
              </div>
              <p className="muted settings-nav-empty" role="status">
                {visible.length === 0 ? 'No settings match.' : ''}
              </p>
            </nav>
            <div className="settings-content">
              <header className="settings-head">
                <div className="settings-head-text">
                  {group && <span className="settings-eyebrow">{group.title}</span>}
                  <h2 id={headingId} ref={headingRef} tabIndex={-1}>
                    {active.title}
                    {subPage && <span className="settings-head-sub"> / {subPage.label}</span>}
                  </h2>
                  <p className="muted">{subPage?.hint ?? active.hint}</p>
                </div>
                <div className="settings-status-slot" ref={setSlot} />
              </header>
              <Active key={active.id} />
            </div>
          </div>
        </div>
        {leaving && (
          <LeaveDialog message={leaving.message} onStay={leaving.stay} onLeave={leaving.leave} />
        )}
      </SectionContext>
    </UnsavedContext>
  );
}
