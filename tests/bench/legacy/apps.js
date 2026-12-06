import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { freePort, killTree, now, repeat, sleep, spawnQuiet } from './lib.js';
import { BIG_LOG_LINES } from './seed.js';

const START_TIMEOUT_MS = 60_000;
const POLL_MS = 2;
// Lines per log or transcript request: the web's OUTPUT_PAGE and the daemon's MAX_LOG_LINES.
const WEB_PAGE_LINES = 50_000;

// Variables of a developer's shell that change what a server does.
const SCRUBBED = [
  'NULLRADIX_PORT',
  'NULLRADIX_BIND',
  'NULLRADIX_LOG',
  'NULLRADIX_WEB_DIR',
  'NULLRADIX_DEBUG',
  'NULLRADIX_TICKET',
  'NULLRADIX_RUN',
  'NULLRADIX_SESSION',
  'HARNESS_HOME',
  'HARNESS_PORT',
  'HARNESS_SESSION',
  'HARNESS_TICKET',
  'CLAUDE_CODE_ENTRYPOINT',
  'CLAUDE_ENV_FILE',
  'ANTHROPIC_API_KEY',
];

// Keeps a process away from the real Claude config and profile of the person running it.
export const sandbox = (home) => ({
  CLAUDE_CONFIG_DIR: join(home, 'cc'),
  HOME: join(home, 'profile'),
  USERPROFILE: join(home, 'profile'),
});

class App {
  sandbox = sandbox;
  child = undefined;
  spawnedAt = 0;
  baseUrl = '';
  home = '';

  // Starts the server on `home`; returns the time from spawn to the first health answer.
  async start(home, { webDir = true } = {}) {
    this.home = home;
    mkdirSync(join(home, 'cc'), { recursive: true });
    mkdirSync(join(home, 'profile'), { recursive: true });
    const env = { ...process.env };
    for (const name of SCRUBBED) Reflect.deleteProperty(env, name);
    const port = await this.reservePort();
    const begin = now();
    this.spawnedAt = begin;
    this.child = spawnQuiet(this.binary, this.serveArgs(port, webDir), {
      env: { ...env, ...sandbox(home), ...this.env(home, port) },
    });
    const deadline = begin + START_TIMEOUT_MS;
    for (;;) {
      if (this.child.exitCode !== null)
        throw new Error(`${this.name} stopped at startup: ${this.child.tail.text}`);
      if (now() > deadline)
        throw new Error(`${this.name} did not answer in time: ${this.child.tail.text}`);
      const address = await this.address(home, port);
      if (address !== undefined && (await this.healthy(address))) {
        const took = now() - begin;
        this.baseUrl = `http://${address}`;
        await this.afterStart(home);
        return took;
      }
      await sleep(POLL_MS);
    }
  }

  async stop() {
    if (this.child === undefined) return;
    await killTree(this.child);
    this.child = undefined;
    // a killed server leaves its discovery file behind
    for (const file of this.leftovers(this.home)) rmSync(file, { force: true });
  }

  async healthy(address) {
    try {
      const response = await fetch(`http://${address}${this.healthPath}`, {
        signal: AbortSignal.timeout(2000),
      });
      await response.arrayBuffer();
      return response.status === 200;
    } catch {
      return false;
    }
  }

  // One request with the whole body read; returns the time, size and parsed body.
  async call(method, path, body) {
    const begin = now();
    const send = () =>
      fetch(`${this.baseUrl}${path}`, {
        method,
        headers: this.headers(body !== undefined || method !== 'GET'),
        body: method === 'GET' ? undefined : JSON.stringify(body ?? {}),
        signal: AbortSignal.timeout(120_000),
      });
    // a connection the server closed while idle fails once; the request itself never ran
    const response = await send().catch((error) => {
      if (error.cause?.code !== 'ECONNRESET') throw error;
      return send();
    });
    const bytes = new Uint8Array(await response.arrayBuffer());
    const ms = now() - begin;
    const text = new TextDecoder().decode(bytes);
    if (response.status >= 400)
      throw new Error(`${method} ${path} gave ${String(response.status)}: ${text.slice(0, 300)}`);
    const contentType = response.headers.get('content-type') ?? '';
    return {
      ms,
      size: bytes.length,
      json: contentType.includes('json') && text !== '' ? JSON.parse(text) : text,
    };
  }

  async get(path) {
    return this.call('GET', path);
  }
}

export class Main extends App {
  name = 'main';
  healthPath = '/api/v1/health';
  token = '';

