import type { ButtonProps } from '@nullradix/theme-sdk';
import { Button } from './Button';
import { Tooltip } from './Tooltip';
import {
  AddIcon,
  ArrowDownIcon,
  ArrowUpIcon,
  CheckIcon,
  ChevronDownIcon,
  CloseIcon,
  EditIcon,
  FitIcon,
  LegendIcon,
  RemoveIcon,
  StarIcon,
  StrokeIcon,
  ZoomOutIcon,
} from './icons';

const icons = {
  add: <AddIcon />,
  edit: <EditIcon />,
  check: <CheckIcon />,
  download: (
    <StrokeIcon>
      <path d="M12 3v12m-5-5 5 5 5-5M4 16v5h16v-5" />
    </StrokeIcon>
  ),
  remove: <RemoveIcon />,
  close: <CloseIcon />,
  up: <ArrowUpIcon />,
  down: <ArrowDownIcon />,
  chevronDown: <ChevronDownIcon />,
  star: <StarIcon />,
  zoomIn: <AddIcon />,
  zoomOut: <ZoomOutIcon />,
  fit: <FitIcon />,
  legend: <LegendIcon />,
  refresh: (
    <StrokeIcon>
      <path d="M20 5v5h-5M4 19v-5h5M4.6 9a8 8 0 0 1 13-3.7L20 10M4 14l2.4 4.7A8 8 0 0 0 19.4 15" />
    </StrokeIcon>
  ),
};

interface IconButtonProps extends Omit<ButtonProps, 'children' | 'aria-label' | 'title'> {
  icon: keyof typeof icons;
  label: string;
  shortcut?: string;
  'aria-haspopup'?: 'dialog';
}

export function IconButton({ icon, label, shortcut, className, ...props }: IconButtonProps) {
  return (
    <Tooltip label={label} shortcut={shortcut}>
      <Button
        {...props}
        className={className ? `action-icon ${className}` : 'action-icon'}
        aria-label={label}
      >
        {icons[icon]}
      </Button>
    </Tooltip>
  );
}
