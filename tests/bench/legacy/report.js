// Prints the result of run.js as Markdown tables, legacy next to main: `report.js result.json`.
import { readFileSync } from 'node:fs';

const [file] = process.argv.slice(2);
if (file === undefined) {
  console.error('usage: node tests/bench/legacy/report.js result.json');
  process.exit(1);
}
const result = JSON.parse(readFileSync(file, 'utf8'));
const { legacy, main } = result.apps;

const cell = (stat, unit = '') =>
  stat?.median === undefined
    ? '-'
    : `${String(stat.median)}${unit} (${String(stat.min)}-${String(stat.max)})`;
const ratio = (a, b) => (a?.median && b?.median ? `${(b.median / a.median).toFixed(2)}x` : '-');
const plain = (value, unit = '') =>
  value === undefined || value === null ? '-' : `${String(Math.round(value * 10) / 10)}${unit}`;
const plainRatio = (a, b) => (a && b ? `${(b / a).toFixed(2)}x` : '-');

function table(title, rows) {
  const lines = [
    `### ${title}`,
    '',
    '| Measurement | Legacy | Main | Main / legacy |',
    '| --- | --- | --- | --- |',
  ];
  for (const [name, a, b, unit, kind] of rows) {
    if (kind === 'plain')
      lines.push(`| ${name} | ${plain(a, unit)} | ${plain(b, unit)} | ${plainRatio(a, b)} |`);
    else lines.push(`| ${name} | ${cell(a, unit)} | ${cell(b, unit)} | ${ratio(a, b)} |`);
  }
  return lines.join('\n');
}

const out = [];
out.push(
  `Measured ${result.date} on ${result.machine.cpu.trim()}, ${String(result.machine.memGb)} GB, Windows ${result.machine.os}; main ${result.commits.main}, legacy ${result.commits.legacy}.`,
);
out.push(
  `Medians with min-max in brackets; ${String(result.options.reps)} repetitions for starts and browser runs, ${String(result.options.samples)} requests per HTTP scenario.`,
);
out.push('');
out.push(
  table('Daemon start on an empty home', [
    ['start to first health answer', legacy.startEmpty, main.startEmpty, ' ms'],
  ]),
);
out.push('');
out.push(
  table('Memory of an idle daemon on an empty home', [
    ['resident (MB)', legacy.idleEmpty?.rssMb, main.idleEmpty?.rssMb, '', 'plain'],
  ]),
);