  constructor(root) {
    super();
    this.root = resolve(root);
    this.binary = join(this.root, 'target', 'release', 'nullradix.exe');
    this.webDist = join(this.root, 'web', 'dist');
  }

  reservePort() {
    return Promise.resolve(0);
  }

  serveArgs(port, webDir) {
    return ['serve', '--port', String(port), ...(webDir ? ['--web-dir', this.webDist] : [])];
  }

  env(home) {
    return {
      NULLRADIX_HOME: home,
      NULLRADIX_PROFILE: 'dev',
      NULLRADIX_PERSON: 'bench',
      NULLRADIX_NO_DEFAULT_THEME_CATALOG: 'true',
      CLAUDE_CONFIG_DIR: join(home, 'cc'),
    };
  }

  async address(home) {
    try {
      const found = JSON.parse(readFileSync(join(home, 'data', 'daemon.json'), 'utf8'));
      return found.pid === this.child.pid ? found.address : undefined;
    } catch {
      return undefined;
    }
  }

  async afterStart(home) {
    this.token = readFileSync(join(home, 'config', 'cli-token'), 'utf8').trim();
  }

  leftovers(home) {
    return [join(home, 'data', 'daemon.json')];
  }

  headers(withBody) {
    return {
      Authorization: `Bearer ${this.token}`,
      ...(withBody ? { 'content-type': 'application/json' } : {}),
    };
  }

  get pid() {
    return this.child?.pid;
  }

  get dbFile() {
    return join(this.home, 'data', 'nullradix.db');
  }

  // The path that signs a browser in (it works once) and the board page to open.
  async uiEntry() {
    const { json } = await this.call('POST', '/api/v1/auth/handoffs', {});
    return { signIn: json.path, path: '/board' };
  }

  async createProject(key, name) {
    return (await this.call('POST', '/api/v1/projects', { key, name })).json.id;
  }

  async createBoard(project, name) {
    const { json } = await this.call('POST', `/api/v1/projects/${project}/boards`, { name });
    return { id: json.id, project };
  }

  async createTicket(board, ticket) {
    const body = {
      title: ticket.title,
      description: ticket.description,
      acceptance: ticket.acceptance,
      status: ticket.status,
      priority: ticket.priority,
      labels: ticket.labels,
      needsPlanning: false,
      steps: ticket.steps,
      ...(ticket.dependsOn ? { dependsOn: [ticket.dependsOn] } : {}),
    };
    const { json } = await this.call(
      'POST',
      `/api/v1/projects/${board.project}/boards/${board.id}/tickets`,
      body,
    );
    return { key: json.key, version: json.version };
  }

  async writePlan(ticket, plan, handbook) {
    await this.call('PATCH', `/api/v1/tickets/${ticket.key}`, {
      plan,
      handbook,
      version: ticket.version,
    });
  }

  async comment(ticket, body) {
    await this.call('POST', `/api/v1/tickets/${ticket.key}/comments`, { body });
  }

  async listBoards() {
    return this.get('/api/v1/boards');
  }

  async ticketList(board) {
    return this.get(`/api/v1/tickets?boardId=${board.id}`);
  }

  // What the board loads; a build before the card list answers 404.
  async cardList(board) {
    return this.get(`/api/v1/cards?boardId=${board.id}`);
  }

  async ticketDetail(key) {
    return this.get(`/api/v1/tickets/${key}`);
  }

  async ticketRuns(key) {
    return this.get(`/api/v1/runs?ticketKey=${key}`);
  }

  async recentRuns() {
    return this.get('/api/v1/runs?limit=50');
  }

  async moveTicket(key, version, status) {
    const { json, ms } = await this.call('POST', `/api/v1/tickets/${key}/move`, {
      status,
      version,
    });
    return { ms, version: json.version };
  }

  async saveTicket(key, version, change) {
    const { json, ms } = await this.call('PATCH', `/api/v1/tickets/${key}`, { ...change, version });
    return { ms, version: json.ticket.version };
  }

  async create(board, title) {
    const body = {
      title,
      description: 'Created while measuring.',
      acceptance: 'It exists.',
      priority: 'normal',
      labels: ['bench'],
    };
    return this.call('POST', `/api/v1/projects/${board.project}/boards/${board.id}/tickets`, body);
  }

  uiStatus(status) {
    return status;
  }

  async uiSwitchBoard(page, name) {
    await page.locator('.db-board-picker select').selectOption({ label: name });
  }

  async uiAfterSwitch() {
    await Promise.resolve();
  }

