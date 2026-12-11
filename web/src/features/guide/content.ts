import commands from './commands.json';

// A way to do a step; a step with options shows one at a time.
export interface GuideOption {
  label: string;
  // the id of a command in commands.json
  command?: string;
  // where to do it when no command does
  place?: string;
  when: string;
}

export interface GuideStep {
  step: string;
  command?: string;
  place?: string;
  when: string;
  options?: readonly GuideOption[];
}

export interface GuideTerm {
  term: string;
  meaning: string;
}

export interface GuideFaq {
  question: string;
  answer: string;
}

// Text may hold `code` in backticks.
export type GuideBlock =
  | { kind: 'text'; text: string }
  | { kind: 'heading'; text: string }
  | { kind: 'list'; label: string; items: readonly string[] }
  | { kind: 'steps'; label: string; steps: readonly GuideStep[] }
  | { kind: 'terms'; terms: readonly GuideTerm[] }
  | { kind: 'faq'; items: readonly GuideFaq[] };

export interface GuideSection {
  id: string;
  title: string;
  blocks: readonly GuideBlock[];
}

const COMMAND_TEXTS: ReadonlyMap<string, string> = new Map(
  commands.map(({ id, command }) => [id, command]),
);

export function commandText(id: string): string {
  const command = COMMAND_TEXTS.get(id);
  if (command === undefined) throw new Error(`The guide names the unknown command ${id}`);
  return command;
}

const WORKFLOW: GuideSection = {
  id: 'workflow',
  title: 'Workflow',
  blocks: [
    {
      kind: 'text',
      text: 'From an idea to merged code. Slash commands run in Claude Code with the NULLRADIX plugin installed; shell commands run in a terminal.',
    },
    {
      kind: 'steps',
      label: 'Workflow steps',
      steps: [
        {
          step: 'Clarify the idea',
          when: 'Claude asks you in rounds and settles terms in GLOSSARY.md. Nothing is built and no ticket is made.',
          options: [
            {
              label: 'Grill',
              command: 'grill',
              when: 'Rounds of questions with a recommendation each, in one session. Decisions that are hard to undo become ADRs.',
            },
            {
              label: 'Wayfinder',
              command: 'wayfinder',
              when: 'For large efforts: the goal and the open questions live in a map under docs/clarification, and each question gets its own session.',
            },
          ],
        },
        {
          step: 'Write the spec and the plan',
          place: 'In the same session, say yes when Claude offers it',
          when: 'The summary becomes `docs/superpowers/specs/YYYY-MM-DD-topic-design.md`. Ask for the plan next; it goes under `docs/superpowers/plans`.',
        },
        {
          step: 'Turn the plan into tickets',
          command: 'tasks',
          when: 'Cuts the tasks out of the spec and the plan and creates one ticket per task. Each ticket stands alone: files, code, command and expected result.',
        },
        {
          step: 'Plan the tickets',
          place: 'Board, move a ticket into In planning',
          when: 'A plan run writes the plan, the handbook and the acceptance criteria and moves the ticket to Planned. A question comes up if a decision is missing.',
        },
        {
          step: 'Build',
          when: 'Each ticket gets its own branch and worktree. Pick who builds it.',
          options: [
            {
              label: 'Implement skill',
              command: 'implement',
              when: 'Claude takes the ticket you name, or the next planned one, and works test first in its worktree. It keeps steps and comments current and ends with review and acceptance.',
            },
            {
              label: 'Run from the board',
              place: 'Board, move a planned ticket into In progress',
              when: 'Starts a work run for that ticket. It needs plan, handbook and acceptance, and no open dependency or question.',
            },
            {
              label: 'Dispatcher',
              command: 'dispatcher-enable',
              when: 'Starts every ready ticket with the label auto by itself. See the Dispatcher section.',
            },
          ],
        },
        {
          step: 'Review and merge',
          when: 'A finished ticket waits for you with its changed files and test runs. Accept it to merge, or send it back with feedback.',
          options: [
            {
              label: 'In the app',
              place: 'Inbox, then the ticket panel',
              when: 'Use Accept to merge it, or Return to agent to send it back with feedback.',
            },
            {
              label: 'Accept',
              command: 'ticket-accept',
              when: 'Finishes a ticket that waits for a person. The merge follows.',
            },
            {
              label: 'Send back',
              command: 'ticket-return',
              when: 'Sends the ticket back to the agent with your feedback.',
            },
            {
              label: 'Merge again',
              command: 'ticket-merge',
              when: 'Tries the merge once more after you fixed what blocked it.',
            },
          ],
        },
        {
          step: 'Decide questions',
          when: 'A missing decision is a question, and its tickets wait for it. Only you decide.',
          options: [
            {
              label: 'In the app',
              place: 'Questions page',
              when: 'Research asks Claude to look up options in the code. You pick one and decide.',
            },
            {
              label: 'Ask Claude',
              command: 'question-skill',
              when: 'Claude writes the question with options, pros and cons and a recommendation. It never decides.',
            },
            {
              label: 'In the terminal',
              command: 'question-list',
              when: 'Lists the open questions. Answers are given in the app.',
            },
          ],
        },
        {
          step: 'Read and edit documents',
          place: 'Docs page',
          when: 'Shows the specs, plans, maps, GLOSSARY.md and ADRs of the repository of the board. Select text in a spec, a plan or a map and choose Edit to change that section.',
        },
      ],
    },
  ],
};

