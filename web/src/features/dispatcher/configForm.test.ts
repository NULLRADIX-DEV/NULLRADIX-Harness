import { describe, expect, it } from 'vitest';
import { defaultConfig } from '../../test/dispatcherFixture';
import {
  addCheckStep,
  addLadderStep,
  addProfile,
  addRule,
  addSetupStep,
  changeProfile,
  checkForm,
  effortLevels,
  effortOptions,
  folderProblem,
  moveCheckStep,
  moveLadderStep,
  moveProfile,
  moveRule,
  moveSetupStep,
  removeProfile,
  toConfig,
  toForm,
  withAgent,
  type DispatcherForm,
} from './configForm';

function form(change: (form: DispatcherForm) => DispatcherForm = (same) => same): DispatcherForm {
  return change(toForm(defaultConfig()));
}

function at<T>(items: readonly T[], index: number): T {
  const item = items[index];
  if (item === undefined) throw new Error(`no item at ${String(index)}`);
  return item;
}

describe('toForm and toConfig', () => {
  it('give back the configuration they were made from', () => {
    const config = defaultConfig();
    const next = toConfig(toForm(config), config);
    expect({ ...next, rules: [] }).toEqual({ ...config, rules: [] });
    expect(next.rules).toEqual(
      config.rules.map((rule) => ({
        ...rule,
        when: { labels: null, priorities: null, filesMin: null, planMinChars: null, ...rule.when },
      })),
    );
    expect(toConfig(toForm(next), next)).toEqual(next);
  });

  it('keep what the form does not edit', () => {
    const config = defaultConfig();
    config.prompts.work = 'own prompt';
    config.claude.extraArgs = ['--x'];
    config.staleMinutes = 999;
    const next = toConfig({ ...toForm(config), wip: '4' }, config);
    expect(next.prompts.work).toBe('own prompt');
    expect(next.claude.extraArgs).toEqual(['--x']);
    expect(next.staleMinutes).toBe(999);
    expect(next.wip).toBe(4);
  });

  it('carry thinking and the level profiles through the form and a rename', () => {
    const config = defaultConfig();
    config.profiles[0] = { ...at(config.profiles, 0), thinking: 'off' };
    const f = toForm(config);
    expect(at(f.profiles, 0).thinking).toBe('off');
    expect(at(f.profiles, 1).thinking).toBe('default');
    const next = toConfig(f, config);
    expect(at(next.profiles, 0).thinking).toBe('off');
    expect(at(next.profiles, 1).thinking).toBe('default');
    expect(next.levels).toEqual({ light: 'small', medium: 'medium', strong: 'large' });
    expect(at(addProfile(f, config).profiles, 3).thinking).toBe('default');
    const renamed = changeProfile(f, at(f.profiles, 2).key, { name: 'huge' });
    expect(toConfig(renamed, config).levels?.strong).toBe('huge');
    const removed = removeProfile(f, at(f.profiles, 0).key);
    expect(toConfig(removed, config).levels).toEqual({
      light: null,
      medium: 'medium',
      strong: 'large',
    });
  });

  it('carry the agent and the fallback of a profile through the form', () => {
    const config = defaultConfig();
    const first = at(config.profiles, 0);
    config.profiles[0] = {
      ...first,
      agent: 'codex',
      model: null,
      effort: null,
      fallback: 'medium',
    };
    const f = toForm(config);
    expect(at(f.profiles, 0)).toMatchObject({ agent: 'codex', fallback: 'medium' });
    const next = toConfig(f, config);
    expect(at(next.profiles, 0)).toMatchObject({ agent: 'codex', fallback: 'medium' });
    expect(at(next.profiles, 1)).toMatchObject({ agent: 'claude', fallback: null });
    expect(next.codex).toEqual(config.codex);
    // a rename of the fallback target is followed, a removal clears it
    const renamed = changeProfile(f, at(f.profiles, 1).key, { name: 'mid' });
    expect(at(renamed.profiles, 0).fallback).toBe('mid');
    expect(at(removeProfile(f, at(f.profiles, 1).key).profiles, 0).fallback).toBe('');
  });

  it('read a window and lists from text', () => {
    const config = defaultConfig();
    const edited: DispatcherForm = {
      ...toForm(config),
      from: ' 18:00 ',
      to: '07:00',
      optInLabel: '  ',
      allowedTools: ' Read \n\n Edit ',
      rules: [
        {
          key: 0,
          id: null,
          labels: ' docs , typo ',
          priorities: '',
          filesMin: '3',
          planMinChars: '',
          profile: 'small',
          accounts: ['max'],
        },
      ],
    };
    const next = toConfig(edited, config);
    expect(next.window).toEqual({ from: '18:00', to: '07:00' });
    expect(next.optInLabel).toBeNull();
    expect(next.claude.allowedTools).toEqual(['Read', 'Edit']);
    expect(next.rules).toEqual([
      {
        when: { labels: ['docs', 'typo'], priorities: null, filesMin: 3, planMinChars: null },
        profile: 'small',
        accounts: ['max'],
      },
    ]);
  });
});

