import {
  defaultRangeExtractor,
  useVirtualizer,
  type Range,
  type VirtualItem,
} from '@tanstack/react-virtual';
import { useQuery } from '@tanstack/react-query';
import {
  Fragment,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentProps,
  type CSSProperties,
  type DragEvent,
  type FocusEvent,
} from 'react';
import { focusTransient } from '../../shared/lib/focus';
import type { Board } from '../boards/queries';
import type { HostAttributes } from '../../shared/ui/SlotHost';
import { COLUMN_LABELS, byColumn } from '../tickets/labels';
import { useBoardCards } from '../tickets/pendingDeletes';
import type { Column, Ticket, TicketCard as Card } from '../tickets/queries';
import { useActiveWork, type ActiveWork } from '../runs/activeWork';
import { teamCardsQuery, type TeamCard } from '../teams/queries';
import { useInterfaceSettings, useUpdateInterface } from '../../shared/lib/interfaceSettings';
import { Alert } from '../../shared/ui/Alert';
import { PlainButton } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { AddIcon } from '../../shared/ui/icons';
import { ResizeHandle } from '../../shared/ui/ResizeHandle';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { useToast } from '../../shared/ui/Toast';
import { onShellResize } from '../../shared/lib/shellResize';
import type { TicketPrefill } from './NewTicketDialog';
import { useShortcut } from '../palette/shortcuts';
import { QuickAdd, canQuickAdd } from './QuickAdd';
import { TicketCard } from './TicketCard';
import { DoneColumnMenu } from './DoneColumnMenu';
import { DoneSectionHead } from './DoneSectionHead';
import {
  buildDoneLayout,
  cardEntries,
  doneEntries,
  type DoneGrouping,
  type DoneLayout,
  type ListEntry,
} from './doneSections';
import { shownColumns, useHiddenColumns } from './hiddenColumns';
import { useMinuteClock } from './useMinuteClock';
import { compileFilter, filterCards, isFiltering, type BoardFilter } from './boardFilter';
import { groupStepTarget, stepTarget } from './dragRules';
import {
  COLUMN_MAX,
  COLUMN_MIN,
  columnTemplate,
  columnWidthsSetting,
  withWidth,
} from './columnWidths';
import {
  anchorOf,
  saveColumnScroll,
  saveRowScroll,
  scrollColumn,
  type ColumnScroll,
} from './boardScroll';
import { dragStore } from './dragStore';
import { useFoldedColumns } from './foldedColumns';
import { holdOf, holdingRun } from './hold';
import { BulkBar } from './BulkBar';
import { selection, useClearSelectionOn } from './selectionStore';
import { useBulk } from './useBulk';
import { useCardEdit, type CardEdit } from './useCardEdit';
import { useCardMove } from './useCardMove';
import { useTouchDrag } from './useTouchDrag';
import { DragGhost } from './DragGhost';
import { useAutoLabels } from './useAutoLabels';
import type { AutoLabels } from '../tickets/autoLabel';
import { useDensity } from './density';
import { useScrollRestore } from './useScrollRestore';
import { cardEdit, labelEdit } from './editStore';

export const WAITING_HINT =
  'Waiting follows from open dependencies; it changes when they are done.';

/** Columns with more cards than this render only the cards in view; crossing it swaps the list. */
export const WINDOWED_FROM = 40;
/** Columns that can fold away; their count stays in the head. */
const FOLDABLE: ReadonlySet<Column> = new Set(['done', 'not-needed']);
/** A first guess of a card's height before it is measured. */
const CARD_ESTIMATE = 112;
/** Themes alternate cards with nth-child by 2 and by 3; positions repeat after 6. */
const PARITY = 6;

const NO_TEAMS: ReadonlyMap<string, TeamCard> = new Map();

interface DoneView {
  layout: DoneLayout;
  // a board filter holds every section open
  filtering: boolean;
  grouping: DoneGrouping;
  onGrouping: (grouping: DoneGrouping) => void;
  showArchived: boolean;
  onShowArchived: (show: boolean) => void;
}

