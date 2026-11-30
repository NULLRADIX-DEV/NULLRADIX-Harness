import type { components } from '../../shared/api/client';
import { formatDuration } from './format';

export type CheckReport = components['schemas']['CheckReportDto'];
type CheckResult = components['schemas']['CheckResultDto'];

const STATUS_TEXT: Record<CheckResult['status'], string> = {
  passed: 'passed',
  failed: 'failed',
  'timed-out': 'timed out',
  skipped: 'skipped',
};

export function checkCause(result: CheckResult): string {
  if (result.status === 'failed' && result.code !== null && result.code !== undefined) {
    return `exit code ${String(result.code)}`;
  }
  if (result.status === 'failed') return 'could not run';
  return STATUS_TEXT[result.status];
}

// The project checks after a work run; a failed required one sent the ticket back.
export function RunChecks({ report }: { report: CheckReport }) {
  return (
    <section className="run-checks" aria-label="Checks">
      <h4>Checks</h4>
      {report.requiredFailed && (
        <p className="run-abort-reason">
          A required check failed; the ticket went back to the agent.
        </p>
      )}
      <ul>
        {report.results.map((result, at) => {
          const failed = result.status === 'failed' || result.status === 'timed-out';
          const kind = result.required ? 'required' : 'advisory';
          const ran = result.status !== 'skipped';
          return (
            <li key={`${String(at)}-${result.run}`} className={failed ? 'run-check-fail' : ''}>
              <span className="mono">
                {result.cwd}$ {result.run}
              </span>{' '}
              <span className="muted">
                {kind}, {checkCause(result)}
                {ran ? `, ${formatDuration(result.durationMs)}` : ''}
              </span>
              {result.output.trim() !== '' && (
                <details className="run-prompt">
                  <summary>Output</summary>
                  <pre>{result.output}</pre>
                </details>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
