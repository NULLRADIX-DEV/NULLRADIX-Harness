import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { useEffect, useState, type ReactNode } from 'react';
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

  // the outer observer is created first and would take the focus without the ownership rule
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

  it('takes the focus back from the page after a popover outside had it', async () => {
    let change: () => void = () => undefined;
    function Host() {
      const [popover, setPopover] = useState(true);
      const [changed, setChanged] = useState(false);
      useEffect(() => {
        change = () => {
          setPopover(false);
          setChanged(true);
        };
      }, []);
      return (
        <>
          <Dialog labelledBy="outer" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
            <h2 id="outer">Outer</h2>
            <button type="button">Inside</button>
            {changed && <p>changed</p>}
          </Dialog>
          {popover && <button type="button">Popover</button>}
        </>
      );
    }
    render(<Host />);
    const dialog = screen.getByRole('dialog', { name: 'Outer' });
    act(() => {
      screen.getByRole('button', { name: 'Popover' }).focus();
    });
    act(() => {
      change();
    });
    await waitFor(() => {
      expect(dialog).toHaveFocus();
    });
  });

  it('gives the focus back to the dialog below when the opener is disabled', async () => {
    function Host() {
      const [open, setOpen] = useState(false);
      const [pending, setPending] = useState(false);
      return (
        <Dialog labelledBy="outer" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
          <h2 id="outer">Outer</h2>
          <button
            type="button"
            disabled={pending}
            onClick={() => {
              setOpen(true);
              setPending(true);
            }}
          >
            Open
          </button>
          {open && (
            <Dialog labelledBy="inner" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
              <h2 id="inner">Inner</h2>
              <button
                type="button"
                onClick={() => {
                  setOpen(false);
                }}
              >
                Done
              </button>
            </Dialog>
          )}
        </Dialog>
      );
    }
    render(<Host />);
    await userEvent.click(screen.getByRole('button', { name: 'Open' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Done' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Inner' })).not.toBeInTheDocument();
    });
    await waitFor(() => {
      expect(screen.getByRole('dialog', { name: 'Outer' })).toHaveFocus();
    });
  });

  describe('without an opener to return to', () => {
    function Section({ vanishes, inert = false }: { vanishes: boolean; inert?: boolean }) {
      const [open, setOpen] = useState(false);
      const [pending, setPending] = useState(false);
      const [gone, setGone] = useState(false);
      return (
        <section aria-label="Things">
          <h2>Things</h2>
          {!gone && (
            <button
              type="button"
              disabled={pending}
              onClick={() => {
                setOpen(true);
                setPending(true);
              }}
            >
              Open
            </button>
          )}
          <div {...(inert ? { inert: true } : {})}>
            <button type="button">Middle</button>
          </div>
          <button type="button">Next</button>
          {open && (
            <Dialog labelledBy="inner" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
              <h2 id="inner">Inner</h2>
              <button
                type="button"
                onClick={() => {
                  setOpen(false);
                  setGone(vanishes);
                }}
              >
                Done
              </button>
            </Dialog>
          )}
        </section>
      );
    }

    async function openAndFinish() {
      await userEvent.click(screen.getByRole('button', { name: 'Open' }));
      await userEvent.click(await screen.findByRole('button', { name: 'Done' }));
      await waitFor(() => {
        expect(screen.queryByRole('dialog', { name: 'Inner' })).not.toBeInTheDocument();
      });
    }

    it('moves the focus to the next enabled control when the opener is disabled', async () => {
      render(<Section vanishes={false} />);
      await openAndFinish();
      await waitFor(() => {
        expect(screen.getByRole('button', { name: 'Middle' })).toHaveFocus();
      });
    });

    it('skips an inert control on the way', async () => {
      render(<Section vanishes={false} inert />);
      await openAndFinish();
      await waitFor(() => {
        expect(screen.getByRole('button', { name: 'Next' })).toHaveFocus();
      });
    });

    it('moves the focus to the section when the opener is gone, and leaves no tabindex', async () => {
      render(<Section vanishes />);
      await openAndFinish();
      const region = screen.getByRole('region', { name: 'Things' });
      await waitFor(() => {
        expect(region).toHaveFocus();
      });
      await userEvent.click(screen.getByRole('button', { name: 'Next' }));
      expect(region).not.toHaveAttribute('tabindex');
    });

    it('leaves the page alone when another dialog opened before the fallback', async () => {
      const frames: FrameRequestCallback[] = [];
      vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
        frames.push(callback);
        return frames.length;
      });
      function Host() {
        const [first, setFirst] = useState(false);
        const [second, setSecond] = useState(false);
        const [used, setUsed] = useState(false);
        return (
          <>
            <section aria-label="Things">
              <button
                type="button"
                disabled={used}
                onClick={() => {
                  setFirst(true);
                  setUsed(true);
                }}
              >
                Open
              </button>
              <button type="button">Next</button>
            </section>
            <button
              type="button"
              onClick={() => {
                setSecond(true);
              }}
            >
              Other
            </button>
            {first && (
              <Dialog labelledBy="first" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
                <h2 id="first">First</h2>
                <button
                  type="button"
                  onClick={() => {
                    setFirst(false);
                  }}
                >
                  Done
                </button>
              </Dialog>
            )}
            {second && (
              <Dialog labelledBy="second" onEscape={vi.fn()} onSubmit={vi.fn()} plain>
                <h2 id="second">Second</h2>
                <button type="button">Stay</button>
              </Dialog>
            )}
          </>
        );
      }
      render(<Host />);
      await userEvent.click(screen.getByRole('button', { name: 'Open' }));
      fireEvent.click(await screen.findByRole('button', { name: 'Done' }));
      await waitFor(() => {
        expect(screen.queryByRole('dialog', { name: 'First' })).not.toBeInTheDocument();
      });
      await new Promise<void>((resolve) => {
        setTimeout(resolve, 0);
      });
      fireEvent.click(screen.getByRole('button', { name: 'Other' }));
      await screen.findByRole('dialog', { name: 'Second' });
      // the focus drops to the page while the second dialog is open
      (document.activeElement as HTMLElement | null)?.blur();
      for (const frame of frames.splice(0)) frame(performance.now());
      expect(screen.getByRole('button', { name: 'Next' })).not.toHaveFocus();
    });

    it('leaves the focus to a parent that restores it while the dialog closes', async () => {
      // a frame can come before a timer set at the same time; make it come at once
      vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
        queueMicrotask(() => {
          callback(performance.now());
        });
        return 0;
      });
      function Panel({ onClose }: { onClose: () => void }) {
        useEffect(
          () => () => {
            // as a card that comes back after Undo: it takes the focus only from the page
            setTimeout(() => {
              if (document.activeElement === document.body)
                document.getElementById('card')?.focus();
            }, 0);
          },
          [],
        );
        return (
          <Dialog labelledBy="panel" onEscape={onClose} onSubmit={vi.fn()} plain>
            <h2 id="panel">Panel</h2>
            <button type="button" onClick={onClose}>
              Close
            </button>
          </Dialog>
        );
      }
      function Host() {
        const [open, setOpen] = useState(false);
        const [used, setUsed] = useState(false);
        return (
          <>
            <button id="card" type="button">
              Card
            </button>
            <section aria-label="Things">
              <button
                type="button"
                disabled={used}
                onClick={() => {
                  setOpen(true);
                  setUsed(true);
                }}
              >
                Open
              </button>
            </section>
            {open && (
              <Panel
                onClose={() => {
                  setOpen(false);
                }}
              />
            )}
          </>
        );
      }
      render(<Host />);
      await userEvent.click(screen.getByRole('button', { name: 'Open' }));
      await userEvent.click(await screen.findByRole('button', { name: 'Close' }));
      await waitFor(() => {
        expect(screen.queryByRole('dialog', { name: 'Panel' })).not.toBeInTheDocument();
      });
      await waitFor(() => {
        expect(screen.getByRole('button', { name: 'Card' })).toHaveFocus();
      });
      // a timer turn and a frame later the fallback has had its turn
      await new Promise<void>((resolve) => {
        setTimeout(resolve, 0);
      });
      await new Promise<void>((resolve) => {
        requestAnimationFrame(() => {
          resolve();
        });
      });
      expect(screen.getByRole('button', { name: 'Card' })).toHaveFocus();
    });
  });

  it('does not take the focus while it rests on the page between two controls', async () => {
    const dialog = open(
      <>
        <input aria-label="From" />
        <button type="button">To</button>
      </>,
    );
    act(() => {
      screen.getByLabelText('From').focus();
    });
    // blur leaves the focus on the body, as the browser does until the next control has it
    act(() => {
      screen.getByLabelText('From').blur();
    });
    await Promise.resolve();
    expect(dialog).not.toHaveFocus();
    await waitFor(() => {
      expect(dialog).toHaveFocus();
    });
  });
});
