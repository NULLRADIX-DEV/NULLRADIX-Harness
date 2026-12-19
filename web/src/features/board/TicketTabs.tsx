import { useQuery } from '@tanstack/react-query';
import { useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { TicketMerges } from '../merge/TicketMerges';
import { TicketQuestions } from '../questions/TicketQuestions';
import { ticketRunsQuery } from '../runs/dispatchQueries';
import { TicketRuns } from '../runs/TicketRuns';
import { waitsForReview } from '../review/reason';
import { TicketReview } from '../review/TicketReview';
import { TeamTab } from '../teams/TeamTab';
import { teamCardsQuery } from '../teams/queries';
import type { TicketDetail } from '../tickets/queries';
import { ticketCommitsQuery } from './commitQueries';
import { TextTab, type TextField } from './TextTab';
import { TicketComments } from './TicketComments';
import { TicketSteps } from './TicketSteps';
import { TicketTimeline } from './TicketTimeline';
import type { TicketActions } from './useTicketActions';

export type TabKey =
  TextField | 'steps' | 'comments' | 'questions' | 'review' | 'activity' | 'team';
type ActivityKey = 'runs' | 'merges' | 'history';

interface Tab<Key extends string> {
  key: Key;
  label: string;
  filled: boolean;
  content: ReactNode;
}

const TEXTS: Readonly<Record<TextField, { label: string; empty: string }>> = {
  description: { label: 'Description', empty: 'No description yet.' },
  acceptance: { label: 'Acceptance', empty: 'No acceptance criteria yet.' },
  plan: { label: 'Plan', empty: 'No plan yet.' },
  handbook: { label: 'Handbook', empty: 'No handbook yet.' },
  diagram: {
    label: 'Diagram',
    empty: 'No diagram yet. Edit it as Mermaid source without a code fence.',
  },
};

// Content of a ticket in tabs; every panel stays mounted so open drafts survive a switch.
export function TicketTabs({
  detail,
  actions,
  active,
  onActive: setActive,
  commentId = null,
}: {
  detail: TicketDetail;
  actions: TicketActions;
  active: TabKey;
  onActive: (key: TabKey) => void;
  commentId?: string | null;
}) {
  const { ticket, steps, history, comments } = detail;
  const { data: runs = [] } = useQuery(ticketRunsQuery(ticket.key));
  // the board's team list shows whether the ticket has a team without a 404 per ticket
  const { data: hasTeam = false } = useQuery({
    ...teamCardsQuery(ticket.boardId),
    select: (cards) => cards.some((card) => card.ticketKey === ticket.key),
  });
  const [activity, setActivity] = useState<ActivityKey>('runs');
  // The commits are read from git only while the history is shown.
  const { data: commits, isError: commitsFailed } = useQuery({
    ...ticketCommitsQuery(ticket.key),
    enabled: active === 'activity' && activity === 'history',
  });

  const textTab = (field: TextField): Tab<TabKey> => ({
    key: field,
    label: TEXTS[field].label,
    filled: ticket[field].trim() !== '',
    content: (
      <TextTab
        ticket={ticket}
        field={field}
        label={TEXTS[field].label}
        empty={TEXTS[field].empty}
        actions={actions}
      />
    ),
  });
  const activityTabs: Tab<ActivityKey>[] = [
    {
      key: 'runs',
      label: runs.length > 0 ? `Runs (${String(runs.length)})` : 'Runs',
      filled: false,
      content: <TicketRuns ticketKey={ticket.key} />,
    },
    {
      key: 'merges',
      label: 'Merges',
      filled: false,
      // The list reads git-side jobs only while shown.
      content:
        active === 'activity' && activity === 'merges' ? (
          <TicketMerges
            ticketKey={ticket.key}
            version={ticket.version}
            status={ticket.status}
            blockedReason={ticket.blockedReason}
            branch={ticket.branch}
          />
        ) : null,
    },
    {
      key: 'history',
      label: 'History',
      filled: false,
      content: (
        <TicketTimeline
          history={history}
          comments={comments}
          runs={runs}
          commits={commits}
          commitsFailed={commitsFailed}
          actions={actions}
          boardId={ticket.boardId}
        />
      ),
    },
  ];

  const tabs: Tab<TabKey>[] = [
    textTab('description'),
    {
      key: 'steps',
      label: `Steps (${String(ticket.stepsDone)}/${String(ticket.stepsTotal)})`,
      filled: false,
      content: <TicketSteps steps={steps} actions={actions} />,
    },
    {
      key: 'comments',
      label: `Comments (${String(comments.length)})`,
      filled: false,
      content: (
        <TicketComments
          comments={comments}
          actions={actions}
          boardId={ticket.boardId}
          markedId={commentId}
        />
      ),
    },
    {
      key: 'activity',
      label: runs.length > 0 ? `Activity (${String(runs.length)})` : 'Activity',
      filled: false,
      content: (
        <TabGroup
          label="Ticket activity"
          rows={[activityTabs]}
          active={activity}
          onActive={setActivity}
        />
      ),
    },
    {
      key: 'questions',
      label:
        ticket.openQuestions.length > 0
          ? `Questions (${String(ticket.openQuestions.length)})`
          : 'Questions',
      filled: false,
      content: <TicketQuestions ticket={ticket} />,
    },
    ...(hasTeam
      ? [
          {
            key: 'team' as const,
            label: 'Team',
            filled: false,
            // the team and its channel are read only while the tab is shown
            content: active === 'team' ? <TeamTab ticketKey={ticket.key} /> : null,
          },
        ]
      : []),
    ...(ticket.branch
      ? [
          {
            key: 'review' as const,
            label: 'Review',
            filled: false,
            // the review reads git; it loads only while it is shown
            content:
              active === 'review' ? (
                <TicketReview
                  ticketKey={ticket.key}
                  version={ticket.version}
                  waiting={waitsForReview(ticket.status, ticket.blockedReason)}
                />
              ) : null,
          },
        ]
      : []),
  ];

  return (
    <TabGroup
      label="Ticket content"
      rows={[
        tabs,
        [textTab('acceptance'), textTab('plan'), textTab('handbook'), textTab('diagram')],
      ]}
      active={active}
      onActive={setActive}
    />
  );
}

function TabGroup<Key extends string>({
  label,
  rows,
  active,
  onActive,
}: {
  label: string;
  rows: Tab<Key>[][];
  active: Key;
  onActive: (key: Key) => void;
}) {
  const buttons = useRef(new Map<Key, HTMLButtonElement>());
  const id = useId();
  const tabs = rows.flat();
  // A change elsewhere can remove the Review tab while the user is viewing it.
  const selected = tabs.find((tab) => tab.key === active) ?? tabs[0];

  function onKeyDown(event: KeyboardEvent<HTMLButtonElement>, tab: Tab<Key>) {
    const index = tabs.indexOf(tab);
    let next: Tab<Key> | undefined;
    switch (event.key) {
      case 'ArrowRight':
        next = tabs[(index + 1) % tabs.length];
        break;
      case 'ArrowLeft':
        next = tabs[(index - 1 + tabs.length) % tabs.length];
        break;
      case 'Home':
        next = tabs[0];
        break;
      case 'End':
        next = tabs.at(-1);
        break;
      default:
        return;
    }
    event.preventDefault();
    if (!next) return;
    onActive(next.key);
    buttons.current.get(next.key)?.focus();
  }

  return (
    <div className="db-tabs">
      <div role="tablist" aria-label={label} className="db-tablist">
        {rows.map((row) => (
          <div role="presentation" className="db-tab-row" key={row[0]?.key}>
            {row.map((tab) => (
              <button
                key={tab.key}
                ref={(button) => {
                  if (button) buttons.current.set(tab.key, button);
                  else buttons.current.delete(tab.key);
                }}
                type="button"
                role="tab"
                id={`${id}-tab-${tab.key}`}
                aria-selected={tab === selected}
                aria-controls={`${id}-panel-${tab.key}`}
                tabIndex={tab === selected ? 0 : -1}
                className={tab === selected ? 'active' : undefined}
                onClick={() => {
                  onActive(tab.key);
                }}
                onKeyDown={(event) => {
                  onKeyDown(event, tab);
                }}
              >
                {tab.label}
                {tab.filled && (
                  <span aria-hidden="true" className="db-tab-dot">
                    &nbsp;&bull;
                  </span>
                )}
              </button>
            ))}
          </div>
        ))}
      </div>
      {tabs.map((tab) => (
        <div
          key={tab.key}
          role="tabpanel"
          id={`${id}-panel-${tab.key}`}
          aria-labelledby={`${id}-tab-${tab.key}`}
          className="db-tabpanel"
          hidden={tab !== selected}
        >
          {tab.content}
        </div>
      ))}
    </div>
  );
}
