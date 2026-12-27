import { Component, type ReactNode } from 'react';

/** A page that can't be loaded or drawn says so, with the menu still beside it: without this the whole dashboard would go blank. */
export default class PageBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div className="card" role="alert" data-testid="page-failed">
        <h2 className="page-title">This page could not be shown</h2>
        <p className="mg-hint">Nothing you saved is lost. Load it again, and if it says the same, tell whoever runs this gateway what the browser&apos;s console says.</p>
        <button type="button" className="btn btn-primary" onClick={() => window.location.reload()}>Load again</button>
      </div>
    );
  }
}
