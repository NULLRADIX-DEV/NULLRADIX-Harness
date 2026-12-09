import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { useNavigate } from 'react-router';
import { problemMessage } from '../../shared/api/problemMessage';
import {
  useInterfaceSettings,
  useUpdateInterface,
  type InterfacePatch,
} from '../../shared/lib/interfaceSettings';
import { pluginQuery } from '../../shared/query/plugin';
import { Badge, type BadgeTone } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { CheckIcon } from '../../shared/ui/icons';
import { LinkButton } from '../../shared/ui/LinkButton';
import { Panel } from '../../shared/ui/Panel';
import { Progress } from '../../shared/ui/Progress';
import { Spinner } from '../../shared/ui/Spinner';
import { PluginInstall } from '../settings/PluginInstall';
import { useSetupSteps, type SetupStepInfo, type StepState } from './steps';
import './setup.css';

const SAVE_FALLBACK = 'Could not save the change. Try again.';

const BADGES: Readonly<Record<StepState, { tone: BadgeTone; text: string }>> = {
  done: { tone: 'ok', text: 'Done' },
  open: { tone: 'neutral', text: 'To do' },
  skipped: { tone: 'neutral', text: 'Skipped' },
  loading: { tone: 'neutral', text: 'Checking' },
};

function Mark({ step, number }: { step: SetupStepInfo; number: number }) {
  return (
    <span className="setup-mark" aria-hidden="true">
      {step.state === 'done' ? <CheckIcon /> : number}
    </span>
  );
}

// The install happens here, with the confirmation but without the switch of the check.
function PluginStep() {
  const plugin = useQuery(pluginQuery());
  return plugin.data === undefined ? null : <PluginInstall status={plugin.data} confirmOnly />;
}

function StepRow({
  step,
  number,
  onSkip,
  onRetry,
}: {
  step: SetupStepInfo;
  number: number;
  onSkip: () => void;
  onRetry: () => void;
}) {
  const titleId = useId();
  const badge = step.failed ? { tone: 'danger' as const, text: 'Not checked' } : BADGES[step.state];
  return (
    <li className="setup-step" data-state={step.state} aria-labelledby={titleId}>
      <Mark step={step} number={number} />
      <div className="setup-step-body">
        <div className="setup-step-head">
          <h2 id={titleId} className="setup-step-title">
            {step.title}
          </h2>
          {step.state === 'loading' && <Spinner label={`Checking ${step.title}`} />}
          <Badge tone={badge.tone}>{badge.text}</Badge>
        </div>
        <p className="setup-step-hint">{step.hint}</p>
        {step.detail !== undefined && (
          <p className={step.failed ? 'form-error' : 'setup-step-detail'}>{step.detail}</p>
        )}
        {step.id === 'plugin' && step.state !== 'done' && <PluginStep />}
        <div className="setup-step-actions">
          {step.action !== undefined && (
            <LinkButton variant="primary" to={step.action.to}>
              {step.action.label}
            </LinkButton>
          )}
          {step.failed && <Button onClick={onRetry}>Try again</Button>}
          {step.skip !== undefined && (
            <Button className="link setup-skip" onClick={onSkip}>
              {step.skip}
            </Button>
          )}
        </div>
      </div>
    </li>
  );
}

function Done() {
  return (
    <Panel as="section" className="panel setup-done" aria-labelledby="setup-done-title">
      <h2 id="setup-done-title">All set</h2>
      <p>Every step is done or left out. You can come back to this page any time.</p>
      <div>
        <LinkButton variant="primary" to="/board">
          Go to the board
        </LinkButton>
      </div>
    </Panel>
  );
}

// The checklist of a new install; each step's state follows what the daemon reports.
export function SetupPage() {
  const guide = useSetupSteps();
  const { setupSkipped } = useInterfaceSettings();
  const update = useUpdateInterface();
  const navigate = useNavigate();
  const [problem, setProblem] = useState<string | null>(null);

  function save(patch: InterfacePatch, onSuccess?: () => void) {
    setProblem(null);
    update(patch, {
      ...(onSuccess && { onSuccess }),
      onError: (error) => {
        setProblem(problemMessage(error, {}, SAVE_FALLBACK));
      },
    });
  }

  const total = guide.steps.length;
  return (
    <div className="page narrow setup-page">
      <h1 className="page-title">Get started</h1>
      <p className="setup-lead">A few steps to get NULLRADIX ready for work.</p>
      <Progress done={guide.finished} total={total} label="Setup steps done" caption="steps done">
        <div className="setup-progress">
          <span
            className="setup-progress-bar"
            role="progressbar"
            aria-label="Setup steps done"
            aria-valuemin={0}
            aria-valuemax={total}
            aria-valuenow={guide.finished}
          >
            <span style={{ width: `${String(Math.round((guide.finished / total) * 100))}%` }} />
          </span>
          <span className="setup-progress-text">
            {guide.finished} of {total} done
          </span>
        </div>
      </Progress>
      <FormError message={problem} />
      {guide.allDone && <Done />}
      <Panel as="section" className="panel setup-steps-panel" aria-label="Setup steps">
        <ol className="setup-steps">
          {guide.steps.map((step, index) => (
            <StepRow
              key={step.id}
              step={step}
              number={index + 1}
              onRetry={guide.retry}
              onSkip={() => {
                save({ setupSkipped: [...setupSkipped, step.id] });
              }}
            />
          ))}
        </ol>
      </Panel>
      <div className="setup-foot">
        <Button
          className="link setup-skip"
          onClick={() => {
            save({ setupDismissed: true }, () => {
              void navigate('/board');
            });
          }}
        >
          Hide this guide
        </Button>
        <p className="setup-foot-hint">Settings, under General, brings it back.</p>
      </div>
    </div>
  );
}