interface CardsProps {
  entries: readonly ListEntry[];
  // the place of each card among all cards of the column, folded sections included
  positions: ReadonlyMap<string, number>;
  // all cards of the column, which the list label counts
  size: number;
  // the sections of the done column, held open by a filter
  holdOpen: boolean;
  onSwitch: (section: string, folded: boolean) => void;
  label: string;
  openKey: string | null;
  onOpen: (key: string) => void;
  work: ReadonlyMap<string, ActiveWork>;
  teams: ReadonlyMap<string, TeamCard>;
  fresh: string | null;
  onStep: (card: Card, direction: 1 | -1) => void;
  onPick: (card: Card, mode: 'toggle' | 'range') => void;
  groupOf: (card: Card) => readonly Card[];
  edit: CardEdit;
  autoLabels: AutoLabels | null;
}

function itemOf(position: number, total: number) {
  return { role: 'listitem', 'aria-posinset': position, 'aria-setsize': total };
}

// A card or a section head with its list item attributes; a head is no item of the count.
function renderEntry(
  entry: ListEntry,
  index: number,
  props: CardsProps,
  host: Omit<HostAttributes, 'as'> & { 'data-index'?: number } = {},
) {
  if (entry.kind === 'head') {
    return (
      <DoneSectionHead
        key={entry.key}
        title={entry.title}
        count={entry.count}
        folded={entry.folded}
        fixed={props.holdOpen}
        onSwitch={() => {
          props.onSwitch(entry.section, entry.folded);
        }}
        role="listitem"
        data-entry={entry.key}
        {...host}
      />
    );
  }
  const { card } = entry;
  return (
    <TicketCard
      key={entry.key}
      ticket={card}
      onOpen={props.onOpen}
      work={props.work.get(card.key)}
      team={props.teams.get(card.key)}
      fresh={card.key === props.fresh}
      onStep={props.onStep}
      onPick={props.onPick}
      groupOf={props.groupOf}
      edit={props.edit}
      autoLabels={props.autoLabels}
      {...itemOf(props.positions.get(card.key) ?? index + 1, props.size)}
      data-key={card.key}
      {...host}
    />
  );
}

// Hidden fillers that put card `index` at the child position it had in the column, index + 2.
function fillers(position: number, index: number): number {
  return (((index + 2 - position) % PARITY) + PARITY) % PARITY;
}

function Filler() {
  return <span className="db-card-filler" hidden />;
}

// Inline, so a theme's own position or transform on cards cannot move them out of their slot.
const SLOT: CSSProperties = { position: 'absolute', left: 0, width: '100%' };

// The cards in view with the fillers each needs before it, counted from the list's first child.
function placed(items: readonly VirtualItem[]) {
  let position = 1;
  return items.map((item) => {
    const before = fillers(position, item.index);
    position += before + 1;
    return { item, before };
  });
}

// A short column: every card is in the page.
function AllCards(props: CardsProps) {
  const { entries, label } = props;
  return (
    <div className="db-cards" role="list" aria-label={label}>
      <Filler />
      {entries.map((entry, index) => renderEntry(entry, index, props))}
    </div>
  );
}

