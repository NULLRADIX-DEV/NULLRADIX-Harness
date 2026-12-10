import { useId, useState } from 'react';
import { CopyCommand } from '../../shared/ui/CopyCommand';
import { Segmented } from '../../shared/ui/Segmented';
import { commandText, type GuideStep } from './content';
import { Inline } from './Inline';

function StepRow({ step, number }: { step: GuideStep; number: number }) {
  const titleId = useId();
  const [chosen, setChosen] = useState(step.options?.[0]?.label);
  const option = step.options?.find((candidate) => candidate.label === chosen);
  // a chosen option brings its own way and hint; the step keeps the sentence they share
  const way = option ?? step;
  return (
    <li className="guide-step">
      <span className="guide-step-number" aria-hidden="true">
        {number}
      </span>
      <div className="guide-step-body">
        <p id={titleId} className="guide-step-title">
          {step.step}
        </p>
        {step.options !== undefined && chosen !== undefined && (
          <Segmented
            label={`Ways to do ${step.step}`}
            aria-labelledby={titleId}
            value={chosen}
            options={step.options.map(({ label }) => ({ value: label, label }))}
            onChange={setChosen}
          />
        )}
        {way.command !== undefined ? (
          <CopyCommand command={commandText(way.command)} />
        ) : (
          way.place !== undefined && (
            <p className="guide-step-place">
              <Inline text={way.place} />
            </p>
          )
        )}
        <p className="guide-step-when">
          <Inline text={step.when} />
        </p>
        {option !== undefined && (
          <p className="guide-step-when">
            <Inline text={option.when} />
          </p>
        )}
      </div>
    </li>
  );
}

// Numbered steps; a step with options shows one way at a time.
export function GuideSteps({ steps, label }: { steps: readonly GuideStep[]; label: string }) {
  return (
    <ol className="guide-steps" aria-label={label}>
      {steps.map((step, at) => (
        <StepRow key={step.step} step={step} number={at + 1} />
      ))}
    </ol>
  );
}
