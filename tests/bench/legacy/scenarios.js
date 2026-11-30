import { memory, repeat, sleep, stats, now } from './lib.js';

// Keys spread over the board, used to read different tickets instead of one cached row.
function spread(keys, count) {
  const step = Math.max(1, Math.floor(keys.length / count));
  return Array.from({ length: Math.min(count, keys.length) }, (_, i) => keys[i * step]);
}

async function sized(runs, request) {
  let size = 0;
  const timing = await repeat(runs, async () => {
    const { ms, size: bytes } = await request();
    size = bytes;
    return ms;
  });
  return { ...timing, kb: Math.round(size / 102.4) / 10 };
}

// Start to the first health answer and first board data on a seeded home, a new process per run.
export async function startTimes(app, home, seed, runs) {
  await app.stop();
  const health = [];
  const board = [];
  for (let i = 0; i < runs + 1; i += 1) {
    health.push(await app.start(home));
    await app.ticketList(seed.main);
    board.push(now() - app.spawnedAt);
    await app.stop();
  }
  return { health: stats(health.slice(1)), board: stats(board.slice(1)) };
}

// Memory of the server after it has been idle for a while.
export async function idleMemory(app, waitMs = 5000) {
  await sleep(waitMs);
  return memory([app.pid]);
}

// The HTTP side of the board scenarios on a running server with a seeded home.
export async function httpScenarios(app, seed, runs, log) {
  const out = {};
  const board = seed.main;
  const keys = seed.tickets.map((ticket) => ticket.key);
  const detailKeys = spread(keys, 30);
  const planned = seed.tickets.find((ticket) => ticket.status === 'planned').key;

  out.boards = await sized(runs, () => app.listBoards());
  out.ticketList = await sized(runs, () => app.ticketList(board));
  const cards = app.cardList && (await app.cardList(board).catch(() => undefined));
  if (cards) out.cardList = await sized(runs, () => app.cardList(board));
  out.boardSwitch = await sized(runs, () => app.ticketList(seed.side));
  let at = 0;
  out.ticketDetail = await sized(runs, () =>
    app.ticketDetail(detailKeys[at++ % detailKeys.length]),
  );
  at = 0;
  out.ticketRuns = await sized(runs, () => app.ticketRuns(detailKeys[at++ % detailKeys.length]));
  out.recentRuns = await sized(runs, () => app.recentRuns());
  log('  reads done');

  let counter = 0;
  out.ticketCreate = await sized(runs, () =>
    app.create(board, `Bench create ${String(now())} ${String(counter++)}`),
  );
  const detail = (await app.ticketDetail(planned)).json;
  let version = detail.ticket?.version ?? detail.rev;
  let toggle = false;
  out.ticketMove = await repeat(runs, async () => {
    toggle = !toggle;
    const moved = await app.moveTicket(planned, version, toggle ? 'in-progress' : 'planned');
    version = moved.version;
    return moved.ms;
  });
  out.ticketSave = await repeat(runs, async () => {
    const saved = await app.saveTicket(planned, version, {
      description: `Edited while measuring, round ${String(counter++)}.`,
    });
    version = saved.version;
    return saved.ms;
  });
  log('  writes done');
  return out;
}

// Reads of the big run: its log and its transcript.
export async function bigRun(app, seed, runs) {
  return app.measureBigRun(seed.big, runs);
}

// Memory after reading a lot: board, many tickets, run lists and the big run.
export async function loadedMemory(app, seed) {
  await app.ticketList(seed.main);
  for (const ticket of seed.tickets.slice(0, 150)) {
    await app.ticketDetail(ticket.key);
    await app.ticketRuns(ticket.key);
  }
  await app.measureBigRun(seed.big, 1);
  await sleep(2000);
  return memory([app.pid]);
}
