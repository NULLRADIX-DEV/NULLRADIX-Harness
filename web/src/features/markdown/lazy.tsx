import { Suspense, lazy, type ComponentProps, type ReactNode } from 'react';

// marked, DOMPurify and Mermaid load with the first ticket text, not with the board.
const View = lazy(() =>
  import('./MarkdownView').then((module) => ({ default: module.MarkdownView })),
);
const Editor = lazy(() =>
  import('./MarkdownEditor').then((module) => ({ default: module.MarkdownEditor })),
);
const Diagram = lazy(() =>
  import('./MermaidBlock').then((module) => ({ default: module.MermaidBlock })),
);

function Loading({ children }: { children: ReactNode }) {
  return <Suspense fallback={<p className="muted">Loading...</p>}>{children}</Suspense>;
}

export function MarkdownView(props: ComponentProps<typeof View>) {
  return (
    <Loading>
      <View {...props} />
    </Loading>
  );
}

export function MarkdownEditor(props: ComponentProps<typeof Editor>) {
  return (
    <Loading>
      <Editor {...props} />
    </Loading>
  );
}

export function MermaidBlock(props: ComponentProps<typeof Diagram>) {
  return (
    <Loading>
      <Diagram {...props} />
    </Loading>
  );
}
