import { render, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { useState, type ReactNode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Select, inSelectList, type SelectItem, type SelectProps } from './Select';

const FRUIT: SelectItem[] = [
  { value: 'apple', label: 'Apple' },
  { value: 'apricot', label: 'Apricot' },
  { value: 'banana', label: 'Banana' },
  { value: 'blueberry', label: 'Blueberry', disabled: true },
  { value: 'cherry', label: 'Cherry' },
];

function Field({
  initial = 'banana',
  options = FRUIT,
  onChange,
  ...rest
}: {
  initial?: string;
  options?: readonly SelectItem[];
  onChange?: (value: string) => void;
} & Partial<SelectProps>) {
  const [value, setValue] = useState(initial);
  return (
    <Select
      aria-label="Fruit"
      {...rest}
      value={value}
      options={options}
      onChange={(next) => {
        setValue(next);
        onChange?.(next);
      }}
    />
  );
}

function trigger() {
  return screen.getByRole('combobox', { name: 'Fruit' });
}

function labels() {
  return screen.getAllByRole('option').map((option) => option.textContent);
}

function activeLabel() {
  const id = trigger().getAttribute('aria-activedescendant');
  return id === null ? null : document.getElementById(id)?.textContent;
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe('Select', () => {
  it('follows the select-only combobox pattern and shows the chosen label', () => {
    render(<Field />);
    const box = trigger();
    expect(box).toHaveTextContent('Banana');
    expect(box).toHaveAttribute('aria-expanded', 'false');
    expect(box).toHaveAttribute('aria-haspopup', 'listbox');
    expect(box).not.toHaveAttribute('aria-activedescendant');
    expect(box.getAttribute('aria-controls')).toMatch(/-list$/);
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
  });

  it('shows the placeholder while no option matches', () => {
    render(<Field initial="none" placeholder="Pick one" />);
    expect(trigger()).toHaveTextContent('Pick one');
  });

  it('opens on a click, marks the chosen option and puts the list over the page', async () => {
    render(<Field />);
    await userEvent.click(trigger());
    const list = screen.getByRole('listbox', { name: 'Fruit' });
    expect(trigger()).toHaveAttribute('aria-expanded', 'true');
    expect(trigger().getAttribute('aria-controls')).toBe(list.id);
    expect(list.parentElement).toBe(document.body);
    expect(list).toHaveClass('select-list');
    const chosen = within(list).getByRole('option', { name: 'Banana' });
    expect(chosen).toHaveAttribute('aria-selected', 'true');
    expect(chosen).toHaveClass('select-option', 'is-selected', 'is-active');
    expect(chosen.querySelector('.select-check')).not.toBeNull();
    expect(within(list).getByRole('option', { name: 'Apple' })).toHaveAttribute(
      'aria-selected',
      'false',
    );
    expect(trigger()).toHaveAttribute('aria-activedescendant', chosen.id);
  });

  it('chooses an option with the mouse, closes and gives the focus back', async () => {
    const onChange = vi.fn();
    render(<Field onChange={onChange} />);
    await userEvent.click(trigger());
    await userEvent.click(screen.getByRole('option', { name: 'Cherry' }));
    expect(onChange).toHaveBeenCalledExactlyOnceWith('cherry');
    expect(trigger()).toHaveTextContent('Cherry');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(trigger()).toHaveFocus();
  });

  it('does not report a choice that is the value already', async () => {
    const onChange = vi.fn();
    render(<Field onChange={onChange} />);
    await userEvent.click(trigger());
    await userEvent.click(screen.getByRole('option', { name: 'Banana' }));
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
  });

  it('closes on a second click on the control and on a click outside', async () => {
    render(
      <>
        <Field />
        <button type="button">Elsewhere</button>
      </>,
    );
    await userEvent.click(trigger());
    await userEvent.click(trigger());
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    await userEvent.click(trigger());
    await userEvent.click(screen.getByRole('button', { name: 'Elsewhere' }));
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(trigger()).toHaveAttribute('aria-expanded', 'false');
  });

  it('moves the active option with the arrow keys, stopping at the ends', async () => {
    render(<Field initial="apple" />);
    trigger().focus();
    await userEvent.keyboard('{ArrowDown}');
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    expect(activeLabel()).toBe('Apple');
    await userEvent.keyboard('{ArrowUp}');
    expect(activeLabel()).toBe('Apple');
    await userEvent.keyboard('{ArrowDown}');
    expect(activeLabel()).toBe('Apricot');
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}{ArrowDown}');
    expect(activeLabel()).toBe('Cherry');
  });

  it('jumps with Home, End, PageUp and PageDown', async () => {
    const many = Array.from({ length: 25 }, (_, at) => ({
      value: `v${String(at)}`,
      label: `Item ${String(at)}`,
    }));
    render(<Field initial="v12" options={many} />);
    trigger().focus();
    await userEvent.keyboard('{ArrowDown}');
    expect(activeLabel()).toBe('Item 12');
    await userEvent.keyboard('{PageDown}');
    expect(activeLabel()).toBe('Item 22');
    await userEvent.keyboard('{PageDown}');
    expect(activeLabel()).toBe('Item 24');
    await userEvent.keyboard('{PageUp}');
    expect(activeLabel()).toBe('Item 14');
    await userEvent.keyboard('{Home}');
    expect(activeLabel()).toBe('Item 0');
    await userEvent.keyboard('{End}');
    expect(activeLabel()).toBe('Item 24');
  });

  it('opens on Home and End with the first and the last option active', async () => {
    render(<Field />);
    trigger().focus();
    await userEvent.keyboard('{End}');
    expect(activeLabel()).toBe('Cherry');
    await userEvent.keyboard('{Escape}');
    await userEvent.keyboard('{Home}');
    expect(activeLabel()).toBe('Apple');
  });

  it('chooses the active option with Enter and with Space', async () => {
    const onChange = vi.fn();
    render(<Field onChange={onChange} />);
    trigger().focus();
    await userEvent.keyboard('{ArrowDown}{ArrowDown}');
    expect(activeLabel()).toBe('Cherry');
    await userEvent.keyboard('{Enter}');
    expect(onChange).toHaveBeenLastCalledWith('cherry');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(trigger()).toHaveFocus();
    await userEvent.keyboard(' ');
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    await userEvent.keyboard('{ArrowUp}');
    await userEvent.keyboard(' ');
    expect(onChange).toHaveBeenLastCalledWith('banana');
    expect(trigger()).toHaveTextContent('Banana');
  });

  it('opens on Enter and Space without clicking twice', async () => {
    render(<Field />);
    trigger().focus();
    await userEvent.keyboard('{Enter}');
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    await userEvent.keyboard('{Escape}');
    await userEvent.keyboard(' ');
    expect(screen.getByRole('listbox')).toBeInTheDocument();
  });

  it('closes on Escape, keeps the value and the focus, and keeps the key from a dialog around it', async () => {
    const onChange = vi.fn();
    const outer = vi.fn();
    render(
      <div
        onKeyDown={(event) => {
          if (event.key === 'Escape') outer();
        }}
      >
        <Field onChange={onChange} />
      </div>,
    );
    trigger().focus();
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{Escape}');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
    expect(trigger()).toHaveFocus();
    expect(trigger()).toHaveTextContent('Banana');
    expect(outer).not.toHaveBeenCalled();
    await userEvent.keyboard('{Escape}');
    expect(outer).toHaveBeenCalledOnce();
  });

  it('closes on Tab without choosing and lets the focus move on', async () => {
    const onChange = vi.fn();
    render(
      <>
        <Field onChange={onChange} />
        <button type="button">Next</button>
      </>,
    );
    trigger().focus();
    await userEvent.keyboard('{ArrowDown}{ArrowDown}');
    await userEvent.tab();
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Next' })).toHaveFocus();
  });

  it('opens on Alt+ArrowDown and chooses on Alt+ArrowUp', async () => {
    const onChange = vi.fn();
    render(<Field onChange={onChange} />);
    trigger().focus();
    await userEvent.keyboard('{Alt>}{ArrowDown}{/Alt}');
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    expect(activeLabel()).toBe('Banana');
    await userEvent.keyboard('{ArrowDown}');
    await userEvent.keyboard('{Alt>}{ArrowUp}{/Alt}');
    expect(onChange).toHaveBeenCalledExactlyOnceWith('cherry');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
  });

  it('skips disabled options and ignores a click on one', async () => {
    const onChange = vi.fn();
    render(<Field onChange={onChange} />);
    await userEvent.click(trigger());
    const blocked = screen.getByRole('option', { name: 'Blueberry' });
    expect(blocked).toHaveAttribute('aria-disabled', 'true');
    expect(blocked).toHaveClass('is-disabled');
    await userEvent.keyboard('{ArrowDown}');
    expect(activeLabel()).toBe('Cherry');
    await userEvent.keyboard('{ArrowUp}');
    expect(activeLabel()).toBe('Banana');
    await userEvent.click(blocked);
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    await userEvent.hover(blocked);
    expect(activeLabel()).toBe('Banana');
  });

  it('makes the option under the mouse the active one', async () => {
    render(<Field />);
    await userEvent.click(trigger());
    await userEvent.hover(screen.getByRole('option', { name: 'Apricot' }));
    expect(activeLabel()).toBe('Apricot');
    await userEvent.keyboard('{ArrowDown}');
    expect(activeLabel()).toBe('Banana');
  });

  it('shows option groups with names for a reader', async () => {
    render(
      <Field
        initial="b"
        options={[
          { label: 'Red', options: [{ value: 'a', label: 'Apple' }] },
          { label: 'Yellow', options: [{ value: 'b', label: 'Banana' }] },
          { value: 'c', label: 'Loose' },
        ]}
      />,
    );
    await userEvent.click(trigger());
    const red = screen.getByRole('group', { name: 'Red' });
    expect(
      within(red)
        .getAllByRole('option')
        .map((option) => option.textContent),
    ).toEqual(['Apple']);
    expect(
      within(screen.getByRole('group', { name: 'Yellow' })).getByRole('option'),
    ).toHaveAttribute('aria-selected', 'true');
    expect(labels()).toEqual(['Apple', 'Banana', 'Loose']);
    await userEvent.keyboard('{ArrowUp}{ArrowUp}');
    expect(activeLabel()).toBe('Apple');
  });

  it('finds an option by the first letters typed', async () => {
    render(<Field initial="cherry" />);
    trigger().focus();
    await userEvent.keyboard('a');
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    expect(activeLabel()).toBe('Apple');
    await userEvent.keyboard('a');
    expect(activeLabel()).toBe('Apricot');
    await userEvent.keyboard('a');
    expect(activeLabel()).toBe('Apple');
    await userEvent.keyboard('{Escape}');
    await userEvent.keyboard('bl');
    expect(activeLabel()).toBe('Banana');
  });

  it('matches several letters typed together and forgets them after a pause', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const time = userEvent.setup({ advanceTimers: (ms) => vi.advanceTimersByTime(ms) });
    render(<Field initial="cherry" />);
    trigger().focus();
    await time.keyboard('apr');
    expect(activeLabel()).toBe('Apricot');
    vi.advanceTimersByTime(600);
    await time.keyboard('b');
    expect(activeLabel()).toBe('Banana');
    vi.advanceTimersByTime(600);
    await time.keyboard('x');
    expect(activeLabel()).toBe('Banana');
  });

  it('never lands on a disabled option while typing', async () => {
    render(<Field initial="apple" />);
    trigger().focus();
    await userEvent.keyboard('blu');
    expect(activeLabel()).toBe('Banana');
  });

  it('keeps the control closed and out of the way while disabled', async () => {
    render(<Field disabled />);
    expect(trigger()).toBeDisabled();
    await userEvent.click(trigger());
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
  });

  it('stays focusable but does not open while locked', async () => {
    const onChange = vi.fn();
    render(<Field locked onChange={onChange} />);
    expect(trigger()).toHaveAttribute('aria-disabled', 'true');
    expect(trigger()).toBeEnabled();
    await userEvent.click(trigger());
    expect(trigger()).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}c');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
  });

  it('closes a list that is open when the control gets locked', async () => {
    const view = render(<Field />);
    await userEvent.click(trigger());
    view.rerender(<Field locked />);
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
  });

  it('is named by the label around it, by a label for it and by aria-labelledby', () => {
    render(
      <>
        <label>
          <span>Around</span>
          <Select value="a" onChange={() => undefined} options={[{ value: 'a', label: 'One' }]} />
        </label>
        <label htmlFor="by-for">Beside</label>
        <Select
          id="by-for"
          value="a"
          onChange={() => undefined}
          options={[{ value: 'a', label: 'One' }]}
        />
        <span id="by-id">Named</span>
        <Select
          aria-labelledby="by-id"
          value="a"
          onChange={() => undefined}
          options={[{ value: 'a', label: 'One' }]}
        />
      </>,
    );
    expect(screen.getByRole('combobox', { name: 'Around' })).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Beside' })).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Named' })).toBeInTheDocument();
  });

  it('opens when its label is clicked', async () => {
    render(
      <label>
        <span>Around</span>
        <Select value="a" onChange={() => undefined} options={[{ value: 'a', label: 'One' }]} />
      </label>,
    );
    await userEvent.click(screen.getByText('Around'));
    expect(screen.getByRole('listbox')).toBeInTheDocument();
  });

  it('passes a description, an invalid mark and a title on', () => {
    render(<Field aria-describedby="why" aria-invalid title="Pick a fruit" />);
    expect(trigger()).toHaveAttribute('aria-describedby', 'why');
    expect(trigger()).toHaveAttribute('aria-invalid', 'true');
    expect(trigger()).toHaveAttribute('title', 'Pick a fruit');
  });

  it('puts its class on the outer box so a call site can size it', () => {
    const view = render(<Field className="wide" />);
    expect(view.container.firstElementChild).toHaveClass('select', 'wide');
    expect(trigger()).toHaveClass('select-trigger');
  });

  it('sends its value with a form under its name', async () => {
    function Form() {
      const [seen, setSeen] = useState('');
      return (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            setSeen(new FormData(event.currentTarget).get('fruit') as string);
          }}
        >
          <Field name="fruit" />
          <button type="submit">Send</button>
          <output>{seen}</output>
        </form>
      );
    }
    render(<Form />);
    await userEvent.click(screen.getByRole('button', { name: 'Send' }));
    expect(screen.getByRole('status')).toHaveTextContent('banana');
    await userEvent.click(trigger());
    await userEvent.click(screen.getByRole('option', { name: 'Cherry' }));
    await userEvent.click(screen.getByRole('button', { name: 'Send' }));
    expect(screen.getByRole('status')).toHaveTextContent('cherry');
  });

  it('sends nothing for a disabled control', () => {
    render(
      <form aria-label="Form">
        <Field name="fruit" disabled />
      </form>,
    );
    expect(new FormData(screen.getByRole('form')).has('fruit')).toBe(false);
  });

  it('does not submit a form around it when it is used', async () => {
    const submit = vi.fn();
    render(
      <form onSubmit={submit}>
        <Field />
      </form>,
    );
    trigger().focus();
    await userEvent.keyboard('{Enter}{Enter}');
    await userEvent.click(trigger());
    await userEvent.click(screen.getByRole('option', { name: 'Cherry' }));
    expect(submit).not.toHaveBeenCalled();
  });

  it('opens upward when there is no room below and keeps the list inside the window', async () => {
    vi.spyOn(window, 'innerHeight', 'get').mockReturnValue(600);
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(220);
    render(<Field />);
    vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(new DOMRect(40, 540, 180, 38));
    await userEvent.click(trigger());
    const list = screen.getByRole('listbox');
    expect(list.style.bottom).toBe('64px');
    expect(list.style.top).toBe('');
    expect(list.style.left).toBe('40px');
    expect(list.style.minWidth).toBe('180px');
    expect(list.style.maxHeight).toBe('280px');
  });

  it('opens downward with a gap when there is room, and caps the height of a long list', async () => {
    vi.spyOn(window, 'innerHeight', 'get').mockReturnValue(900);
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(900);
    render(<Field />);
    vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 100, 200, 38));
    await userEvent.click(trigger());
    const list = screen.getByRole('listbox');
    expect(list.style.top).toBe('142px');
    expect(list.style.bottom).toBe('');
    expect(list.style.maxHeight).toBe('280px');
  });

  it('opens upward only when that gives more room than below', async () => {
    vi.spyOn(window, 'innerHeight', 'get').mockReturnValue(300);
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(400);
    render(<Field />);
    vi.spyOn(trigger(), 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 20, 200, 38));
    await userEvent.click(trigger());
    const list = screen.getByRole('listbox');
    expect(list.style.top).toBe('62px');
    expect(list.style.maxHeight).toBe('230px');
  });

  it('places the list again when the window is resized or scrolled', async () => {
    vi.spyOn(window, 'innerHeight', 'get').mockReturnValue(600);
    render(<Field />);
    const spy = vi
      .spyOn(trigger(), 'getBoundingClientRect')
      .mockReturnValue(new DOMRect(10, 100, 200, 38));
    await userEvent.click(trigger());
    expect(screen.getByRole('listbox').style.top).toBe('142px');
    spy.mockReturnValue(new DOMRect(10, 160, 200, 38));
    window.dispatchEvent(new Event('resize'));
    await vi.waitFor(() => {
      expect(screen.getByRole('listbox').style.top).toBe('202px');
    });
    spy.mockReturnValue(new DOMRect(10, 180, 200, 38));
    document.body.dispatchEvent(new Event('scroll'));
    await vi.waitFor(() => {
      expect(screen.getByRole('listbox').style.top).toBe('222px');
    });
  });

  it('scrolls the active option into view in a long list', async () => {
    const many = Array.from({ length: 30 }, (_, at) => ({
      value: `v${String(at)}`,
      label: `Item ${String(at)}`,
    }));
    const box = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect');
    box.mockImplementation(function (this: HTMLElement) {
      if (this.getAttribute('role') === 'listbox') return new DOMRect(0, 100, 200, 100);
      const at = /-(\d+)$/.exec(this.id)?.[1];
      const shift = document.querySelector('[role="listbox"]')?.scrollTop ?? 0;
      return at === undefined
        ? new DOMRect()
        : new DOMRect(0, 100 + Number(at) * 25 - shift, 200, 25);
    });
    render(<Field initial="v0" options={many} />);
    trigger().focus();
    await userEvent.keyboard('{ArrowDown}');
    const list = screen.getByRole('listbox');
    expect(list.scrollTop).toBe(0);
    await userEvent.keyboard('{End}');
    expect(activeLabel()).toBe('Item 29');
    expect(list.scrollTop).toBe(29 * 25 + 25 - 100);
    await userEvent.keyboard('{Home}');
    expect(list.scrollTop).toBe(0);
  });

  it('works inside a dialog that traps the focus', async () => {
    function Dialog({ children }: { children: ReactNode }) {
      return (
        <div role="dialog" aria-modal="true" aria-label="Edit">
          {children}
        </div>
      );
    }
    render(
      <Dialog>
        <Field />
        <button type="button">Save</button>
      </Dialog>,
    );
    await userEvent.click(trigger());
    await userEvent.click(screen.getByRole('option', { name: 'Apple' }));
    expect(trigger()).toHaveTextContent('Apple');
    expect(trigger()).toHaveFocus();
    await userEvent.tab();
    expect(screen.getByRole('button', { name: 'Save' })).toHaveFocus();
  });

  it('recognises events from inside an open list', async () => {
    render(<Field />);
    await userEvent.click(trigger());
    const seen: boolean[] = [];
    const listen = (event: Event) => {
      seen.push(inSelectList(event));
    };
    document.addEventListener('pointerdown', listen, true);
    await userEvent.click(screen.getByRole('option', { name: 'Banana' }));
    document.removeEventListener('pointerdown', listen, true);
    expect(seen).toEqual([true]);
    await userEvent.click(trigger());
    document.addEventListener('pointerdown', listen, true);
    await userEvent.click(document.body);
    document.removeEventListener('pointerdown', listen, true);
    expect(seen).toEqual([true, false]);
  });
});