describe('checkForm', () => {
  it('accepts the default configuration', () => {
    expect(checkForm(form())).toEqual({});
  });

  it('names every wrong number by the path the daemon uses', () => {
    const errors = checkForm(
      form((f) => ({
        ...f,
        wip: '-1',
        maxAttempts: '0',
        pauseMinutesOnLimit: 'x',
        accountLimitPercent: '49',
        accountReserveFiveHour: '51',
        accountReserveWeek: '',
        accountResetGraceMinutes: '301',
        researchWip: '6',
        researchMaxPerDay: '0',
        planningWip: '0',
        autopilotMaxMergeSessions: '6',
      })),
    );
    expect(Object.keys(errors).sort()).toEqual(
      [
        'wip',
        'maxAttempts',
        'pauseMinutesOnLimit',
        'accountLimitPercent',
        'accountReserveFiveHour',
        'accountReserveWeek',
        'accountResetGraceMinutes',
        'research.wip',
        'research.maxPerDay',
        'planning.wip',
        'autopilot.maxMergeSessions',
      ].sort(),
    );
    expect(errors['accountLimitPercent']).toBe('Enter a whole number from 50 to 100.');
    expect(errors['wip']).toBe('Enter a whole number from 0.');
  });

  it('wants both window times or none', () => {
    expect(checkForm(form((f) => ({ ...f, from: '08:00' })))['window']).toBeDefined();
    expect(
      checkForm(form((f) => ({ ...f, from: '08:00', to: '18:00' })))['window'],
    ).toBeUndefined();
  });

  it('checks profiles, rules, ladder and the default profile', () => {
    const errors = checkForm(
      form((f) => ({
        ...f,
        defaultProfile: '',
        profiles: [
          { ...at(f.profiles, 0), name: ' ' },
          { ...at(f.profiles, 1), name: 'large', maxTurns: '0' },
          { ...at(f.profiles, 2), timeoutMinutes: 'x' },
        ],
        rules: [
          { ...at(f.rules, 0), labels: '', profile: '' },
          { ...at(f.rules, 1), filesMin: 'x' },
        ],
        ladder: [{ key: 0, profile: '' }],
      })),
    );
    expect(Object.keys(errors).sort()).toEqual(
      [
        'defaultProfile',
        'profiles[0].name',
        'profiles[1].maxTurns',
        'profiles[2].name',
        'profiles[2].timeoutMinutes',
        'rules[0].when',
        'rules[0].profile',
        'rules[1].when.filesMin',
        'ladder[0]',
      ].sort(),
    );
  });
});

