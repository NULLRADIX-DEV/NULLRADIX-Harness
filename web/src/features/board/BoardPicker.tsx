import type { Board } from '../boards/queries';
import { Select } from '../../shared/ui/Select';
import { groupByProject } from './boardChoice';

export function BoardPicker({
  boards,
  value,
  onChange,
}: {
  boards: readonly Board[];
  value: string;
  onChange: (boardId: string) => void;
}) {
  return (
    <label className="field db-board-picker">
      <span className="visually-hidden">Board</span>
      <Select
        value={value}
        onChange={onChange}
        options={groupByProject(boards).map((group) => ({
          label: group.projectKey,
          options: group.boards.map((board) => ({ value: board.id, label: board.name })),
        }))}
      />
    </label>
  );
}