// A long column: the cards in view and the kept ones; top and gap are measured once.
function WindowedCards({
  scroller,
  anchor,
  onRestored,
  ...props
}: CardsProps & {
  scroller: HTMLElement;
  // the index of the card a restore brings to the top, once the list is measured
  anchor: number | null;
  onRestored: () => void;
}) {
  const { entries, label, openKey } = props;
  const list = useRef<HTMLDivElement>(null);
  const [focusKey, setFocusKey] = useState<string | null>(null);
  // the card opened last stays after its panel closes, so the panel can hand focus back to it
  const [lastOpen, setLastOpen] = useState(openKey);
  if (openKey !== null && openKey !== lastOpen) setLastOpen(openKey);
  const [offset, setOffset] = useState(0);
  const [gap, setGap] = useState(0);
  // null until measured
  const [head, setHead] = useState<number | null>(null);
  // the head scrolls with the column, so the list starts below it; the gap is the column's
  useLayoutEffect(() => {
    const node = list.current;
    if (node === null) return;
    setOffset(
      node.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop,
    );
    setGap(Number.parseFloat(getComputedStyle(node).rowGap) || 0);
    setHead(scroller.querySelector<HTMLElement>('.column-head')?.offsetHeight ?? 0);
  }, [scroller]);
  const kept = useMemo(
    () =>
      [focusKey, openKey, lastOpen]
        .map((key) => entries.findIndex((entry) => entry.key === key))
        .filter((index) => index >= 0),
    [entries, focusKey, openKey, lastOpen],
  );
  const extract = useCallback(
    (range: Range) =>
      [...new Set([...defaultRangeExtractor(range), ...kept])].sort((a, b) => a - b),
    [kept],
  );
  // eslint-disable-next-line react-hooks/incompatible-library -- no React Compiler in this build
  const virtualizer = useVirtualizer({
    count: entries.length,
    getScrollElement: () => scroller,
    estimateSize: () => CARD_ESTIMATE,
    gap,
    overscan: 6,
    scrollMargin: offset,
    scrollPaddingStart: head ?? 0,
    getItemKey: (index) => entries[index]?.key ?? index,
    rangeExtractor: extract,
  });
  const density = useDensity();
  // card heights change with the density
  useLayoutEffect(() => {
    virtualizer.measure();
  }, [density, virtualizer]);
  // a restore brings its card right below the head once the offset and the head are known
  useLayoutEffect(() => {
    if (anchor === null || head === null) return;
    virtualizer.scrollToIndex(anchor, { align: 'start', behavior: 'instant' });
    onRestored();
  }, [anchor, head, virtualizer, onRestored]);
  function onFocus(event: FocusEvent<HTMLDivElement>) {
    // a section head has its own attribute: data-key is for cards, which shortcuts act on
    const item = (event.target as HTMLElement).closest<HTMLElement>('[data-key], [data-entry]');
    setFocusKey(item?.dataset['key'] ?? item?.dataset['entry'] ?? null);
  }
  function onBlur(event: FocusEvent<HTMLDivElement>) {
    if (!list.current?.contains(event.relatedTarget)) setFocusKey(null);
  }
  return (
    <div
      ref={list}
      className="db-cards is-windowed"
      role="list"
      aria-label={label}
      style={{ height: virtualizer.getTotalSize() }}
      onFocus={onFocus}
      onBlur={onBlur}
    >
      {placed(virtualizer.getVirtualItems()).map(({ item, before }) => {
        const entry = entries[item.index];
        if (entry === undefined) return null;
        return (
          <Fragment key={item.key}>
            {Array.from({ length: before }, (_, at) => (
              <Filler key={at} />
            ))}
            {renderEntry(entry, item.index, props, {
              ref: virtualizer.measureElement,
              'data-index': item.index,
              style: { ...SLOT, top: item.start - offset },
            })}
          </Fragment>
        );
      })}
    </div>
  );
}