const DISPATCHER: GuideSection = {
  id: 'dispatcher',
  title: 'Dispatcher',
  blocks: [
    {
      kind: 'text',
      text: 'The dispatcher lives in the daemon and starts ready tickets without you. About once a minute it looks at the planned tickets and starts a Claude run for each ready one, as `worker-KEY`. It starts at most as many as the WIP limit allows, one by default. A new install has it off.',
    },
    { kind: 'heading', text: 'When a ticket is ready' },
    {
      kind: 'list',
      label: 'A ticket is ready when',
      items: [
        'Its status is Planned, nobody has it, and its planning flag is cleared.',
        'It has the label auto and not the label manual. Both names can be changed in the settings.',
        'Plan, handbook and acceptance criteria are filled in.',
        'No dependency is open, and a finished dependency is merged. No question of it is open.',
        'Labels such as profile: and account: name something that exists.',
        'Its board has a repository with a checkout on this machine.',
        'No budget of its project is reached.',
      ],
    },
    {
      kind: 'text',
      text: 'The dispatcher itself must be on, not paused, inside its time window, under the WIP limit, and no budget over all runs may be reached. The first missing point is named by the dispatcher status.',
    },
    { kind: 'heading', text: 'Outcomes of a run' },
    {
      kind: 'terms',
      terms: [
        {
          term: 'Review',
          meaning:
            'The default for a finished ticket. It waits in the Inbox with its changed files and the tests it ran. Accept merges it, and Return to agent sends it back with feedback.',
        },
        {
          term: 'Done',
          meaning:
            'The branch is merged into the target branch as a merge commit or a squash, as the settings say, and worktree and branch are cleaned up. It follows right away only with the review off or in autopilot, else after you accept.',
        },
        {
          term: 'Human Interaction',
          meaning:
            'The work is finished, but the agent could not check it itself. The ticket is blocked with that reason until you accept it. Nothing is merged before.',
        },
        {
          term: 'Blocked',
          meaning:
            'Something else is missing, such as access or the environment. The ticket is blocked with the reason, and nothing is merged.',
        },
        {
          term: 'Question',
          meaning:
            'A decision is missing. The ticket waits for the question and is ready again once it is decided.',
        },
        {
          term: 'Abort',
          meaning:
            'The run ended without a result, for example by timeout or turn limit. The ticket goes back to Planned and the next try uses a bigger profile, unless escalation is off. After the attempts of the settings it is blocked.',
        },
        {
          term: 'Usage limit',
          meaning:
            'The ticket goes back to Planned, and nothing new starts for a while. The pause is set in the dispatcher settings.',
        },
        {
          term: 'Failed merge',
          meaning:
            'The ticket is blocked with the reason of the merge. It also shows in the Inbox. Fix the cause, then merge again.',
        },
      ],
    },
    {
      kind: 'text',
      text: 'With autopilot on, runs get no review before the merge and no Human Interaction. Research decides their questions, and dead ends block the ticket.',
    },
    { kind: 'heading', text: 'Set it up' },
    {
      kind: 'steps',
      label: 'Set up the dispatcher',
      steps: [
        {
          step: 'Link the repository',
          place: 'Get started, Link a repository',
          when: 'The board needs a repository with a checkout on this machine. Without it the dispatcher takes no ticket of the board.',
        },
        {
          step: 'Connect a Claude account',
          place: 'Settings, Accounts',
          when: 'Runs use the Claude accounts of NULLRADIX. At least one enabled account must be logged in.',
        },
        {
          step: 'Switch it on',
          when: 'Either way is the same switch.',
          options: [
            {
              label: 'In the app',
              place: 'Settings, Dispatcher, Dispatcher on',
              when: 'The settings page also holds the WIP limit, the time window, profiles, rules, merge strategy, checks and prompts.',
            },
            {
              label: 'In the terminal',
              command: 'dispatcher-enable',
              when: 'Starts new tickets, whatever the configuration says. The disable command stops it.',
            },
          ],
        },
        {
          step: 'Prepare a ticket',
          command: 'board-skill',
          when: 'Then tell Claude to prepare a ticket for the dispatcher. It fills the gaps, sets the label auto and says what is still missing.',
        },
        {
          step: 'Watch it work',
          place: 'Board, the Dispatcher button',
          when: 'Shows the state, the workers, the merges and the log. Run pass now checks right away.',
        },
      ],
    },
    { kind: 'heading', text: 'Commands' },
    {
      kind: 'steps',
      label: 'Dispatcher commands',
      steps: [
        {
          step: 'See what it does',
          command: 'dispatcher-status',
          when: 'Shows the state and which planned tickets are ready, and what holds back the others.',
        },
        {
          step: 'Check right away',
          command: 'dispatcher-run',
          when: 'Runs one pass now instead of waiting for the next minute.',
        },
        {
          step: 'Pause for a while',
          command: 'dispatcher-pause',
          when: 'Nothing new starts for that long, up to a day. Running runs go on.',
        },
        {
          step: 'Lift the pause',
          command: 'dispatcher-resume',
          when: 'Also lifts the pause after a usage limit.',
        },
        {
          step: 'Turn it on or off',
          when: 'Overrides the configuration. Running runs are not stopped.',
          options: [
            { label: 'On', command: 'dispatcher-enable', when: 'Starts new tickets again.' },
            { label: 'Off', command: 'dispatcher-disable', when: 'Starts no new tickets.' },
          ],
        },
        {
          step: 'Work on more tickets at once',
          command: 'dispatcher-wip',
          when: 'Sets the WIP limit, the number of tickets worked on at the same time.',
        },
      ],
    },
  ],
};

