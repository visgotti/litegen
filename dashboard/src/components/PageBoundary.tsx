import { Component, type ReactNode } from 'react';
import PageHead from './PageHead';

/** A page that can't be loaded or drawn says so, with the menu still beside it: without this the whole dashboard would go blank. */
export default class PageBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div role="alert" data-testid="page-failed">
        <PageHead about="This page could not be shown. Nothing you saved is lost. Load it again, and if it says the same, tell whoever runs this gateway what the browser’s console says." />
        <button type="button" className="btn btn-primary" onClick={() => window.location.reload()}>Load again</button>
      </div>
    );
  }
}
