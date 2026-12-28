// Keeps a failure inside the lazily loaded 3D viewer from taking the
// dashboard down. The dashboard has no error boundary of its own, so a
// rejected lazy import would unmount the whole app. The usual cause is a tab
// left open across a deploy: the old chunk names are deleted, and the server
// answers them with index.html. The mesh stays downloadable.
import { Component, type ReactNode } from 'react';
import FileLink from './FileLink';

interface Props {
  /** The mesh, still downloadable when the viewer is not. */
  mesh?: { url: string; format?: string };
  /** The viewer's test ID; the fallback's is `${testId}-fallback`. */
  testId?: string;
  children: ReactNode;
}

export default class ViewerBoundary extends Component<Props, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    const { mesh, testId } = this.props;
    return (
      <div
        role="alert"
        data-testid={testId ? `${testId}-fallback` : undefined}
        data-reason="import"
        className="stage"
      >
        <span>The 3D viewer could not be loaded. Reload the page to try again.</span>
        {mesh && (
          <FileLink url={mesh.url} name={`mesh.${mesh.format?.toLowerCase() || 'glb'}`} testid={testId && `${testId}-fallback-link`}>Download mesh</FileLink>
        )}
      </div>
    );
  }
}