const TERMINAL: GuideSection = {
  id: 'terminal',
  title: 'Terminal',
  blocks: [
    {
      kind: 'text',
      text: 'You do not need these day to day, because Claude runs them for you. Use them when you work without Claude. Every command has a help page, for example `nullradix ticket --help`.',
    },
    {
      kind: 'steps',
      label: 'Terminal commands',
      steps: [
        {
          step: 'Check the daemon',
          command: 'status',
          when: 'Says whether the daemon is running.',
        },
        {
          step: 'Open the app',
          command: 'open',
          when: 'Opens the web app in the browser, signed in. The desktop app does not need it.',
        },
        {
          step: 'List ready tickets',
          command: 'ticket-list-planned',
          when: 'Lists the planned tickets of the board of the current folder.',
        },
        {
          step: 'Read a ticket',
          command: 'ticket-show',
          when: 'Shows description, acceptance criteria, steps and comments.',
        },
        {
          step: 'See what waits for you',
          command: 'inbox',
          when: 'Lists failed merges, questions, acceptances, blocked tickets and notes.',
        },
        {
          step: 'Read comments on documents',
          command: 'doc-comments',
          when: 'Lists the open comments on specs and plans of a topic, or on one document by its path.',
        },
        {
          step: 'Resolve a comment on a document',
          command: 'doc-resolve',
          when: 'Marks a comment as resolved and keeps your answer with it.',
        },
        {
          step: 'List sessions',
          command: 'session-list',
          when: 'Lists the Claude Code sessions that run right now.',
        },
        {
          step: 'See the costs',
          command: 'costs',
          when: 'Shows what the runs cost in dollars and tokens, by day.',
        },
        {
          step: 'Confirm this browser',
          command: 'confirm',
          when: 'Confirms the open browser session for changes the app protects, such as installing the plugin.',
        },
        {
          step: 'Back up the database',
          command: 'backup-create',
          when: 'Writes a backup now. Settings, Backups lists them.',
        },
        {
          step: 'Open a terminal in a worktree',
          place: 'Ticket panel, Terminal',
          when: 'Only in the desktop app. The other buttons open the worktree in VS Code or the file manager.',
        },
      ],
    },
  ],
};

