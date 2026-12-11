import type { ReactNode } from 'react';

export function StrokeIcon({ className, children }: { className?: string; children: ReactNode }) {
  return (
    <svg
      className={className}
      width="18"
      height="18"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

export function LineIcon({ children }: { children: ReactNode }) {
  return <StrokeIcon className="nav-icon">{children}</StrokeIcon>;
}

export function AddIcon() {
  return (
    <StrokeIcon>
      <path d="M12 5v14M5 12h14" />
    </StrokeIcon>
  );
}

export function RemoveIcon() {
  return (
    <StrokeIcon>
      <path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 10v7m4-7v7" />
    </StrokeIcon>
  );
}

// A pencil for a button; a theme keeps it as it is no navigation icon.
export function EditIcon() {
  return (
    <StrokeIcon>
      <path d="M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4" />
    </StrokeIcon>
  );
}

// A speech bubble for a button; a theme keeps it as it is no navigation icon.
export function CommentIcon() {
  return (
    <StrokeIcon>
      <path d="M5 5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-8l-4 4v-4H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z" />
    </StrokeIcon>
  );
}

// Sparks for the buttons that hand a text to Claude; a theme keeps it as it is no navigation icon.
export function ClaudeIcon() {
  return (
    <StrokeIcon>
      <path d="M12 3l2.2 5.8L20 11l-5.8 2.2L12 19l-2.2-5.8L4 11l5.8-2.2zM19 3v4M17 5h4" />
    </StrokeIcon>
  );
}

export function BoardIcon() {
  return (
    <LineIcon>
      <path d="M4 4h6v16H4zM14 4h6v10h-6z" />
    </LineIcon>
  );
}

export function InboxIcon() {
  return (
    <LineIcon>
      <path d="M4 13l2.5-8h11L20 13v6H4zM4 13h5l1 2h4l1-2h5" />
    </LineIcon>
  );
}

export function DashboardIcon() {
  return (
    <LineIcon>
      <path d="M4 20V10M10 20V4M16 20v-7M21 20H3" />
    </LineIcon>
  );
}

export function QuestionsIcon() {
  return (
    <LineIcon>
      <path d="M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM9.5 9.5a2.5 2.5 0 1 1 3.5 2.3c-.6.3-1 .9-1 1.6v.6M12 17h.01" />
    </LineIcon>
  );
}

export function MemoryIcon() {
  return (
    <LineIcon>
      <path d="M5 4h11a3 3 0 0 1 3 3v13H8a3 3 0 0 1-3-3zM5 17a3 3 0 0 1 3-3h11M9 8h6" />
    </LineIcon>
  );
}

export function DocsIcon() {
  return (
    <LineIcon>
      <path d="M6 3h8l5 5v13H6zM14 3v5h5M9 13h7M9 17h7" />
    </LineIcon>
  );
}

export function SessionsIcon() {
  return (
    <LineIcon>
      <path d="M4 5h16v14H4zM8 10l3 2-3 2M13 14h3" />
    </LineIcon>
  );
}

// The checklist of the get started entry.
export function SetupIcon() {
  return (
    <LineIcon>
      <path d="M10 6h10M10 12h10M10 18h10M4 5.5l1.2 1.2L7 4.8M4 11.5l1.2 1.2L7 10.8M4 17.5l1.2 1.2L7 16.8" />
    </LineIcon>
  );
}

// An open book.
export function GuideIcon() {
  return (
    <LineIcon>
      <path d="M12 6C10.5 4.7 8.3 4 5 4v13c3.3 0 5.5.7 7 2 1.5-1.3 3.7-2 7-2V4c-3.3 0-5.5.7-7 2zM12 6v13" />
    </LineIcon>
  );
}

export function SettingsIcon() {
  return (
    <LineIcon>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3h.1a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8v.1a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
    </LineIcon>
  );
}

// The panel of the sidebar toggle, its arrow pointing where the sidebar goes; no navigation icon.
export function SidebarIcon({ collapsed }: { collapsed: boolean }) {
  return (
    <StrokeIcon>
      <path
        d={collapsed ? 'M4 5h16v14H4zM9 5v14M13 10l2 2-2 2' : 'M4 5h16v14H4zM9 5v14M16 10l-2 2 2 2'}
      />
    </StrokeIcon>
  );
}

export function SearchIcon() {
  return (
    <LineIcon>
      <path d="M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM21 21l-4.3-4.3" />
    </LineIcon>
  );
}

export function CheckIcon() {
  return (
    <StrokeIcon>
      <path d="m5 12.5 4.5 4.5L19 7.5" />
    </StrokeIcon>
  );
}

// A bolt: the ticket moves on by itself.
export function AutoIcon() {
  return (
    <StrokeIcon>
      <path d="M13 3 5 14h6l-1 7 8-11h-6z" />
    </StrokeIcon>
  );
}

export function CloseIcon() {
  return (
    <StrokeIcon>
      <path d="M18 6 6 18M6 6l12 12" />
    </StrokeIcon>
  );
}

export function ChevronDownIcon() {
  return (
    <StrokeIcon>
      <path d="m6 9 6 6 6-6" />
    </StrokeIcon>
  );
}

export function ChevronRightIcon() {
  return (
    <StrokeIcon>
      <path d="m9 6 6 6-6 6" />
    </StrokeIcon>
  );
}

export function ArrowUpIcon() {
  return (
    <StrokeIcon>
      <path d="M12 19V5m-6 6 6-6 6 6" />
    </StrokeIcon>
  );
}

export function ArrowDownIcon() {
  return (
    <StrokeIcon>
      <path d="M12 5v14m-6-6 6 6 6-6" />
    </StrokeIcon>
  );
}

export function StarIcon() {
  return (
    <StrokeIcon>
      <path d="M12 3l2.7 5.6 6.1.8-4.5 4.2 1.1 6.1L12 16.8 6.6 19.7l1.1-6.1L3.2 9.4l6.1-.8z" />
    </StrokeIcon>
  );
}

export function ZoomOutIcon() {
  return (
    <StrokeIcon>
      <path d="M5 12h14" />
    </StrokeIcon>
  );
}

export function FitIcon() {
  return (
    <StrokeIcon>
      <path d="M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3" />
    </StrokeIcon>
  );
}

export function LegendIcon() {
  return (
    <StrokeIcon>
      <path d="M10 6h10M10 12h10M10 18h10M4 6h1M4 12h1M4 18h1" />
    </StrokeIcon>
  );
}