describe('profile edits', () => {
  it('follow a rename through every reference', () => {
    const f = form((current) => ({
      ...current,
      researchProfile: 'large',
      planningProfile: 'large',
    }));
    const next = changeProfile(f, at(f.profiles, 2).key, { name: ' huge ' });
    expect(at(next.profiles, 2).name).toBe(' huge ');
    expect(next.rules.map((rule) => rule.profile)).toEqual(['small', 'huge', 'huge', 'huge']);
    expect(next.ladder.map((step) => step.profile)).toEqual(['small', 'medium', 'huge']);
    expect(next.researchProfile).toBe('huge');
    expect(next.planningProfile).toBe('huge');
    expect(next.defaultProfile).toBe('medium');
  });

  it('follow a rename that is typed through an empty name', () => {
    let f = form();
    const key = at(f.profiles, 2).key;
    for (const name of ['', 'h', 'hu', 'huge']) f = changeProfile(f, key, { name });
    expect(at(f.profiles, 2).ref).toBe('huge');
    expect(f.rules.map((rule) => rule.profile)).toEqual(['small', 'huge', 'huge', 'huge']);
    expect(f.ladder.map((step) => step.profile)).toEqual(['small', 'medium', 'huge']);
  });

  it('leave references alone when other fields change', () => {
    const f = form();
    const next = changeProfile(f, at(f.profiles, 1).key, { maxTurns: '99' });
    expect(at(next.profiles, 1).maxTurns).toBe('99');
    expect(next.ladder).toEqual(f.ladder);
    expect(next.defaultProfile).toBe('medium');
  });

  it('clear references and leave the ladder when a profile is removed', () => {
    const f = form();
    const next = removeProfile(f, at(f.profiles, 1).key);
    expect(next.profiles.map((profile) => profile.name)).toEqual(['small', 'large']);
    expect(next.defaultProfile).toBe('');
    expect(next.ladder.map((step) => step.profile)).toEqual(['small', 'large']);
    expect(removeProfile(f, 99)).toBe(f);
  });

  it('add a profile with the Claude defaults and a fresh key', () => {
    const next = addProfile(form(), defaultConfig());
    expect(at(next.profiles, 3)).toMatchObject({
      name: '',
      id: null,
      model: 'sonnet',
      effort: '',
      maxTurns: '80',
      timeoutMinutes: '60',
      accounts: [],
    });
    const own = defaultConfig();
    own.claude = { ...own.claude, model: 'opus', effort: 'max' };
    expect(at(addProfile(form(), own).profiles, 3)).toMatchObject({ model: 'opus', effort: 'max' });
    expect(new Set(next.profiles.map((profile) => profile.key)).size).toBe(4);
  });

  it('move profiles, ladder steps and rules within bounds', () => {
    const f = form();
    expect(moveProfile(f, 0, 1).profiles.map((profile) => profile.name)).toEqual([
      'medium',
      'small',
      'large',
    ]);
    expect(moveProfile(f, 0, -1).profiles).toEqual(f.profiles);
    expect(moveProfile(f, 2, 3).profiles).toEqual(f.profiles);
    expect(moveLadderStep(f, 2, 0).ladder.map((step) => step.profile)).toEqual([
      'large',
      'small',
      'medium',
    ]);
    expect(at(moveRule(f, 1, 0).rules, 0).profile).toBe('large');
  });
});

describe('adding steps and rules', () => {
  it('offers a profile that is not on the ladder yet', () => {
    const f = form((current) => ({ ...current, ladder: current.ladder.slice(0, 1) }));
    expect(addLadderStep(f).ladder.map((step) => step.profile)).toEqual(['small', 'medium']);
    expect(at(addLadderStep(form()).ladder, 3).profile).toBe('');
  });

  it('starts a rule on the default profile', () => {
    const next = addRule(form());
    expect(next.rules).toHaveLength(5);
    expect(at(next.rules, 4)).toMatchObject({ profile: 'medium', labels: '', accounts: [] });
  });
});

describe('row ids', () => {
  const ids = (): DispatcherForm => {
    const config = defaultConfig();
    config.profiles.forEach(
      (profile, at) => (profile.id = `00000000-0000-7000-8000-00000000001${String(at)}`),
    );
    config.rules.forEach(
      (rule, at) => (rule.id = `00000000-0000-7000-8000-00000000002${String(at)}`),
    );
    return toForm(config);
  };

  it('travel through the form, a rename and a reorder', () => {
    const f = moveRule(
      moveProfile(changeProfile(ids(), at(ids().profiles, 0).key, { name: 'tiny' }), 0, 2),
      0,
      3,
    );
    const next = toConfig(f, defaultConfig());
    expect(next.profiles.map((profile) => [profile.name, profile.id])).toEqual([
      ['medium', '00000000-0000-7000-8000-000000000011'],
      ['large', '00000000-0000-7000-8000-000000000012'],
      ['tiny', '00000000-0000-7000-8000-000000000010'],
    ]);
    expect(next.rules.map((rule) => rule.id)).toEqual([
      '00000000-0000-7000-8000-000000000021',
      '00000000-0000-7000-8000-000000000022',
      '00000000-0000-7000-8000-000000000023',
      '00000000-0000-7000-8000-000000000020',
    ]);
  });

  it('are left out for new rows', () => {
    const f = addRule(addProfile(form(), defaultConfig()));
    const next = toConfig(f, defaultConfig());
    expect('id' in at(next.profiles, 3)).toBe(false);
    expect('id' in at(next.rules, 4)).toBe(false);
  });
});