const SETUP: GuideSection = {
  id: 'setup',
  title: 'Setup',
  blocks: [
    {
      kind: 'text',
      text: 'The Get started page in the app checks most of this for you and follows what is done. Here are the same steps in order.',
    },
    {
      kind: 'steps',
      label: 'Setup steps',
      steps: [
        {
          step: 'Install NULLRADIX',
          place: 'Releases page of NULLRADIX-Harness on GitHub',
          when: 'Get the installer or the command line archive for your system. The Windows installer puts nullradix on your PATH, so open a new terminal afterwards.',
        },
        {
          step: 'Start NULLRADIX',
          when: 'The daemon must run. It keeps your boards and starts the runs.',
          options: [
            {
              label: 'Desktop app',
              place: 'Start NULLRADIX like any app',
              when: 'It starts the daemon, opens a window and stays in the tray when you close it. Runs go on.',
            },
            {
              label: 'Daemon only',
              command: 'serve',
              when: 'Runs the daemon in this terminal. Leave it open, and use the open command in another terminal.',
            },
          ],
        },
        {
          step: 'Install the plugin',
          when: 'Puts the skills, hooks and rules into the Claude folder of every account.',
          options: [
            {
              label: 'In the terminal',
              command: 'install',
              when: 'Safe to run again. Add `--dry-run` to see what it would do.',
            },
            {
              label: 'In the app',
              place: 'Get started, Install the Claude plugin',
              when: 'The same install. It asks you to confirm the session first.',
            },
          ],
        },
        {
          step: 'Connect a Claude account',
          place: 'Get started, Connect a Claude account',
          when: 'Runs are spread over your Claude accounts. Add one under Settings, Accounts and log it in.',
        },
        {
          step: 'Add a project and a board',
          place: 'Board page, New board',
          when: 'The dialog creates the project too. A project key such as ARC starts the ticket keys.',
        },
        {
          step: 'Link the repository',
          place: 'Get started, Link a repository',
          when: 'Pick the folder of the checkout on this machine. Every machine keeps its own folder.',
        },
        {
          step: 'Set up the project',
          when: 'It writes the project rules, turns the plugin on for the project and binds the board of this repository.',
          options: [
            {
              label: 'In the terminal',
              command: 'init',
              when: 'Run it in the project folder.',
            },
            {
              label: 'Ask Claude',
              command: 'setup-skill',
              when: 'Installs the plugin if needed and asks once whether to set up this project.',
            },
          ],
        },
        {
          step: 'Reload the plugin in running sessions',
          command: 'reload-plugins',
          when: 'Type it in a Claude Code session that is already open. New sessions pick the plugin up on their own.',
        },
      ],
    },
  ],
};