function BoardColumn({
  board,
  column,
  cards,
  total,
  done,
  folded,
  onFold,
  width,
  onLive,
  onResize,
  restore,
  onRestored,
  openKey,
  onOpen,
  work,
  teams,
  fresh,
  onCreated,
  onMore,
  onStep,
  onDrop,
  groupOf,
  edit,
  autoLabels,
}: {
  board: Board;
  column: Column;
  cards: readonly Card[];
  // all cards of the column; differs from `cards` while a filter is on
  total: number;
  // the sections and options of the done column
  done: DoneView | null;
  folded: boolean;
  onFold: () => void;
  // the stored width in px; null is the flexible one
  width: number | null;
  onLive: (px: number | null) => void;
  onResize: (px: number | null) => void;
  // where the board was left in this column, until it is brought back
  restore: ColumnScroll | null;
  onRestored: (column: Column) => void;
  openKey: string | null;
  onOpen: (key: string) => void;
  work: ReadonlyMap<string, ActiveWork>;
  teams: ReadonlyMap<string, TeamCard>;
  fresh: string | null;
  onCreated: (ticket: Ticket) => void;
  onMore: (prefill: TicketPrefill) => void;
  onStep: (card: Card, direction: 1 | -1) => void;
  onDrop: (card: Card, target: Column, group: readonly Card[]) => void;
  groupOf: (card: Card) => readonly Card[];
  edit: CardEdit;
  autoLabels: AutoLabels | null;
}) {
  // state, not a ref: the list below mounts once the column is in the page
  const [scroller, setScroller] = useState<HTMLElement | null>(null);
  const zoneRef = useRef<HTMLElement | null>(null);
  const mount = useCallback((node: HTMLElement | null) => {
    zoneRef.current = node;
    setScroller(node);
  }, []);
  const [adding, setAdding] = useState(false);
  // the sections the person opened or folded; not kept
  const [toggled, setToggled] = useState<Readonly<Record<string, boolean>>>({});
  const entries = useMemo(
    () => (done ? doneEntries(done.layout, toggled, done.filtering) : cardEntries(cards)),
    [done, toggled, cards],
  );
  const order = useMemo(
    () => entries.flatMap((entry) => (entry.kind === 'card' ? [entry.key] : [])),
    [entries],
  );
  const positions = useMemo(
    () => new Map(cards.map((card, at) => [card.key, at + 1] as const)),
    [cards],
  );
  const toggleSection = useCallback((section: string, wasFolded: boolean) => {
    setToggled((before) => ({ ...before, [section]: !wasFolded }));
  }, []);
  const onPick = useCallback(
    (card: Card, mode: 'toggle' | 'range') => {
      if (mode === 'range') selection.range(card.key, order);
      else selection.toggle(card.key);
    },
    [order],
  );
  const foldable = FOLDABLE.has(column);
  const narrowed = total !== cards.length;
  const listId = useId();
  const locked = column === 'waiting';
  const name = COLUMN_LABELS[column];
  const label = `${name}, ${String(cards.length)} ${cards.length === 1 ? 'ticket' : 'tickets'}`;
  const shown = !folded || cards.length === 0;
  const anchor = restore === null ? -1 : entries.findIndex((entry) => entry.key === restore.key);
  // a long column brings its card back through the virtualizer, which knows where it sits
  const listed = shown && anchor >= 0 && entries.length > WINDOWED_FROM;
  useLayoutEffect(() => {
    if (restore === null || scroller === null || listed) return;
    if (shown && cards.length > 0) scrollColumn(scroller, restore);
    onRestored(column);
  }, [restore, scroller, listed, shown, cards.length, column, onRestored]);
  // a scrolled column keeps its place; scrollend comes once the scrolling has stopped
  useEffect(() => {
    if (scroller === null) return;
    const save = () => {
      saveColumnScroll(board.id, column, { key: anchorOf(scroller), top: scroller.scrollTop });
    };
    scroller.addEventListener('scrollend', save);
    return () => {
      scroller.removeEventListener('scrollend', save);
    };
  }, [scroller, board.id, column]);
  // the drop look is written to the element, so a drag re-renders no card
  useEffect(() => {
    const zone = zoneRef.current;
    if (zone === null) return;
    const apply = () => {
      const state = dragStore.stateOf(column);
      if (state === 'none') delete zone.dataset['drop'];
      else zone.dataset['drop'] = state;
    };
    apply();
    return dragStore.subscribe(apply);
  }, [scroller, column]);
  function onDragOver(event: DragEvent<HTMLElement>) {
    if (dragStore.current() === null) return;
    if (dragStore.accepts(column)) {
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';
      dragStore.hover(column);
    } else {
      event.dataTransfer.dropEffect = 'none';
    }
  }
  function onDragLeave(event: DragEvent<HTMLElement>) {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) dragStore.hover(null);
  }
  function onDragDrop(event: DragEvent<HTMLElement>) {
    const card = dragStore.current();
    if (card === null) return;
    event.preventDefault();
    const accepted = dragStore.accepts(column);
    const group = dragStore.group();
    // the source card can unmount before its dragend
    dragStore.end();
    if (accepted) onDrop(card, column, group);
  }
  const listProps: CardsProps = {
    entries,
    positions,
    size: cards.length,
    holdOpen: done?.filtering ?? false,
    onSwitch: toggleSection,
    label,
    openKey,
    onOpen,
    work,
    teams,
    fresh,
    onStep,
    onPick,
    groupOf,
    edit,
    autoLabels,
  };
  return (
    <section
      ref={mount}
      className={locked ? 'column db-column locked' : 'column db-column'}
      aria-label={name}
      data-status={column}
      data-folded={shown ? undefined : 'true'}
      title={locked ? WAITING_HINT : undefined}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDragDrop}
    >
      <div className="column-head">
        <span className="column-dot" aria-hidden="true" />
        <h2>{name}</h2>
        <span className="count">
          {narrowed ? `${String(cards.length)} of ${String(total)}` : cards.length}
        </span>
        {foldable && cards.length > 0 && (
          <button
            type="button"
            className="db-column-fold"
            aria-expanded={!folded}
            aria-controls={listId}
            onClick={onFold}
          >
            {folded ? `Show ${String(cards.length)}` : 'Hide'}
          </button>
        )}
        {done && (
          <DoneColumnMenu
            grouping={done.grouping}
            onGrouping={done.onGrouping}
            archivable={done.layout.archivable}
            filtering={done.filtering}
            showArchived={done.showArchived}
            onShowArchived={done.onShowArchived}
          />
        )}
        <ResizeHandle
          className="db-column-resize"
          label={`Resize the ${name} column`}
          grow={1}
          bounds={() => ({ min: COLUMN_MIN, max: COLUMN_MAX })}
          value={width}
          measure={() => zoneRef.current?.getBoundingClientRect().width ?? COLUMN_MIN}
          onLive={onLive}
          onCommit={onResize}
        />
      </div>
      {!adding && canQuickAdd(column) && shown && (
        <button
          type="button"
          className="db-column-add"
          aria-label={`Add ticket to ${name}`}
          aria-expanded={false}
          onClick={() => {
            setAdding(true);
          }}
        >
          <AddIcon />
          <span aria-hidden="true">Add ticket</span>
        </button>
      )}
      {adding && canQuickAdd(column) && (
        <QuickAdd
          board={board}
          column={column}
          onClose={() => {
            setAdding(false);
          }}
          onMore={(title) => {
            setAdding(false);
            onMore({ title, status: column });
          }}
          onCreated={onCreated}
        />
      )}
      <div id={listId} className="db-column-body" hidden={!shown}>
        {cards.length === 0 && (
          <EmptyState className="column-empty" title={narrowed ? 'No matches' : 'No tickets'} />
        )}
        {shown &&
          cards.length > 0 &&
          (entries.length > WINDOWED_FROM ? (
            scroller && (
              <WindowedCards
                {...listProps}
                scroller={scroller}
                anchor={listed ? anchor : null}
                onRestored={() => {
                  onRestored(column);
                }}
              />
            )
          ) : (
            <AllCards {...listProps} />
          ))}
        {done && done.layout.archived > 0 && (
          <p className="db-done-archived">{`${String(done.layout.archived)} archived`}</p>
        )}
      </div>
    </section>
  );
}

