import { Link, type LinkProps } from 'react-router';
import './linkButton.css';

type Variant = 'primary' | 'secondary' | 'ghost';

// A link to a page of the app that looks like a button.
export function LinkButton({
  variant = 'secondary',
  className,
  ...props
}: LinkProps & { variant?: Variant }) {
  const classes = ['btn', variant === 'secondary' ? '' : variant, className]
    .filter(Boolean)
    .join(' ');
  return <Link {...props} className={classes} />;
}
