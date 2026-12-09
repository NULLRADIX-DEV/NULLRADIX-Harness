import { Link } from 'react-router';
import { Alert } from '../../shared/ui/Alert';
import { bannerLine } from './budgetFormat';
import { useBudgets } from './budgetQueries';
import './budgets.css';

const SHOWN = 3;

// Budgets near or at their limit; a reached one wins.
export function BudgetBanner({ link = true }: { link?: boolean }) {
  const budgets = useBudgets().data;
  const reached = (budgets ?? []).filter((budget) => budget.standing.state === 'reached');
  const warning = (budgets ?? []).filter((budget) => budget.standing.state === 'warning');
  const lines = [...reached, ...warning];
  if (lines.length === 0) return null;
  const held = reached.length > 0;
  return (
    <Alert
      tone={held ? 'danger' : 'warning'}
      role="status"
      title={
        held ? 'New runs are held by a budget. Release or raise it.' : 'A budget is nearly used up.'
      }
    >
      <ul className="budget-banner-lines">
        {lines.slice(0, SHOWN).map((budget) => (
          <li key={budget.id}>{bannerLine(budget)}</li>
        ))}
        {lines.length > SHOWN && <li>{`and ${String(lines.length - SHOWN)} more`}</li>}
      </ul>
      {link && <Link to="/costs">Open the budgets</Link>}
    </Alert>
  );
}