type ColumnProps = ComponentProps<typeof BoardColumn>;

// The done column: it lays its cards out in sections by the clock, so only it renders each minute.
function DoneColumn({
  cards,
  count,
  filtering,
  grouping,
  archiveDays,
  onGrouping,
  ...column
}: Omit<ColumnProps, 'cards' | 'total' | 'done'> & {
  // the cards that match the board filter
  cards: readonly Card[];
  // all done cards, whatever the filter
  count: number;
  filtering: boolean;
  grouping: DoneGrouping;
  archiveDays: number;
  onGrouping: (grouping: DoneGrouping) => void;
}) {
  // not kept, and gone with the board: the column is keyed by it
  const [showArchived, setShowArchived] = useState(false);
  const now = useMinuteClock();
  const layout = useMemo(
    () => buildDoneLayout(cards, { grouping, archiveDays, showArchived, filtering, now }),
    [cards, grouping, archiveDays, showArchived, filtering, now],
  );
  const view = useMemo<DoneView>(
    () => ({
      layout,
      filtering,
      grouping,
      onGrouping,
      showArchived,
      onShowArchived: setShowArchived,
    }),
    [layout, filtering, grouping, onGrouping, showArchived],
  );
  const listed = useMemo(() => layout.sections.flatMap((section) => section.cards), [layout]);
  return (
    <BoardColumn {...column} cards={listed} total={filtering ? count : layout.shown} done={view} />
  );
}

