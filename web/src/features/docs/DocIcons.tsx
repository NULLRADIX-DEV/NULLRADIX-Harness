import type { IconName } from '@nullradix/theme-sdk';
import { StrokeIcon } from '../../shared/ui/icons';
import { ThemeIcon } from '../../shared/ui/ThemeIcon';
import type { DocGroup } from './queries';

const FILE_ICONS: Readonly<Record<DocGroup, { name: IconName; path: string }>> = {
  spec: {
    name: 'doc',
    path: 'M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5M9 13h6M9 17h6',
  },
  plan: {
    name: 'plan',
    path: 'M9 4h6v3H9zM9 5.5H7a2 2 0 0 0-2 2V19a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V7.5a2 2 0 0 0-2-2h-2M9 14l2 2 4-4',
  },
  map: {
    name: 'doc',
    path: 'M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5M9 13h6M9 17h6',
  },
  glossary: { name: 'glossary', path: 'M5 5a2 2 0 0 1 2-2h12v18H7a2 2 0 0 1-2-2zM9 3v18M13 8h3' },
  adr: { name: 'adr', path: 'M12 3v18M8 21h8M12 5h6l2 2.5-2 2.5h-6zM12 12H6l-2 2.5L6 17h6' },
};

const FOLDER = 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z';
const FOLDER_OPEN =
  'M3 17V7a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v2M3 17l2.5-7H22l-2.5 7a2 2 0 0 1-1.9 1.5H5a2 2 0 0 1-2-1.5z';

// The icon of a document by its group; a theme may replace it through the slot Icon.
export function FileGlyph({ group }: { group: DocGroup }) {
  const icon = FILE_ICONS[group];
  return (
    <ThemeIcon name={icon.name}>
      <StrokeIcon className="docs-glyph">
        <path d={icon.path} />
      </StrokeIcon>
    </ThemeIcon>
  );
}

export function FolderGlyph({ open }: { open: boolean }) {
  return (
    <ThemeIcon name={open ? 'folderOpen' : 'folder'}>
      <StrokeIcon className="docs-glyph">
        <path d={open ? FOLDER_OPEN : FOLDER} />
      </StrokeIcon>
    </ThemeIcon>
  );
}
