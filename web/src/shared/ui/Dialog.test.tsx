import { render, screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { useState, type ReactNode } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { Dialog } from './Dialog';

function open(children: ReactNode) {
  render(
    <Dialog labelledBy="outer" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
      <h2 id="outer">Outer</h2>
      {children}
    </Dialog>,
  );
  return screen.getByRole('dialog', { name: 'Outer' });
}

function Locks() {
  const [locked, setLocked] = useState(false);
  return (
    <button
      type="button"
      disabled={locked}
      onClick={() => {
        setLocked(true);
      }}
    >
      Lock
    </button>
  );
}

function Vanishes() {
  const [shown, setShown] = useState(true);
  return shown ? (
    <input
      aria-label="Field"
      onChange={() => {
        setShown(false);
      }}
    />
  ) : null;
}

describe('Dialog focus', () => {
  it('starts the tab order inside when the dialog itself holds the focus', async () => {
    const dialog = open(
      <>
        <button type="button">First</button>
        <button type="button">Last</button>
      </>,
    );
    dialog.focus();
    await userEvent.tab();
    expect(screen.getByRole('button', { name: 'First' })).toHaveFocus();
    dialog.focus();
    await userEvent.tab({ shift: true });
    expect(screen.getByRole('button', { name: 'Last' })).toHaveFocus();
  });

  it('keeps the focus on the dialog when nothing inside can take it', async () => {
    const dialog = open(
      <button type="button" disabled>
        Off
      </button>,
    );
    dialog.focus();
    await userEvent.tab();
    expect(dialog).toHaveFocus();
  });

  it('leaves the tab of a dialog opened from it to that dialog', async () => {
    open(
      <Dialog labelledBy="inner" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
        <h2 id="inner">Inner</h2>
        <button type="button">Inner one</button>
        <button type="button">Inner two</button>
        <button type="button">Inner three</button>
      </Dialog>,
    );
    screen.getByRole('button', { name: 'Inner one' }).focus();
    await userEvent.tab();
    expect(screen.getByRole('button', { name: 'Inner two' })).toHaveFocus();
  });

  it('takes the focus back when the focused button goes disabled', async () => {
    const dialog = open(<Locks />);
    await userEvent.click(screen.getByRole('button', { name: 'Lock' }));
    await waitFor(() => {
      expect(dialog).toHaveFocus();
    });
  });

  it('takes the focus back when the focused field goes away', async () => {
    const dialog = open(<Vanishes />);
    await userEvent.type(screen.getByLabelText('Field'), 'a');
    await waitFor(() => {
      expect(dialog).toHaveFocus();
    });
  });

  it('lets only the dialog in front take the focus back', async () => {
    const outerEscape = vi.fn();
    const innerEscape = vi.fn();
    function Pair() {
      const [locked, setLocked] = useState(false);
      return (
        <>
          <Dialog labelledBy="outer" onEscape={outerEscape} onSubmit={vi.fn()} plain>
            <h2 id="outer">Outer</h2>
            {locked && <p>changed</p>}
          </Dialog>
          <Dialog labelledBy="inner" onEscape={innerEscape} onSubmit={vi.fn()} plain>
            <h2 id="inner">Inner</h2>
            <button
              type="button"
              disabled={locked}
              onClick={() => {
                setLocked(true);
              }}
            >
              Lock
            </button>
          </Dialog>
        </>
      );
    }
    render(<Pair />);
    const inner = screen.getByRole('dialog', { name: 'Inner' });
    await userEvent.click(screen.getByRole('button', { name: 'Lock' }));
    await screen.findByText('changed');
    await waitFor(() => {
      expect(inner).toHaveFocus();
    });
    await userEvent.keyboard('{Escape}');
    expect(innerEscape).toHaveBeenCalledTimes(1);
    expect(outerEscape).not.toHaveBeenCalled();
  });

  it('does not take the focus a dialog in front dropped to the page', async () => {
    function Pair() {
      const [gone, setGone] = useState(false);
      return (
        <>
          <Dialog labelledBy="outer" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
            <h2 id="outer">Outer</h2>
            {gone && <p>changed</p>}
          </Dialog>
          <Dialog labelledBy="inner" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
            <h2 id="inner">Inner</h2>
            {!gone && (
              <input
                aria-label="Field"
                onChange={() => {
                  setGone(true);
                }}
              />
            )}
          </Dialog>
        </>
      );
    }
    render(<Pair />);
    const inner = screen.getByRole('dialog', { name: 'Inner' });
    await userEvent.type(screen.getByLabelText('Field'), 'a');
    await screen.findByText('changed');
    await waitFor(() => {
      expect(inner).toHaveFocus();
    });
  });
});