const UPDATE: GuideSection = {
  id: 'update',
  title: 'Update',
  blocks: [
    {
      kind: 'text',
      text: 'The desktop app never installs an update on its own. It looks for an update every six hours and when you ask. Running runs go on while it installs, and the app picks up their results after the restart.',
    },
    {
      kind: 'steps',
      label: 'Update steps',
      steps: [
        {
          step: 'Look for an update',
          place: 'Tray menu, Check for updates',
          when: 'When one is found, a dialog shows the release notes. Install now installs it, and Later puts it off. The tray item Install update does the same.',
        },
        {
          step: 'Read what changed',
          place: 'The Updated to dialog after the restart',
          when: 'Shows the release notes of the version you now run.',
        },
        {
          step: 'Update the plugin',
          when: 'A new version may carry new skills. The app offers the plugin update when it is outdated.',
          options: [
            {
              label: 'In the app',
              place: 'The plugin prompt, or Settings, Claude plugin',
              when: 'Installs the new plugin into every account.',
            },
            {
              label: 'In the terminal',
              command: 'install',
              when: 'Does the same from a terminal.',
            },
          ],
        },
        {
          step: 'Reload the plugin in running sessions',
          command: 'reload-plugins',
          when: 'Type it in Claude Code sessions that are already open.',
        },
      ],
    },
  ],
};

const CUSTOMIZE: GuideSection = {
  id: 'customize',
  title: 'Customize',
  blocks: [
    {
      kind: 'text',
      text: 'You can replace or add skills and output styles. A customization starts from the shipped text, is kept in NULLRADIX and survives updates. The overview hints when the shipped text it was copied from changed.',
    },
    {
      kind: 'steps',
      label: 'Customize steps',
      steps: [
        {
          step: 'Change a skill or an output style',
          when: 'Say what you want to change.',
          options: [
            {
              label: 'Ask Claude',
              command: 'customize-skill',
              when: 'Claude copies the shipped text, edits it with you and stores it.',
            },
            {
              label: 'In the app',
              place: 'Settings, Customizations, New customization',
              when: 'Choose skill or output style and a name. Leave the text empty to copy the shipped file, then edit it.',
            },
          ],
        },
        {
          step: 'Start from a shipped text',
          command: 'customize-copy',
          when: 'Copies the shipped skill as a customization you can edit.',
        },
        {
          step: 'See what is customized',
          command: 'customize-overview',
          when: 'Lists every customization with its state, problems and hints.',
        },
        {
          step: 'Apply the change',
          command: 'install',
          when: 'A change goes live only after the install. Then type `/reload-plugins` in running sessions.',
        },
      ],
    },
  ],
};

