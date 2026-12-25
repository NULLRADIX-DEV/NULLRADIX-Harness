import { render, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { useState, type KeyboardEvent } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { Combobox, MAX_SHOWN, suggest } from './Combobox';

const LABELS = ['ui', 'api', 'Apple', 'docs', 'rapid'];

function Field({
  initial = '',
  options = LABELS,
  separator,
  readOnly,
  problem,
  onKeyDown,
}: {
  initial?: string;
  options?: readonly string[];
  separator?: string;
  readOnly?: boolean;
  problem?: string;
  onKeyDown?: (event: KeyboardEvent<HTMLElement>) => void;
}) {
  const [value, setValue] = useState(initial);
  return (
    <Combobox
      aria-label="Labels"
      value={value}
      onChange={setValue}
      options={options}
      {...(separator === undefined ? {} : { separator })}
      {...(readOnly === undefined ? {} : { readOnly })}
      {...(problem === undefined ? {} : { problem })}
      {...(onKeyDown === undefined ? {} : { onKeyDown })}
    />
  );
}

function field() {
  return screen.getByRole('combobox', { name: 'Labels' });
}

function shown() {
  return screen.queryAllByRole('option').map((option) => option.textContent);
}

describe('Combobox', () => {
  it('follows the combobox pattern with a hidden list until it opens', async () => {
    render(<Field />);
    const input = field();
    expect(input).toHaveAttribute('aria-autocomplete', 'list');
    expect(input).toHaveAttribute('aria-expanded', 'false');
    expect(input).not.toHaveAttribute('aria-activedescendant');
    const listId = input.getAttribute('aria-controls') ?? '';
    expect(document.getElementById(listId)).toHaveAttribute('role', 'listbox');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();

    await userEvent.click(input);
    await userEvent.keyboard('{ArrowDown}');
    expect(input).toHaveAttribute('aria-expanded', 'true');
    const list = screen.getByRole('listbox', { name: 'Labels' });
    expect(list).toHaveAttribute('id', listId);
    const first = within(list).getAllByRole('option')[0];
    expect(first).toHaveAttribute('aria-selected', 'true');
    expect(input).toHaveAttribute('aria-activedescendant', first?.id);
  });

  it('filters while typing, ignoring case, those starting with the text first', async () => {
    render(<Field />);
    await userEvent.type(field(), 'AP');
    expect(shown()).toEqual(['api', 'Apple', 'rapid']);
    await userEvent.clear(field());
    await userEvent.type(field(), 'docs');
    expect(shown()).toEqual(['docs']);
  });

  it('moves through the list with the arrow keys, wrapping at both ends', async () => {
    render(<Field options={['one', 'two', 'three']} />);
    const input = field();
    await userEvent.click(input);
    await userEvent.keyboard('{ArrowUp}');
    expect(screen.getByRole('option', { selected: true })).toHaveTextContent('three');
    await userEvent.keyboard('{ArrowDown}');
    expect(screen.getByRole('option', { selected: true })).toHaveTextContent('one');
    await userEvent.keyboard('{ArrowDown}{ArrowDown}');
    expect(screen.getByRole('option', { selected: true })).toHaveTextContent('three');
    await userEvent.keyboard('{Alt>}{ArrowUp}{/Alt}');
    expect(input).toHaveAttribute('aria-expanded', 'false');
    await userEvent.keyboard('{Alt>}{ArrowDown}{/Alt}');
    expect(input).toHaveAttribute('aria-expanded', 'true');
    expect(screen.queryByRole('option', { selected: true })).not.toBeInTheDocument();
  });

  it('takes the chosen value on Enter and keeps Enter for the form otherwise', async () => {
    const keys = vi.fn();
    render(
      <Field
        onKeyDown={(event) => {
          keys(event.key);
        }}
      />,
    );
    const input = field();
    await userEvent.type(input, 'doc');
    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(input).toHaveValue('docs');
    expect(input).toHaveAttribute('aria-expanded', 'false');
    expect(keys).not.toHaveBeenCalledWith('Enter');
    await userEvent.keyboard('{Enter}');
    expect(keys).toHaveBeenCalledWith('Enter');
  });

  it('closes on the first Escape and lets the second one through', async () => {
    const outer = vi.fn();
    render(
      <div
        onKeyDown={(event) => {
          outer(event.key);
        }}
      >
        <Field />
      </div>,
    );
    await userEvent.type(field(), 'a');
    await userEvent.keyboard('{Escape}');
    expect(field()).toHaveAttribute('aria-expanded', 'false');
    expect(outer).not.toHaveBeenCalledWith('Escape');
    await userEvent.keyboard('{Escape}');
    expect(outer).toHaveBeenCalledWith('Escape');
    expect(field()).toHaveValue('a');
  });

  it('accepts a value it does not know and marks it as new without covering the form', async () => {
    const outer = vi.fn();
    render(
      <div
        onKeyDown={(event) => {
          outer(event.key);
        }}
      >
        <Field />
      </div>,
    );
    const input = field();
    await userEvent.type(input, 'release-blocker');
    expect(input).toHaveAttribute('aria-expanded', 'false');
    expect(input).toHaveAccessibleDescription('New: release-blocker');
    await userEvent.keyboard('{Escape}');
    expect(outer).toHaveBeenCalledWith('Escape');
    expect(input).toHaveValue('release-blocker');
    await userEvent.clear(input);
    await userEvent.type(input, 'api');
    expect(shown()).toEqual(['api', 'rapid']);
    expect(input).not.toHaveAccessibleDescription();
    expect(screen.queryByText(/^New:/)).not.toBeInTheDocument();
  });

  it('names every entry of a list nobody uses yet, each once', () => {
    render(<Field initial="ui, infra, api, Infra, infra, beta" separator="," />);
    expect(field()).toHaveAccessibleDescription('New: infra, Infra, beta');
  });

  it('marks nothing as new while the known values are still loading or for keys', () => {
    const { rerender } = render(
      <Combobox aria-label="Labels" value="ui" onChange={vi.fn()} options={undefined} />,
    );
    expect(field()).not.toHaveAccessibleDescription();
    rerender(
      <Combobox
        aria-label="Labels"
        value="arc-7"
        onChange={vi.fn()}
        options={['ARC-0001']}
        marksNew={false}
      />,
    );
    expect(field()).not.toHaveAccessibleDescription();
    expect(screen.queryByText(/^New:/)).not.toBeInTheDocument();
  });

  it('keeps a description of its own next to the new entries', () => {
    render(
      <>
        <p id="hint">One word</p>
        <Combobox
          aria-label="Labels"
          aria-describedby="hint"
          value="fresh"
          onChange={vi.fn()}
          options={LABELS}
        />
      </>,
    );
    expect(field()).toHaveAccessibleDescription('One word New: fresh');
  });

  it('shows the hint of an option and finds options by it', async () => {
    const hints = new Map([
      ['ARC-0001', 'Login page'],
      ['ARC-0002', 'Logout'],
    ]);
    render(
      <Combobox
        aria-label="Labels"
        value="page"
        onChange={vi.fn()}
        options={['ARC-0001', 'ARC-0002']}
        hints={hints}
      />,
    );
    await userEvent.click(field());
    expect(shown()).toEqual(['ARC-0001 Login page']);
  });

  it('offers nothing while the caret sits in an earlier entry of a list', async () => {
    const keys = vi.fn();
    render(
      <Field
        initial="ui, ra"
        separator=","
        onKeyDown={(event) => {
          keys(event.key);
        }}
      />,
    );
    const input = field();
    await userEvent.click(input);
    await userEvent.keyboard('{ArrowDown}');
    expect(shown()).toEqual(['rapid']);
    await userEvent.keyboard('{Escape}');
    // the caret moves into the first entry, where a pick would replace the wrong entry
    await userEvent.keyboard('{Home}{ArrowRight}');
    await userEvent.keyboard('{ArrowDown}');
    expect(input).toHaveAttribute('aria-expanded', 'false');
    expect(keys).toHaveBeenCalledWith('ArrowDown');
    await userEvent.keyboard('{End}{ArrowDown}');
    expect(input).toHaveAttribute('aria-expanded', 'true');
  });

  it('keeps what comes before the completed entry as it was typed', async () => {
    render(<Field initial="a,  b ,ra" separator="," />);
    await userEvent.click(field());
    await userEvent.keyboard('{End}{ArrowDown}{Enter}');
    expect(field()).toHaveValue('a,  b , rapid, ');
  });

  it('marks an entry as new only once no known value starts with it', async () => {
    render(<Field />);
    await userEvent.type(field(), 'rap');
    expect(field()).not.toHaveAccessibleDescription();
    await userEvent.type(field(), 'z');
    expect(field()).toHaveAccessibleDescription('New: rapz');
  });

  it('shows at most a capped number of matches', async () => {
    const many = Array.from({ length: MAX_SHOWN + 20 }, (_, at) => `label-${String(at)}`);
    render(<Field options={many} />);
    await userEvent.type(field(), 'label');
    expect(shown()).toHaveLength(MAX_SHOWN);
  });

  it('hands a pick to its taker and keeps the typed text', async () => {
    const taken = vi.fn();
    render(
      <Combobox
        aria-label="Labels"
        value="do"
        onChange={vi.fn()}
        onChoose={taken}
        options={LABELS}
      />,
    );
    await userEvent.click(field());
    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(taken).toHaveBeenCalledWith('docs');
    expect(field()).toHaveValue('do');
  });

  it('keeps the length limit it is given', () => {
    render(<Combobox aria-label="Labels" value="" onChange={vi.fn()} options={[]} maxLength={3} />);
    expect(field()).toHaveAttribute('maxlength', '3');
  });

  it('completes the last entry of a list and leaves out entries already in it', async () => {
    render(<Field initial="ui, " separator="," />);
    const input = field();
    await userEvent.click(input);
    await userEvent.keyboard('{ArrowDown}');
    expect(shown()).toEqual(['api', 'Apple', 'docs', 'rapid']);
    await userEvent.type(input, 'ra');
    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(input).toHaveValue('ui, rapid, ');
    await userEvent.type(input, 'ui');
    expect(shown()).toEqual([]);
    expect(input).toHaveAttribute('aria-expanded', 'false');
  });

  it('picks a value with the mouse and keeps the focus in the field', async () => {
    render(<Field />);
    const input = field();
    await userEvent.type(input, 'p');
    await userEvent.click(screen.getByRole('option', { name: 'Apple' }));
    expect(input).toHaveValue('Apple');
    expect(input).toHaveFocus();
  });

  it('stays closed after a mouse choice inside the label of the field', async () => {
    render(
      <label>
        <span id="labels-name">Labels</span>
        <Combobox aria-labelledby="labels-name" value="p" onChange={vi.fn()} options={LABELS} />
      </label>,
    );
    await userEvent.click(field());
    await userEvent.click(screen.getByRole('option', { name: 'Apple' }));
    expect(field()).toHaveAttribute('aria-expanded', 'false');
  });

  it('offers nothing while read only', async () => {
    const keys = vi.fn();
    render(
      <Field
        readOnly
        initial="ui"
        onKeyDown={(event) => {
          keys(event.key);
        }}
      />,
    );
    await userEvent.click(field());
    await userEvent.keyboard('{ArrowDown}');
    expect(field()).toHaveAttribute('aria-expanded', 'false');
    expect(keys).toHaveBeenCalledWith('ArrowDown');
  });

  it('says why there are no suggestions while the list is open', async () => {
    render(<Field options={[]} problem="Known values could not be loaded." />);
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
    field().focus();
    // the region exists and is empty before its text comes; a reader then announces it
    const region = await screen.findByRole('status');
    expect(region).toBeEmptyDOMElement();
    await userEvent.type(field(), 'x');
    expect(region).toHaveTextContent('Known values could not be loaded.');
    expect(screen.queryByText(/^New:/)).not.toBeInTheDocument();
    await userEvent.keyboard('{Escape}');
    expect(region).toBeEmptyDOMElement();
    await userEvent.tab();
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });
});

describe('Combobox opened on a known value', () => {
  const current = () => screen.getByRole('option', { selected: true });

  it('lists every value with the current one active and keeps it on Enter', async () => {
    const enter = vi.fn();
    render(<Field initial="Apple" onKeyDown={enter} />);
    await userEvent.click(field());
    expect(shown()).toEqual(LABELS);
    expect(current()).toHaveTextContent('Apple');
    expect(field()).toHaveAttribute('aria-activedescendant', current().id);

    await userEvent.keyboard('{Enter}');
    expect(field()).toHaveValue('Apple');
    expect(field()).toHaveAttribute('aria-expanded', 'false');
    expect(enter).not.toHaveBeenCalled();
  });

  it('opens on the arrow keys at the current value and steps from there', async () => {
    render(<Field initial="Apple" />);
    await userEvent.tab();
    await userEvent.keyboard('{ArrowDown}');
    expect(current()).toHaveTextContent('Apple');
    await userEvent.keyboard('{ArrowDown}');
    expect(current()).toHaveTextContent('docs');
    await userEvent.keyboard('{Escape}{ArrowUp}');
    expect(current()).toHaveTextContent('Apple');
    await userEvent.keyboard('{ArrowUp}');
    expect(current()).toHaveTextContent('api');
  });

  it('changes nothing on Escape, even after a step to another value', async () => {
    render(<Field initial="Apple" />);
    await userEvent.click(field());
    await userEvent.keyboard('{ArrowDown}');
    expect(current()).toHaveTextContent('docs');
    await userEvent.keyboard('{Escape}');
    expect(field()).toHaveValue('Apple');
    expect(field()).toHaveAttribute('aria-expanded', 'false');
  });

  it('filters once the text is edited and lists all again on the next opening', async () => {
    render(<Field initial="api" />);
    await userEvent.type(field(), '{Backspace}i');
    expect(field()).toHaveValue('api');
    expect(shown()).toEqual(['api', 'rapid']);
    await userEvent.keyboard('{Escape}');
    await userEvent.click(field());
    expect(shown()).toEqual(LABELS);
    await userEvent.tab();
    await userEvent.tab({ shift: true });
    await userEvent.keyboard('{ArrowDown}');
    expect(shown()).toEqual(LABELS);
  });

  it('keeps the current value among the shown ones of a long list', async () => {
    const many = Array.from({ length: MAX_SHOWN + 5 }, (_, at) => `b-${String(at)}`);
    const last = many[many.length - 1] ?? '';
    render(<Field initial={last} options={many} />);
    await userEvent.click(field());
    expect(shown()).toHaveLength(MAX_SHOWN);
    expect(current()).toHaveTextContent(last);
  });

  it('still completes the entry of a list by what it holds', async () => {
    render(<Field initial="api" separator="," />);
    await userEvent.click(field());
    expect(shown()).toEqual(['api', 'rapid']);
    expect(screen.queryByRole('option', { selected: true })).not.toBeInTheDocument();
  });
});

describe('suggest', () => {
  it('drops repeated options and marks every unknown entry as new', () => {
    expect(suggest(['ui', 'ui', 'api'], '')).toEqual({ matches: ['ui', 'api'], fresh: [] });
    expect(suggest(['ui'], ' UI ')).toEqual({ matches: ['ui'], fresh: [] });
    expect(suggest(['ui'], 'ux')).toEqual({ matches: [], fresh: ['ux'] });
    expect(suggest(['ui', 'api'], 'ui,api', ',')).toEqual({ matches: ['api'], fresh: [] });
    expect(suggest(['ui'], 'ui, ui', ',')).toEqual({ matches: [], fresh: [] });
    expect(suggest(['ui'], 'x, ui, y', ',')).toEqual({ matches: [], fresh: ['x', 'y'] });
  });
});

describe('Combobox groups', () => {
  const GROUPS = [
    { label: 'Claude', options: ['model:opus'] },
    { label: 'Codex', options: ['model:gpt'] },
  ];

  function Grouped() {
    const [value, setValue] = useState('');
    return (
      <Combobox
        aria-label="Labels"
        value={value}
        onChange={setValue}
        // a board label of Codex comes before the keywords
        options={['model:gpt', 'api', 'model:opus', 'web']}
        groups={GROUPS}
      />
    );
  }

  it('lists each group together and moves through them as shown', async () => {
    render(<Grouped />);
    await userEvent.click(field());
    expect(shown()).toEqual(['model:opus', 'model:gpt', 'api', 'web']);
    const codex = screen.getByRole('group', { name: 'Codex' });
    expect(within(codex).getByRole('option')).toHaveTextContent('model:gpt');

    await userEvent.keyboard('{ArrowDown}{ArrowDown}');
    const active = screen.getByRole('option', { selected: true });
    expect(active).toHaveTextContent('model:gpt');
    expect(field()).toHaveAttribute('aria-activedescendant', active.id);
    await userEvent.keyboard('{Enter}');
    expect(field()).toHaveValue('model:gpt');
  });

  it('scrolls the heading into view with the first option of its group', async () => {
    render(<Grouped />);
    await userEvent.click(field());
    const list = screen.getByRole('listbox');
    const codex = screen.getByRole('group', { name: 'Codex' });
    // jsdom lays nothing out: the heading sits at 30, its option at 50
    Object.defineProperty(list, 'clientHeight', { configurable: true, value: 200 });
    Object.defineProperty(codex, 'offsetTop', { configurable: true, value: 30 });
    Object.defineProperty(within(codex).getByRole('option'), 'offsetTop', {
      configurable: true,
      value: 50,
    });
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}');
    Object.defineProperty(list, 'scrollTop', { configurable: true, writable: true, value: 100 });

    await userEvent.keyboard('{ArrowUp}');
    expect(list.scrollTop).toBe(30);
  });

  it('has no heading for a group without a match', async () => {
    render(<Grouped />);
    await userEvent.type(field(), 'opus');
    expect(screen.getByRole('group', { name: 'Claude' })).toBeInTheDocument();
    expect(screen.queryByRole('group', { name: 'Codex' })).not.toBeInTheDocument();
  });
});
