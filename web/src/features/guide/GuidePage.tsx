import { useEffect, useId } from 'react';
import { Link, useLocation } from 'react-router';
import { Panel } from '../../shared/ui/Panel';
import { SECTIONS, type GuideBlock, type GuideSection } from './content';
import { GuideSteps } from './GuideSteps';
import { Inline } from './Inline';
import './guide.css';

function Block({ block }: { block: GuideBlock }) {
  switch (block.kind) {
    case 'text':
      return (
        <p>
          <Inline text={block.text} />
        </p>
      );
    case 'heading':
      return <h3>{block.text}</h3>;
    case 'list':
      return (
        <ul className="guide-list" aria-label={block.label}>
          {block.items.map((item) => (
            <li key={item}>
              <Inline text={item} />
            </li>
          ))}
        </ul>
      );
    case 'steps':
      return <GuideSteps steps={block.steps} label={block.label} />;
    case 'terms':
      return (
        <dl className="guide-terms">
          {block.terms.map(({ term, meaning }) => (
            <div key={term} className="guide-term">
              <dt>{term}</dt>
              <dd>
                <Inline text={meaning} />
              </dd>
            </div>
          ))}
        </dl>
      );
    case 'faq':
      return (
        <div className="guide-faq">
          {block.items.map(({ question, answer }) => (
            <details key={question}>
              <summary>{question}</summary>
              <p>
                <Inline text={answer} />
              </p>
            </details>
          ))}
        </div>
      );
  }
}

function Section({ section }: { section: GuideSection }) {
  const titleId = useId();
  return (
    <Panel as="section" id={section.id} className="panel guide-section" aria-labelledby={titleId}>
      <h2 id={titleId} tabIndex={-1}>
        {section.title}
      </h2>
      {section.blocks.map((block, at) => (
        <Block key={`${String(at)}-${block.kind}`} block={block} />
      ))}
    </Panel>
  );
}

// The static guide; its sections have ids, so /guide#setup opens the setup.
export function GuidePage() {
  const { hash, key } = useLocation();
  // a jump moves the view and the focus to the heading of the section
  useEffect(() => {
    const section = hash === '' ? null : document.getElementById(hash.slice(1));
    if (section === null) return;
    section.scrollIntoView({ block: 'start' });
    section.querySelector<HTMLElement>('h2')?.focus({ preventScroll: true });
  }, [hash, key]);
  return (
    <div className="page narrow guide-page">
      <h1 className="page-title">Guide</h1>
      <p className="guide-lead">How NULLRADIX works, from an idea to merged code.</p>
      <nav className="guide-nav" aria-label="Sections of the guide">
        <ul>
          {SECTIONS.map(({ id, title }) => (
            <li key={id}>
              <Link to={{ hash: id }}>{title}</Link>
            </li>
          ))}
        </ul>
      </nav>
      {SECTIONS.map((section) => (
        <Section key={section.id} section={section} />
      ))}
    </div>
  );
}