const TERMS: GuideSection = {
  id: 'terms',
  title: 'Terms',
  blocks: [
    {
      kind: 'terms',
      terms: [
        {
          term: 'Project',
          meaning: 'Groups boards and questions under a key such as ARC.',
        },
        {
          term: 'Board',
          meaning:
            'The columns of a project: Backlog, In planning, Planned, In progress, Done, Blocked and Not needed. It points to a repository.',
        },
        {
          term: 'Ticket',
          meaning:
            'A unit of work with description, plan, handbook, acceptance criteria, steps, labels and comments. Its key is the project key and a number, such as ARC-7.',
        },
        {
          term: 'Plan',
          meaning:
            'How a ticket is built. A plan run writes it. It ends with an effort of small, medium or large, which picks the profile.',
        },
        {
          term: 'Handbook',
          meaning: 'The rules and the approach that hold for a ticket, taken from spec and plan.',
        },
        {
          term: 'Acceptance',
          meaning: 'How to tell a ticket is done. A ticket cannot be done without it.',
        },
        {
          term: 'Spec',
          meaning:
            'The written result of clarifying, under docs/superpowers/specs. Tickets can name the spec they come from.',
        },
        {
          term: 'Repository and checkout',
          meaning:
            'A board points to a repository. Each machine has its own checkout folder of it.',
        },
        {
          term: 'Worktree',
          meaning:
            'A separate folder and branch where one ticket is built, so the main folder stays untouched.',
        },
        {
          term: 'Run',
          meaning:
            'One Claude call for a ticket or a question: a work, plan, research or merge run.',
        },
        {
          term: 'Dispatcher',
          meaning: 'Starts runs for ready tickets by itself.',
        },
        {
          term: 'WIP',
          meaning: 'The number of tickets worked on at the same time.',
        },
        {
          term: 'Profile',
          meaning:
            'The model, effort, turn limit and time limit a run starts with. Labels, rules and the effort of the plan choose it.',
        },
        {
          term: 'Autopilot',
          meaning: 'A dispatcher mode without review before the merge.',
        },
        {
          term: 'Question',
          meaning:
            'A decision that waits for a person. The tickets it is linked to wait until it is decided.',
        },
        {
          term: 'Note',
          meaning:
            'A finding about something else, kept for later instead of a ticket on suspicion.',
        },
        {
          term: 'Inbox',
          meaning:
            'What waits for you: failed merges, questions, acceptances, blocked tickets and notes.',
        },
        {
          term: 'Account',
          meaning: 'A Claude login with its own Claude folder. Runs are spread over the accounts.',
        },
        {
          term: 'Plugin',
          meaning:
            'The skills, hooks and rules NULLRADIX installs into the Claude folders, so Claude knows the board.',
        },
        {
          term: 'Skill',
          meaning:
            'A set of instructions for Claude, started with a slash command such as `/nullradix:grill`.',
        },
      ],
    },
  ],
};

const FAQ: GuideSection = {
  id: 'faq',
  title: 'FAQ',
  blocks: [
    {
      kind: 'faq',
      items: [
        {
          question: 'Why does the dispatcher not take my ticket?',
          answer:
            'Run `nullradix dispatcher status`. It names the first missing point for each planned ticket. The list under Dispatcher, When a ticket is ready, shows every point.',
        },
        {
          question: 'Do runs stop when I close the window?',
          answer:
            'No. With a tray icon, closing the window hides it. The daemon and its runs go on. Quit from the tray menu to stop the app.',
        },
        {
          question: 'The browser says to open NULLRADIX from the terminal.',
          answer:
            'The browser has no session with the daemon yet. Run `nullradix open` on the machine where the daemon runs. It opens a signed-in window.',
        },
        {
          question: 'Claude does not know the board or the slash commands.',
          answer:
            'Install the plugin with `nullradix install`, set up the project with `nullradix init` in its folder, and type `/reload-plugins` in the open session. Settings, Claude plugin shows the state of each account.',
        },
        {
          question: 'Why does the Docs page show no documents?',
          answer:
            'Documents come from the checkout of the repository of the board on this machine. The board needs a repository, the checkout needs to exist, and the files must sit in docs/superpowers/specs, docs/superpowers/plans, docs/clarification or docs/adr, or be GLOSSARY.md at the root.',
        },
        {
          question: 'Why does a change ask me to confirm?',
          answer:
            'Changes that run commands or write into the Claude folders need a confirmed session. Run `nullradix confirm` in a terminal and open the link it prints, or choose Confirm changes in the tray menu.',
        },
        {
          question: 'How do I back up my data?',
          answer:
            'Run `nullradix backup create`, or look under Settings, Backups. The same page lists the backups and the schedule.',
        },
      ],
    },
  ],
};

export const SECTIONS: readonly GuideSection[] = [
  WORKFLOW,
  DISPATCHER,
  TERMINAL,
  SETUP,
  UPDATE,
  CUSTOMIZE,
  TERMS,
  FAQ,
];
