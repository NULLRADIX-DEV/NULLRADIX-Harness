import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ToastProvider, useToast, type ToastOptions } from './Toast';

function Trigger({ options }: { options: ToastOptions }) {
  const toast = useToast();
  return (
    <button
      type="button"
      onClick={() => {
        toast(options);
      }}
    >
      Show
    </button>
  );
}

function setup(options: ToastOptions) {
  render(
    <ToastProvider>
      <Trigger options={options} />
    </ToastProvider>,
  );
}

afterEach(() => {
  vi.useRealTimers();
});

describe('Toast', () => {
  it('announces a neutral toast politely', async () => {
    const user = userEvent.setup();
    setup({ message: 'Saved' });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    expect(screen.getByRole('status')).toHaveTextContent('Saved');
  });

  it('uses the alert role for danger and keeps it until closed', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    setup({ message: 'Broke', tone: 'danger' });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    act(() => {
      vi.advanceTimersByTime(60_000);
    });
    expect(screen.getByRole('alert')).toHaveTextContent('Broke');
    await user.click(screen.getByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('dismisses itself after the duration', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    setup({ message: 'Done' });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    act(() => {
      vi.advanceTimersByTime(4_900);
    });
    expect(screen.getByRole('status')).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('keeps a toast with an action longer so the action can be reached', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    setup({ message: 'Moved', action: { label: 'Undo', onAction: () => undefined } });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    act(() => {
      vi.advanceTimersByTime(7_900);
    });
    expect(screen.getByRole('button', { name: 'Undo' })).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('pauses while hovered', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    setup({ message: 'Hold on' });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    await user.hover(screen.getByRole('status'));
    act(() => {
      vi.advanceTimersByTime(20_000);
    });
    expect(screen.getByRole('status')).toBeInTheDocument();
    await user.unhover(screen.getByRole('status'));
    act(() => {
      vi.advanceTimersByTime(5_100);
    });
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('runs the action and closes the toast', async () => {
    const user = userEvent.setup();
    const onAction = vi.fn();
    setup({ message: 'Moved', action: { label: 'Undo', onAction } });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    await user.click(screen.getByRole('button', { name: 'Undo' }));
    expect(onAction).toHaveBeenCalledOnce();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('closes the focused toast on Escape', async () => {
    const user = userEvent.setup();
    setup({ message: 'Moved', action: { label: 'Undo', onAction: vi.fn() } });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    screen.getByRole('button', { name: 'Undo' }).focus();
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('shows at most three, newest on top', async () => {
    const user = userEvent.setup();
    function Many() {
      const toast = useToast();
      return (
        <button
          type="button"
          onClick={() => {
            for (const message of ['one', 'two', 'three', 'four']) toast({ message });
          }}
        >
          Many
        </button>
      );
    }
    render(
      <ToastProvider>
        <Many />
      </ToastProvider>,
    );
    await user.click(screen.getByRole('button', { name: 'Many' }));
    const shown = screen.getAllByRole('status').map((node) => node.textContent);
    expect(shown).toEqual(['four', 'three', 'two']);
  });

  it('leaves the focus alone when not asked to move it', async () => {
    const user = userEvent.setup();
    setup({ message: 'Plain', action: { label: 'Undo', onAction: vi.fn() } });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    expect(screen.getByRole('button', { name: 'Undo' })).not.toHaveFocus();
  });

  it('puts the focus on the action, which reads the message, so the keyboard reaches it', async () => {
    const user = userEvent.setup();
    const onAction = vi.fn();
    setup({ message: 'Deleted', action: { label: 'Undo', onAction }, focusAction: true });
    await user.click(screen.getByRole('button', { name: 'Show' }));
    const undo = screen.getByRole('button', { name: 'Undo' });
    expect(undo).toHaveFocus();
    expect(undo).toHaveAccessibleDescription('Deleted');
    await user.keyboard('{Enter}');
    expect(onAction).toHaveBeenCalledOnce();
  });

  describe('with the focus moved to the action', () => {
    const focused = (onLeave: () => void): ToastOptions => ({
      message: 'Deleted',
      action: { label: 'Undo', onAction: vi.fn() },
      focusAction: true,
      onLeave,
    });

    it('still ends after its time, as our own focus does not pause it', async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
      const onLeave = vi.fn();
      setup(focused(onLeave));
      await user.click(screen.getByRole('button', { name: 'Show' }));
      expect(screen.getByRole('button', { name: 'Undo' })).toHaveFocus();
      act(() => {
        vi.advanceTimersByTime(8_100);
      });
      expect(onLeave).toHaveBeenCalledOnce();
    });

    it('is paused by a focus the person moves, and goes on when it leaves', async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
      const onLeave = vi.fn();
      setup(focused(onLeave));
      await user.click(screen.getByRole('button', { name: 'Show' }));
      await user.tab();
      expect(screen.getByRole('button', { name: 'Dismiss' })).toHaveFocus();
      act(() => {
        vi.advanceTimersByTime(60_000);
      });
      expect(onLeave).not.toHaveBeenCalled();
      await user.tab();
      act(() => {
        vi.advanceTimersByTime(8_100);
      });
      expect(onLeave).toHaveBeenCalledOnce();
    });
  });

  describe('onLeave', () => {
    const withLeave = (onLeave: () => void): ToastOptions => ({
      message: 'Deleted',
      action: { label: 'Undo', onAction: vi.fn() },
      onLeave,
    });

    it('runs once when the toast expires', async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
      const onLeave = vi.fn();
      setup(withLeave(onLeave));
      await user.click(screen.getByRole('button', { name: 'Show' }));
      act(() => {
        vi.advanceTimersByTime(7_900);
      });
      expect(onLeave).not.toHaveBeenCalled();
      act(() => {
        vi.advanceTimersByTime(200);
      });
      expect(onLeave).toHaveBeenCalledOnce();
      act(() => {
        vi.advanceTimersByTime(60_000);
      });
      expect(onLeave).toHaveBeenCalledOnce();
    });

    it('runs once when the close button is used', async () => {
      const user = userEvent.setup();
      const onLeave = vi.fn();
      setup(withLeave(onLeave));
      await user.click(screen.getByRole('button', { name: 'Show' }));
      await user.click(screen.getByRole('button', { name: 'Dismiss' }));
      expect(onLeave).toHaveBeenCalledOnce();
    });

    it('runs once on Escape', async () => {
      const user = userEvent.setup();
      const onLeave = vi.fn();
      setup(withLeave(onLeave));
      await user.click(screen.getByRole('button', { name: 'Show' }));
      screen.getByRole('button', { name: 'Undo' }).focus();
      await user.keyboard('{Escape}');
      expect(onLeave).toHaveBeenCalledOnce();
    });

    it('runs for the first toast when a fourth one displaces it', async () => {
      const user = userEvent.setup();
      const left: string[] = [];
      function Many() {
        const toast = useToast();
        return (
          <button
            type="button"
            onClick={() => {
              for (const message of ['one', 'two', 'three', 'four']) {
                toast({
                  message,
                  onLeave: () => {
                    left.push(message);
                  },
                });
              }
            }}
          >
            Many
          </button>
        );
      }
      render(
        <ToastProvider>
          <Many />
        </ToastProvider>,
      );
      await user.click(screen.getByRole('button', { name: 'Many' }));
      expect(left).toEqual(['one']);
    });

    it('runs for a toast still shown when the provider unmounts', async () => {
      const user = userEvent.setup();
      const onLeave = vi.fn();
      const view = render(
        <ToastProvider>
          <Trigger options={withLeave(onLeave)} />
        </ToastProvider>,
      );
      await user.click(screen.getByRole('button', { name: 'Show' }));
      expect(onLeave).not.toHaveBeenCalled();
      view.unmount();
      expect(onLeave).toHaveBeenCalledOnce();
    });

    it('does not run when the action is clicked', async () => {
      const user = userEvent.setup();
      const onLeave = vi.fn();
      setup(withLeave(onLeave));
      await user.click(screen.getByRole('button', { name: 'Show' }));
      await user.click(screen.getByRole('button', { name: 'Undo' }));
      expect(onLeave).not.toHaveBeenCalled();
    });
  });
});
