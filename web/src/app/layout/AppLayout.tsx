import { useBoards, type ShellParts, type ShellProps } from '@nullradix/theme-sdk';
import { Fragment, useCallback, useState, type ReactNode } from 'react';
import { Outlet, useLocation } from 'react-router';
import { UsageMeter } from '../../features/accounts/UsageMeter';
import { BoardSwitcher } from '../../features/board/BoardSwitcher';
import { isModalOpen } from '../../shared/ui/Dialog';
import { DaemonStatus } from '../../features/daemon/DaemonStatus';
import { LateCommandFailure, LateFailureProvider } from '../../features/dispatcher/lateFailure';
import { CommandPalette } from '../../features/palette/CommandPalette';
import { RecentTracker, ThisTicketProvider } from '../../features/palette/ThisTicket';
import { UpdateNotice } from '../../features/updates/UpdateNotice';
import { PaletteButton } from '../../features/palette/PaletteButton';
import { OpenPaletteContext, usePaletteShortcut } from '../../features/palette/shortcut';
import { SlotThemeContext } from '../../shared/ui/useSlot';
import { useSlotted } from '../../shared/ui/useSlotted';
import { NullradixThemeHost } from '../host/ThemeHost';
import { ChangeAnnouncer } from './ChangeAnnouncer';
import { ConnectionBanner } from './ConnectionBanner';
import { DefaultShell } from './DefaultShell';
import { NAV_ITEMS, SETUP_NAV_ITEM } from './navigation';
import { ShellEscape, wantsBuiltinShell } from './ShellEscape';
import { SetupNavLink } from './SetupNavLink';
import { ShellNavLink } from './ShellNavLink';

function buildParts(): ShellParts {
  const navItems: ShellParts['navItems'] = { [SETUP_NAV_ITEM.id]: <SetupNavLink /> };
  for (const item of NAV_ITEMS) {
    navItems[item.id] = <ShellNavLink {...item} />;
  }
  // one object serves the theme and the built-in shell; neither can change it for the other
  return Object.freeze({
    search: <PaletteButton />,
    boardSwitcher: <BoardSwitcher />,
    usage: <UsageMeter />,
    navItems: Object.freeze(navItems),
    outlet: <Outlet />,
    connection: <ConnectionBanner />,
    status: <DaemonStatus />,
  });
}

function navigationOf(parts: ShellParts): ReactNode {
  return [SETUP_NAV_ITEM, ...NAV_ITEMS].map(({ id }) => (
    <Fragment key={id}>{parts.navItems[id]}</Fragment>
  ));
}

// The shell of the shown theme, or the built-in one; a failing theme shell is replaced.
function Shell({ parts }: { parts: ShellParts }) {
  const pid = useBoards().current?.project ?? '';
  const location = useLocation();
  const props: ShellProps = {
    pid,
    nav: navigationOf(parts),
    content: (
      <div className="shell-content">
        <main className="shell-main">
          {parts.connection}
          {parts.outlet}
        </main>
      </div>
    ),
    parts,
  };
  const standard = <DefaultShell {...props} />;
  const { node, replaced } = useSlotted('Shell', props, standard);
  // the escape link shows the settings in the built-in shell, with no theme component running
  if (location.pathname === '/settings' && wantsBuiltinShell(location.state)) {
    return <SlotThemeContext value={undefined}>{standard}</SlotThemeContext>;
  }
  return (
    <>
      {replaced && <ShellEscape />}
      {node}
    </>
  );
}

export function AppLayout() {
  const [parts] = useState(buildParts);
  const [searching, setSearching] = useState(false);
  // a dialog keeps the page until it closes; leaving under it would drop what it holds
  const openSearch = useCallback(() => {
    if (!isModalOpen()) setSearching(true);
  }, []);
  usePaletteShortcut(openSearch);
  return (
    <LateFailureProvider>
      <OpenPaletteContext value={openSearch}>
        <NullradixThemeHost parts={parts} openSearch={openSearch}>
          <ThisTicketProvider>
            <Shell parts={parts} />
            {searching && (
              <CommandPalette
                onClose={() => {
                  setSearching(false);
                }}
              />
            )}
            <RecentTracker />
          </ThisTicketProvider>
          <LateCommandFailure />
          <ChangeAnnouncer />
          <UpdateNotice />
        </NullradixThemeHost>
      </OpenPaletteContext>
    </LateFailureProvider>
  );
}
