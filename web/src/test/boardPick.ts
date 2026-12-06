import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';

// Opens the board switcher, searches for the board and picks it, as a person does with the mouse.
export async function chooseBoard(trigger: HTMLElement, name: string): Promise<void> {
  await userEvent.click(trigger);
  const popover = await screen.findByRole('dialog', { name: 'Choose board' });
  await userEvent.type(within(popover).getByRole('searchbox'), name);
  await userEvent.click(
    await within(popover).findByRole('button', { name: new RegExp(`^${name} `) }),
  );
}
