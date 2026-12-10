import { useId, useState } from 'react';
import { Button } from './Button';
import './copyCommand.css';

type Copy = 'idle' | 'copied' | 'failed';

const LABELS: Readonly<Record<Copy, string>> = {
  idle: 'Copy',
  copied: 'Copied',
  failed: 'Copy failed',
};

// A command to paste into a terminal, with a copy button.
export function CopyCommand({ command }: { command: string }) {
  const [copy, setCopy] = useState<Copy>('idle');
  const commandId = useId();
  return (
    <div className="copy-command">
      <code id={commandId} className="mono">
        {command}
      </code>
      <Button
        type="button"
        className="small"
        aria-describedby={commandId}
        onClick={() => {
          navigator.clipboard.writeText(command).then(
            () => {
              setCopy('copied');
            },
            () => {
              setCopy('failed');
            },
          );
        }}
      >
        {LABELS[copy]}
      </Button>
    </div>
  );
}
