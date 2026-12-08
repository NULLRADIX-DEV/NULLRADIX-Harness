import { useState } from 'react';
import { formatCost, formatDay } from '../dashboard/format';
import { formatTokens } from '../runs/format';
import { formatRuns } from './format';
import type { CostGroup } from './queries';

// Up to this many days every one has a date label, beyond it about this many show one.
const LABEL_ALL = 7;
const LABELS_SHOWN = 7;
// Beyond this many days the columns touch, as a gap per day would not fit a narrow card.
const DENSE_FROM = 60;

// The smallest 1, 2 or 5 times a power of ten that holds the value.
export function axisMax(max: number): number {
  if (max <= 0) return 1;
  const unit = 10 ** Math.floor(Math.log10(max));
  const rest = max / unit;
  return (rest <= 1 ? 1 : rest <= 2 ? 2 : rest <= 5 ? 5 : 10) * unit;
}

function axisText(usd: number): string {
  return `$${String(Number(usd.toFixed(2)))}`;
}

// One column per day; the numbers show on hover and in the text alternative.
export function CostsChart({ days }: { days: readonly CostGroup[] }) {
  const [hover, setHover] = useState(-1);
  const top = axisMax(Math.max(0, ...days.map((day) => day.costUsd)));
  const dense = days.length > DENSE_FROM;
  const step = days.length <= LABEL_ALL ? 1 : Math.ceil(days.length / LABELS_SHOWN);
  const title = (day: CostGroup) =>
    `${formatDay(day.key, true)}: ${formatCost(day.costUsd)}, ${formatRuns(day.runs)} ${day.runs === 1 ? 'run' : 'runs'}`;
  return (
    <figure className="costs-chart">
      <div className="costs-chart-body" role="img" aria-label="Cost per day, table below">
        <div className="costs-axis mono" aria-hidden="true">
          <span>{axisText(top)}</span>
          <span>{axisText(top / 2)}</span>
          <span>$0</span>
        </div>
        <div className="costs-plot-wrap">
          <div
            className={`costs-plot${dense ? ' dense' : ''}`}
            onMouseLeave={() => {
              setHover(-1);
            }}
          >
            {days.map((day, index) => (
              <div
                key={day.key}
                className={`costs-slot${hover === index ? ' hover' : ''}`}
                data-day={day.key}
                title={title(day)}
                onMouseEnter={() => {
                  setHover(index);
                }}
              >
                <div
                  className="costs-bar"
                  style={{ height: `${String((day.costUsd / top) * 100)}%` }}
                />
                {hover === index && (
                  <div className="costs-tip" aria-hidden="true">
                    <strong>{formatDay(day.key, true)}</strong>
                    <span className="mono">{formatCost(day.costUsd)}</span>
                    <span className="mono">
                      {formatTokens(day.inputTokens + day.outputTokens)} tokens
                    </span>
                  </div>
                )}
              </div>
            ))}
          </div>
          <div className={`costs-labels mono${dense ? ' dense' : ''}`} aria-hidden="true">
            {days.map((day, index) => (
              <span key={day.key}>{index % step === 0 ? formatDay(day.key) : ''}</span>
            ))}
          </div>
        </div>
      </div>
      <div className="visually-hidden">
        <table>
          <caption>Cost per day</caption>
          <thead>
            <tr>
              <th scope="col">Day</th>
              <th scope="col">Cost</th>
              <th scope="col">Runs</th>
            </tr>
          </thead>
          <tbody>
            {days.map((day) => (
              <tr key={day.key}>
                <th scope="row">{formatDay(day.key, true)}</th>
                <td>{formatCost(day.costUsd)}</td>
                <td>{formatRuns(day.runs)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </figure>
  );
}