  // Log and transcript of one big run: first page, whole thing as the web reads it, and sizes.
  async measureBigRun(big, runs) {
    // follows `more` like the web and throws when the pages miss lines of the seeded run
    const readAll = async (path, raw) => {
      const query = raw ? '&raw=true' : '';
      let after = 0;
      let total = 0;
      let bytes = 0;
      let lines = 0;
      for (;;) {
        const { ms, size, json } = await this.get(
          `${path}?after=${String(after)}&limit=${String(WEB_PAGE_LINES)}${query}`,
        );
        total += ms;
        bytes += size;
        lines += json.lines.length;
        if (!json.more) break;
        after = json.lastSeq;
      }
      if (lines !== BIG_LOG_LINES)
        throw new Error(
          `${path}?limit=${String(WEB_PAGE_LINES)}${query} gave ${String(lines)} lines, the seed wrote ${String(BIG_LOG_LINES)}`,
        );
      return { total, bytes, lines };
    };
    const kb = (bytes) => Math.round(bytes / 102.4) / 10;
    const log = `/api/v1/runs/${big.id}/log`;
    const transcript = `/api/v1/runs/${big.id}/transcript`;
    const out = { lines: 0, kb: 0 };
    out.logFirstPage = await repeat(
      runs,
      async () => (await this.get(`${log}?after=0&limit=1000&raw=true`)).ms,
    );
    out.logFull = await repeat(runs, async () => {
      const found = await readAll(log, true);
      out.lines = found.lines;
      out.kb = kb(found.bytes);
      return found.total;
    });
    out.logEvents = await repeat(runs, async () => {
      const found = await readAll(log, false);
      out.eventsKb = kb(found.bytes);
      return found.total;
    });
    out.transcriptFirstPage = await repeat(
      runs,
      async () => (await this.get(`${transcript}?after=0&limit=1000`)).ms,
    );
    out.transcriptFull = await repeat(runs, async () => {
      const found = await readAll(transcript, false);
      out.transcriptKb = kb(found.bytes);
      return found.total;
    });
    return out;
  }
}

export class Legacy extends App {
  name = 'legacy';
  healthPath = '/api/health';
  pidValue = undefined;

  constructor(root) {
    super();
    this.root = resolve(root);
    this.binary = join(this.root, 'target', 'release', 'nullradix.exe');
    this.webDist = join(this.root, 'packages', 'web', 'dist');
  }

  async reservePort() {
    return freePort();
  }

  serveArgs(port, webDir) {
    return ['serve', '--port', String(port), ...(webDir ? ['--web-dir', this.webDist] : [])];
  }

  env(home, port) {
    return {
      NULLRADIX_HOME: home,
      NULLRADIX_PORT: String(port),
      CLAUDE_CONFIG_DIR: join(home, 'cc'),
    };
  }

  address(home, port) {
    return `127.0.0.1:${String(port)}`;
  }

  async afterStart() {
    this.pidValue = (await this.get('/api/health')).json.pid;
  }

  leftovers(home) {
    return [join(home, 'server.json')];
  }

  headers(withBody) {
    return withBody ? { 'content-type': 'application/json', 'x-harness': '1' } : {};
  }

  get pid() {
    return this.pidValue;
  }

  get dbFile() {
    return join(this.home, 'board.db');
  }

  // The board database is set up once per home; the legacy server starts without one.
  async configureBoard() {
    if (existsSync(join(this.home, 'board.yaml'))) return;
    await this.call('PUT', '/api/board-config', {
      provider: 'sqlite',
      dbFile: 'board.db',
      userId: '11111111-1111-1111-1111-111111111111',
      userName: 'Bench',
    });
  }

  // The browser only opens a board of a registered project: a git folder joined to the main board.
  async uiEntry(seed) {
    const repo = join(this.home, 'project');
    const git = (args) =>
      execFileSync('git', args, { cwd: repo, windowsHide: true, encoding: 'utf8' }).trim();
    if (!existsSync(repo)) {
      mkdirSync(repo, { recursive: true });
      git(['init', '-q']);
      git([
        '-c',
        'user.name=t',
        '-c',
        'user.email=t@t',
        'commit',
        '--allow-empty',
        '-q',
        '-m',
        'init',
      ]);
      mkdirSync(join(this.home, 'profile'), { recursive: true });
      execFileSync(this.binary, ['--json', 'init'], {
        cwd: repo,
        windowsHide: true,
        env: { ...process.env, ...this.sandbox(this.home), NULLRADIX_HOME: this.home },
      });
    }
    const real = git(['rev-parse', '--show-toplevel']);
    const { json } = await this.call('POST', '/api/projects', { path: real });
    await this.call('PATCH', `/api/db/boards/${seed.main.id}`, { repoPath: real });
    await this.call('POST', `/api/db/boards/${seed.main.id}/activate`, {});
    return { path: `/p/${json.id}/board` };
  }