// The eight columns of a board with the cards in the order the daemon returns them.
export function BoardColumns({
  board,
  openKey,
  onOpen,
  filter,
  onClearFilter,
  onMore,
}: {
  board: Board;
  openKey: string | null;
  onOpen: (key: string) => void;
  filter: BoardFilter;
  onClearFilter: () => void;
  onMore: (prefill: TicketPrefill) => void;
}) {
  const { status, data, refetch } = useBoardCards(board.id);
  const toast = useToast();
  const [fresh, setFresh] = useState<string | null>(null);
  const container = useRef<HTMLDivElement | null>(null);
  // state too, so the touch drag attaches once the board is in the page
  const [boardNode, setBoardNode] = useState<HTMLDivElement | null>(null);
  const mountBoard = useCallback((node: HTMLDivElement | null) => {
    container.current = node;
    setBoardNode(node);
  }, []);
  // While the sidebar moves the board keeps its width, so cards do not reflow every frame
  useEffect(
    () =>
      onShellResize((phase) => {
        const node = container.current;
        if (node === null) return;
        if (phase === 'start') node.style.width = `${String(node.getBoundingClientRect().width)}px`;
        else node.style.removeProperty('width');
      }),
    [],
  );
  // Try again swaps the alert for the skeleton; the focus follows to what the retry brings
  const retried = useRef(false);
  const landing = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    if (!retried.current || status === 'pending') return;
    retried.current = false;
    const button = landing.current?.querySelector('button');
    if (button) button.focus();
    else if (container.current) focusTransient(container.current);
  }, [status]);
  const move = useCardMove(board.id, onOpen);
  const bulk = useBulk(board.id);
  const edit = useCardEdit(board.id);
  const autoLabels = useAutoLabels();
  const density = useDensity();
  const settings = useInterfaceSettings();
  const updateSettings = useUpdateInterface();
  const hidden = useHiddenColumns();
  const columns = useMemo(() => shownColumns(hidden), [hidden]);
  const [restores, restored] = useScrollRestore(board.id, status === 'success' ? boardNode : null);
  const widths = columnWidthsSetting.use();
  const template = useMemo(
    () =>
      ({
        '--db-columns-template': columnTemplate(widths, columns),
        '--db-column-count': columns.length,
      }) as CSSProperties,
    [widths, columns],
  );
  useShortcut({
    keys: '',
    label: 'Move the focused card, or the selection it is in, to the next or previous column',
    group: 'Board',
    shown: ['Shift', 'Left', 'Right'],
  });
  // the card remounts in its new column; focus follows it once it is there
  const refocus = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (refocus.current === null) return;
    const node = container.current?.querySelector<HTMLElement>(
      `[data-key="${refocus.current}"] .db-card-open`,
    );
    if (!node) return;
    refocus.current = null;
    node.focus();
  });
  // a step waits for the one before: until its answer comes the card has the old version
  const stepping = useRef(false);
  async function moveFocused(card: Card, run: () => Promise<boolean>) {
    stepping.current = true;
    refocus.current = card.key;
    try {
      if (!(await run())) refocus.current = null;
    } finally {
      stepping.current = false;
    }
  }
  function step(card: Card, direction: 1 | -1) {
    if (stepping.current) return;
    const group = groupOf(card);
    if (group.length > 1) {
      const target = groupStepTarget(group, direction, hidden);
      if (target === null) return;
      const keys = group.map((each) => each.key);
      void moveFocused(card, async () =>
        (await bulk.moveTo(keys, target, { keep: 'moved' })).includes(card.key),
      );
      return;
    }
    const hold = holdOf(shownWork.get(card.key));
    if (hold !== undefined) {
      toast({ message: holdingRun(hold, card.key) });
      return;
    }
    const target = stepTarget(card, direction, hidden);
    if (target !== null) void moveFocused(card, () => move(card, target));
  }
  function drop(card: Card, target: Column, group: readonly Card[]) {
    if (group.length > 1) {
      void bulk.moveTo(
        group.map((each) => each.key),
        target,
      );
    } else {
      void move(card, target);
    }
  }
  // dragging a selected card takes the whole selection when it sits in one column
  function groupOf(card: Card): readonly Card[] {
    const chosen = (data ?? []).filter((other) => selection.has(other.key));
    const together = chosen.length > 1 && chosen.every((other) => other.column === card.column);
    return selection.has(card.key) && together ? chosen : [card];
  }
  function created(ticket: Ticket) {
    setFresh(ticket.key);
    // a column the person left off the board shows no card, whatever the filter says
    if (hidden.has(ticket.column)) {
      toast({
        message: `${ticket.key} created - in a hidden column`,
        action: {
          label: 'Open',
          onAction: () => {
            onOpen(ticket.key);
          },
        },
      });
      return;
    }
    const matches = compileFilter(filter);
    if (matches === null || matches(ticket)) {
      toast({
        message: `${ticket.key} created`,
        action: {
          label: 'Open',
          onAction: () => {
            onOpen(ticket.key);
          },
        },
      });
      return;
    }
    toast({
      message: `${ticket.key} created - hidden by filter`,
      action: { label: 'Show', onAction: onClearFilter },
    });
  }
  const { shown: shownWork } = useActiveWork();
  const teamCards = useQuery(teamCardsQuery(board.id));
  const teams = useMemo(
    () =>
      teamCards.data ? new Map(teamCards.data.map((item) => [item.ticketKey, item])) : NO_TEAMS,
    [teamCards.data],
  );
  const [foldedColumns, toggleFold] = useFoldedColumns(board.id);
  useClearSelectionOn(`${board.id}:${JSON.stringify(filter)}`);
  useTouchDrag(boardNode, {
    cardOf: (key) => data?.find((card) => card.key === key),
    groupOf,
    drop,
    heldBy: (key) => holdOf(shownWork.get(key)),
  });
  // the row keeps its place too
  useEffect(() => {
    if (boardNode === null) return;
    const save = () => {
      saveRowScroll(board.id, boardNode.scrollLeft);
    };
    boardNode.addEventListener('scrollend', save);
    return () => {
      boardNode.removeEventListener('scrollend', save);
    };
  }, [boardNode, board.id]);
  useEffect(() => {
    if (data) selection.retain(new Set(data.map((card) => card.key)));
  }, [data]);
  useShortcut({
    keys: 'e',
    label: 'Edit the title of the focused card',
    group: 'Board',
    shown: ['E', 'F2'],
    run: () => {
      const key = document.activeElement?.closest<HTMLElement>('[data-key]')?.dataset['key'];
      if (key !== undefined) cardEdit.start(key);
    },
  });
  useShortcut({
    keys: 'l',
    label: 'Edit the labels of the focused card',
    group: 'Board',
    run: () => {
      const key = document.activeElement?.closest<HTMLElement>('[data-key]')?.dataset['key'];
      if (key !== undefined) labelEdit.start(key);
    },
  });
  useShortcut({
    keys: 'x',
    label: 'Select the focused card',
    group: 'Board',
    run: () => {
      const key = document.activeElement?.closest<HTMLElement>('[data-key]')?.dataset['key'];
      if (key !== undefined) selection.toggle(key);
    },
  });
  useShortcut({
    keys: '',
    label: 'Add cards to the selection',
    group: 'Board',
    shown: ['Ctrl', 'Click'],
  });
  useShortcut({
    keys: '',
    label: 'Select a range in a column',
    group: 'Board',
    shown: ['Shift', 'Click'],
  });
  const all = useMemo(() => (data ? byColumn(data) : null), [data]);
  const shown = useMemo(() => (data ? byColumn(filterCards(data, filter)) : null), [data, filter]);
  const filtering = isFiltering(filter);
  const { doneGrouping: grouping, doneArchiveDays: archiveDays } = settings;
  const setGrouping = useCallback(
    (next: DoneGrouping) => {
      updateSettings({ doneGrouping: next });
    },
    [updateSettings],
  );
  if (status === 'pending') {
    return (
      <SkeletonGroup label="tickets" className="columns db-columns" style={template}>
        {columns.map((column) => (
          <section key={column} className="column db-column" data-status={column}>
            <div className="column-head">
              <span className="column-dot" aria-hidden="true" />
              <h2>{COLUMN_LABELS[column]}</h2>
            </div>
            <div className="db-column-body">
              <div className="db-cards">
                <Skeleton variant="card" />
                <Skeleton variant="card" />
              </div>
            </div>
          </section>
        ))}
      </SkeletonGroup>
    );
  }
  if (status === 'error') {
    return (
      <div ref={landing} className="db-landing">
        <Alert
          tone="danger"
          title="Could not load the tickets."
          onRetry={() => {
            retried.current = true;
            void refetch();
          }}
        />
      </div>
    );
  }
  const empty = filtering && data.length > 0 && columns.every((c) => !shown?.get(c)?.length);
  if (empty) {
    return (
      <div ref={landing} className="db-landing">
        <EmptyState
          className="db-filter-empty"
          title="No tickets match these filters"
          action={<PlainButton onClick={onClearFilter}>Clear filters</PlainButton>}
        />
      </div>
    );
  }
  return (
    <div
      ref={mountBoard}
      role="group"
      aria-label="Tickets"
      className="columns db-columns"
      style={template}
      data-density={density}
      onFocus={() => {
        refocus.current = null;
      }}
    >
      {columns.map((column) => {
        const props = {
          board,
          column,
          fresh,
          onCreated: created,
          onMore,
          onStep: step,
          onDrop: drop,
          groupOf,
          edit,
          autoLabels,
          folded: foldedColumns.has(column),
          onFold: () => {
            toggleFold(column);
          },
          width: widths[column] ?? null,
          onLive: (px: number | null) => {
            container.current?.style.setProperty(
              '--db-columns-template',
              columnTemplate(withWidth(widths, column, px), columns),
            );
          },
          onResize: (px: number | null) => {
            columnWidthsSetting.set(withWidth(widths, column, px));
          },
          restore: restores[column] ?? null,
          onRestored: restored,
          openKey,
          onOpen,
          work: shownWork,
          teams,
        };
        // the sections open and the archive shown belong to the board
        const key = `${board.id}:${column}`;
        return column === 'done' ? (
          <DoneColumn
            key={key}
            {...props}
            cards={shown?.get(column) ?? []}
            count={all?.get(column)?.length ?? 0}
            filtering={filtering}
            grouping={grouping}
            archiveDays={archiveDays}
            onGrouping={setGrouping}
          />
        ) : (
          <BoardColumn
            key={key}
            {...props}
            cards={shown?.get(column) ?? []}
            total={all?.get(column)?.length ?? 0}
            done={null}
          />
        );
      })}
      <BulkBar boardId={board.id} cards={data} />
      <DragGhost />
    </div>
  );
}