describe('worktree setup steps', () => {
  const steps = [
    { cwd: '.', run: 'npm ci' },
    { cwd: 'web', run: 'npm run build' },
  ];

  it('are edited as rows and sent in order', () => {
    const config = { ...defaultConfig(), worktreeSetup: steps, worktreeSetupTimeoutMinutes: 20 };
    const f = toForm(config);
    expect(f.worktreeSetup.map((row) => row.run)).toEqual(['npm ci', 'npm run build']);
    expect(f.worktreeSetupTimeoutMinutes).toBe('20');
    const moved = moveSetupStep(f, 1, 0);
    expect(toConfig(moved, config).worktreeSetup).toEqual([steps[1], steps[0]]);
    expect(moveSetupStep(f, 0, -1).worktreeSetup).toEqual(f.worktreeSetup);
    expect(moveSetupStep(f, 1, 2).worktreeSetup).toEqual(f.worktreeSetup);
  });

  it('start in the worktree root and trim what is typed', () => {
    const added = addSetupStep(form());
    expect(at(added.worktreeSetup, 0)).toEqual({ key: 0, cwd: '', run: '' });
    expect(at(addSetupStep(added).worktreeSetup, 1).key).toBe(1);
    const typed = {
      ...added,
      worktreeSetup: [{ key: 0, cwd: '  ', run: '  pnpm i  ' }],
    };
    expect(toConfig(typed, defaultConfig()).worktreeSetup).toEqual([{ cwd: '.', run: 'pnpm i' }]);
  });

  it('are checked for a command, a folder inside the worktree and a timeout', () => {
    const f = {
      ...addSetupStep(addSetupStep(form())),
      worktreeSetupTimeoutMinutes: '0',
    };
    const wrong = {
      ...f,
      worktreeSetup: [
        { key: 0, cwd: '..', run: '' },
        { key: 1, cwd: 'C:\\x', run: 'ok' },
      ],
    };
    expect(checkForm(wrong)).toEqual({
      worktreeSetupTimeoutMinutes: 'Enter a whole number from 1.',
      'worktreeSetup[0].run': 'Enter a command.',
      'worktreeSetup[0].cwd': 'The folder must not leave the worktree.',
      'worktreeSetup[1].cwd': 'Use a folder inside the worktree.',
    });
    expect(folderProblem('web/app')).toBeNull();
    expect(folderProblem('/abs')).not.toBeNull();
    expect(folderProblem('a\\..\\b')).not.toBeNull();
  });
});

describe('project checks', () => {
  const steps = [
    { cwd: '.', run: 'cargo build', required: true, timeoutMinutes: 20 },
    { cwd: 'web', run: 'npm run lint', required: false, timeoutMinutes: 5 },
  ];

  it('are edited as rows and sent in order with their kind and limit', () => {
    const config = { ...defaultConfig(), checks: steps };
    const f = toForm(config);
    expect(f.checks.map((row) => [row.run, row.required, row.timeoutMinutes])).toEqual([
      ['cargo build', true, '20'],
      ['npm run lint', false, '5'],
    ]);
    expect(toConfig(f, config).checks).toEqual(steps);
    expect(toConfig(moveCheckStep(f, 1, 0), config).checks).toEqual([steps[1], steps[0]]);
    expect(moveCheckStep(f, 0, -1).checks).toEqual(f.checks);
  });

  it('start required in the worktree root and trim what is typed', () => {
    const added = addCheckStep(form());
    expect(at(added.checks, 0)).toEqual({
      key: 0,
      cwd: '',
      run: '',
      required: true,
      timeoutMinutes: '15',
    });
    expect(at(addCheckStep(added).checks, 1).key).toBe(1);
    const typed = {
      ...added,
      checks: [{ key: 0, cwd: ' ', run: '  cargo test  ', required: false, timeoutMinutes: '3' }],
    };
    expect(toConfig(typed, defaultConfig()).checks).toEqual([
      { cwd: '.', run: 'cargo test', required: false, timeoutMinutes: 3 },
    ]);
  });

  it('are checked for a command, a folder inside the worktree and a limit up to four hours', () => {
    const wrong = {
      ...form(),
      checks: [
        { key: 0, cwd: '..', run: '', required: true, timeoutMinutes: '0' },
        { key: 1, cwd: '.', run: 'ok', required: false, timeoutMinutes: '241' },
        { key: 2, cwd: 'web', run: 'ok', required: true, timeoutMinutes: '240' },
      ],
    };
    expect(checkForm(wrong)).toEqual({
      'checks[0].run': 'Enter a command.',
      'checks[0].cwd': 'The folder must not leave the worktree.',
      'checks[0].timeoutMinutes': 'Enter a whole number from 1 to 240.',
      'checks[1].timeoutMinutes': 'Enter a whole number from 1 to 240.',
    });
  });
});