  async createProject(key, name) {
    await this.configureBoard();
    await this.call('POST', '/api/db/projects', { key, name });
    return key;
  }

  async createBoard(project, name) {
    const { json } = await this.call('POST', '/api/db/boards', { project, name });
    return { id: json.id, project };
  }

  async createTicket(board, ticket) {
    const body = {
      title: ticket.title,
      description: ticket.description,
      acceptance: ticket.acceptance,
      status: ticket.status.replaceAll('-', '_'),
      priority: ticket.priority,
      labels: ticket.labels,
      needsPlanning: false,
      ...(ticket.dependsOn ? { dependsOn: [ticket.dependsOn] } : {}),
    };
    const { json } = await this.call('POST', `/api/db/boards/${board.id}/tickets`, body);
    let rev = json.rev;
    for (const text of ticket.steps) {
      rev = (await this.call('POST', `/api/db/tickets/${json.id}/steps`, { text })).json.rev;
    }
    return { key: json.id, version: rev };
  }

  async writePlan(ticket, plan, handbook) {
    const { json } = await this.call('GET', `/api/db/tickets/${ticket.key}`);
    await this.call('PATCH', `/api/db/tickets/${ticket.key}`, { rev: json.rev, plan, handbook });
  }

  async comment(ticket, body) {
    await this.call('POST', `/api/db/tickets/${ticket.key}/comments`, { body });
  }

  async listBoards() {
    return this.get('/api/db/boards');
  }

  async ticketList(board) {
    return this.get(`/api/db/boards/${board.id}/view`);
  }

  async ticketDetail(key) {
    return this.get(`/api/db/tickets/${key}`);
  }

  async ticketRuns(key) {
    return this.get(`/api/dispatch/runs?ticket=${key}`);
  }

  async recentRuns() {
    return this.get('/api/dispatch/logs');
  }

  async moveTicket(key, version, status) {
    const { json, ms } = await this.call('POST', `/api/db/tickets/${key}/move`, {
      status: status.replaceAll('-', '_'),
      rev: version,
    });
    return { ms, version: json.rev };
  }

  async saveTicket(key, version, change) {
    const { json, ms } = await this.call('PATCH', `/api/db/tickets/${key}`, {
      ...change,
      rev: version,
    });
    return { ms, version: json.rev };
  }

  async create(board, title) {
    const body = {
      title,
      description: 'Created while measuring.',
      acceptance: 'It exists.',
      priority: 'normal',
      labels: ['bench'],
    };
    return this.call('POST', `/api/db/boards/${board.id}/tickets`, body);
  }

  // Log and transcript of one big run; the log view returns only the end of the file.
  async measureBigRun(big, runs) {
    const out = { lines: 0, kb: 0 };
    out.logFirstPage = await repeat(runs, async () => {
      const { ms, json } = await this.get(`/api/dispatch/runs/${big.name}`);
      out.lines = json.body.split('\n').length;
      return ms;
    });
    out.logFull = await repeat(runs, async () => {
      const { ms, size } = await this.get(`/api/dispatch/logs/${big.name}`);
      out.kb = Math.round(size / 102.4) / 10;
      return ms;
    });
    out.transcriptFirstPage = await repeat(
      runs,
      async () =>
        (await this.get(`/api/dispatch/runs/${big.name}/transcript?after=0&limit=500`)).ms,
    );
    out.transcriptFull = await repeat(runs, async () => {
      let after = '0';
      let total = 0;
      let bytes = 0;
      let entries = 0;
      for (;;) {
        const { ms, size, json } = await this.get(
          `/api/dispatch/runs/${big.name}/transcript?after=${after}&limit=500`,
        );
        total += ms;
        bytes += size;
        entries += json.entries.length;
        if (json.entries.length === 0 || json.cursor === after) break;
        after = json.cursor;
      }
      out.transcriptKb = Math.round(bytes / 102.4) / 10;
      out.transcriptEntries = entries;
      return total;
    });
    return out;
  }

  uiStatus(status) {
    return status.replaceAll('-', '_');
  }

  // The switcher is a popup with a list of boards.
  async uiSwitchBoard(page, name) {
    await page.locator('button.board-picker-trigger:not([tabindex="-1"])').click();
    await page.locator('button.bp-board', { hasText: name }).click();
  }

  async uiAfterSwitch(page) {
    await page.locator('.board-picker-pop').waitFor({ state: 'detached' });
  }
}