for (const size of Object.keys(legacy).filter((key) => /^\d+$/.test(key))) {
  const a = legacy[size];
  const b = main[size];
  out.push('');
  out.push(`## ${size} tickets, 3 runs each`);
  out.push('');
  out.push(
    table('Start on the seeded home', [
      ['daemon start to first health answer', a.startSeeded.health, b.startSeeded.health, ' ms'],
      ['daemon start to the board data', a.startSeeded.board, b.startSeeded.board, ' ms'],
    ]),
  );
  out.push('');
  out.push(
    table('HTTP API', [
      ['board list', a.boards, b.boards, ' ms'],
      [
        `ticket list of the board (${String(a.ticketList.kb)} KB / ${String(b.ticketList.kb)} KB)`,
        a.ticketList,
        b.ticketList,
        ' ms',
      ],
      [
        `card list of the board (${String(b.cardList?.kb ?? '-')} KB)`,
        undefined,
        b.cardList,
        ' ms',
      ],
      ['board switch (small board)', a.boardSwitch, b.boardSwitch, ' ms'],
      ['ticket detail', a.ticketDetail, b.ticketDetail, ' ms'],
      ['runs of a ticket', a.ticketRuns, b.ticketRuns, ' ms'],
      ['recent runs / logs list', a.recentRuns, b.recentRuns, ' ms'],
      ['ticket create', a.ticketCreate, b.ticketCreate, ' ms'],
      ['ticket move', a.ticketMove, b.ticketMove, ' ms'],
      ['ticket save', a.ticketSave, b.ticketSave, ' ms'],
    ]),
  );
  out.push('');
  out.push(
    table(
      `Runs and logs (big run of ${String(a.bigRun.lines)} / ${String(b.bigRun.lines)} lines returned)`,
      [
        ['log, first page (1000 lines)', a.bigRun.logFirstPage, b.bigRun.logFirstPage, ' ms'],
        [
          `log, all of it as the web reads it (${String(a.bigRun.kb)} KB / ${String(b.bigRun.kb)} KB)`,
          a.bigRun.logFull,
          b.bigRun.logFull,
          ' ms',
        ],
        ['log as events, all of it', a.bigRun.logEvents, b.bigRun.logEvents, ' ms'],
        [
          'transcript, first page (1000 lines)',
          a.bigRun.transcriptFirstPage,
          b.bigRun.transcriptFirstPage,
          ' ms',
        ],
        [
          `transcript, all of it (${String(a.bigRun.transcriptKb)} KB / ${String(b.bigRun.transcriptKb)} KB)`,
          a.bigRun.transcriptFull,
          b.bigRun.transcriptFull,
          ' ms',
        ],
      ],
    ),
  );
  out.push('');
  out.push(
    table('Daemon memory', [
      ['resident, idle after start (MB)', a.idleSeeded.rssMb, b.idleSeeded.rssMb, '', 'plain'],
      [
        'resident, after reading the board, 150 tickets and the big run (MB)',
        a.loadedMemory.rssMb,
        b.loadedMemory.rssMb,
        '',
        'plain',
      ],
    ]),
  );
  if (a.ui && b.ui) {
    const [ac, bc] = [a.ui.coldLoad, b.ui.coldLoad];
    out.push('');
    out.push(
      table('Web UI in headless Chromium, cold cache', [
        ['first card in the DOM (ms from navigation)', ac.firstCard, bc.firstCard, ' ms'],
        ['all cards, DOM stable (ms)', ac.allCards, bc.allCards, ' ms'],
        ['start overlay gone, UI usable (ms)', ac.overlayGone, bc.overlayGone, ' ms'],
        ['React commits', ac.commits, bc.commits, ''],
        ['DOM nodes', ac.domNodes, bc.domNodes, ''],
        ['requests', ac.requests, bc.requests, ''],
        ['transferred (KB)', ac.transferKb, bc.transferKb, ' KB'],
        ['script time (ms)', ac.scriptMs, bc.scriptMs, ' ms'],
        ['layout time (ms)', ac.layoutMs, bc.layoutMs, ' ms'],
        ['style recalculation (ms)', ac.styleMs, bc.styleMs, ' ms'],
        ['JS heap (MB)', ac.heapMb, bc.heapMb, ' MB'],
        ['browser processes, resident (MB)', ac.browserRssMb, bc.browserRssMb, ' MB'],
      ]),
    );
    out.push('');
    out.push(
      table('Web UI interactions', [
        [
          'open a ticket (click to detail visible)',
          a.ui.interactions.openTicket,
          b.ui.interactions.openTicket,
          ' ms',
        ],
        [
          'change status in the panel (to card in new column)',
          a.ui.interactions.moveTicket,
          b.ui.interactions.moveTicket,
          ' ms',
        ],
        [
          'switch to the small board',
          a.ui.interactions.switchToSide,
          b.ui.interactions.switchToSide,
          ' ms',
        ],
        [
          'switch back to the big board',
          a.ui.interactions.switchBack,
          b.ui.interactions.switchBack,
          ' ms',
        ],
      ]),
    );
    out.push('');
    out.push(
      `Blank browser baseline: legacy ${plain(a.ui.blankBrowser.rssMb)} MB, main ${plain(b.ui.blankBrowser.rssMb)} MB (${String(a.ui.blankBrowser.processes)} processes).`,
    );
  }
}

console.log(out.join('\n'));