describe('the agent of a profile', () => {
  it('gives a Codex model the levels it lists and every other model all of them', () => {
    const all = ['low', 'medium', 'high', 'xhigh', 'max'];
    const catalog = [{ slug: 'gpt-a', name: 'A', efforts: ['ultra', 'high', 'low'] }];
    expect(effortLevels('codex', 'gpt-a', catalog)).toEqual(['low', 'high']);
    expect(effortLevels('codex', ' gpt-a ', catalog)).toEqual(['low', 'high']);
    for (const model of ['default', '', 'gpt-b']) {
      expect(effortLevels('codex', model, catalog)).toEqual(all);
    }
    // a Claude name is never looked up in the Codex list
    expect(effortLevels('claude', 'gpt-a', catalog)).toEqual(all);
    // a model that names no level is not one without levels
    expect(effortLevels('codex', 'gpt-c', [{ slug: 'gpt-c', name: 'C', efforts: [] }])).toEqual(
      all,
    );
  });

  it('says that max runs as xhigh unless the Codex model of the run lists it', () => {
    const catalog = [
      { slug: 'gpt-max', name: 'Max', efforts: ['high', 'max'] },
      { slug: 'gpt-low', name: 'Low', efforts: ['low'] },
      { slug: 'gpt-bare', name: 'Bare', efforts: [] },
    ];
    const max = (agent: 'claude' | 'codex', model: string) =>
      effortOptions(agent, model, catalog, 'max').find((option) => option.value === 'max')?.label;
    for (const model of ['default', '', 'gpt-typed', 'gpt-bare']) {
      expect(max('codex', model)).toBe('max (runs as xhigh)');
    }
    expect(max('codex', 'gpt-max')).toBe('max');
    expect(max('codex', 'gpt-low')).toBe('max (not supported by the model, runs as xhigh)');
    expect(max('claude', 'default')).toBe('max');
    expect(effortOptions('codex', 'default', undefined, 'max').map((o) => o.label)).toEqual([
      'Default',
      'low',
      'medium',
      'high',
      'xhigh',
      'max',
    ]);
  });

  it('names the level a Codex run inherits in the Default option', () => {
    const catalog = [{ slug: 'gpt-low', name: 'Low', efforts: ['low'] }];
    const inherited = (agent: 'claude' | 'codex', model: string, level: string) =>
      effortOptions(agent, model, catalog, '', level)[0]?.label;
    expect(inherited('codex', 'gpt-low', 'low')).toBe('Default (low)');
    expect(inherited('codex', 'gpt-low', 'high')).toBe(
      'Default (high, not supported by the model)',
    );
    expect(inherited('codex', 'gpt-low', 'max')).toBe(
      'Default (max, not supported by the model, runs as xhigh)',
    );
    expect(inherited('codex', 'default', 'max')).toBe('Default (max, runs as xhigh)');
    expect(inherited('codex', 'default', '')).toBe('Default');
    // only a Codex run takes the effort of the Codex settings
    expect(inherited('claude', 'default', 'max')).toBe('Default');
    expect(effortOptions('codex', 'default', undefined, '', 'max')[0]?.label).toBe('Default (max)');
  });

  it('drops the model and the accounts the new agent cannot use and keeps a known level', () => {
    const kinds = new Map([
      ['max', 'claude'],
      ['gpt', 'codex'],
    ]);
    const fields = { model: 'opus', effort: 'max', accounts: ['max', 'gpt', 'gone'] };
    expect(withAgent(fields, 'codex', kinds)).toEqual({
      model: '',
      effort: 'max',
      accounts: ['gpt'],
    });
    expect(withAgent({ ...fields, effort: 'ultra' }, 'codex', kinds).effort).toBe('');
    expect(withAgent(fields, 'claude', kinds)).toEqual({
      model: '',
      effort: 'max',
      accounts: ['max'],
    });
  });
});
