import { useState, type KeyboardEvent, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { formatTotal } from '../money';
import { ticksTo, type Bar } from './over-time';

/** How many bars have their time written under them. */
const NAMED = 8;
/** An amount beside a line: `$150`, without cents that say nothing. */
const round = (usd: number) => formatTotal(usd).replace(/\.00$/, '');

const said = (b: Bar) => `${b.label}: ${b.requests.toLocaleString()} request${b.requests === 1 ? '' : 's'}, ${b.failed.toLocaleString()} failed, ${formatTotal(b.cost)}`;

/**
 * Requests and what they cost, over time: two charts above one another, since the two are counted in different things.
 * A bar says its figures under the pointer and to the keyboard's arrows, and leads to what was asked for then.
 */
export default function OverTime({ bars, to }: { bars: readonly Bar[]; to: (bar: Bar) => string }) {
  const [at, setAt] = useState<number | null>(null);
  const current = at ?? bars.length - 1;
  const every = Math.ceil(bars.length / NAMED);

  const move = (e: KeyboardEvent<HTMLElement>) => {
    const next = { ArrowLeft: current - 1, ArrowRight: current + 1, Home: 0, End: bars.length - 1 }[e.key];
    if (next === undefined || !bars[next]) return;
    e.preventDefault();
    e.currentTarget.querySelectorAll<HTMLElement>('a')[next].focus();
  };

  const plot = (title: string, name: 'requests' | 'cost', ticks: number[], format: (n: number) => string, fills: (b: Bar) => ReactNode, legend?: ReactNode) => (
    <div className="plot">
      <div className="plot-head"><h4>{title}</h4>{legend}</div>
      <div className="plot-body">
        <div className="plot-ticks" aria-hidden>{ticks.map(t => <span key={t} style={{ bottom: `${(t / (ticks.at(-1) || 1)) * 100}%` }}>{format(t)}</span>)}</div>
        <div className={`plot-bars plot-${name}`} data-testid={`over-time-${name}`} onKeyDown={move}>
          {bars.map((b, i) => (
            // One stop for the Tab key: the arrows go from bar to bar. The second chart has the same links as the first.
            <Link key={b.from} to={to(b)} className={i === at ? 'plot-slot on' : 'plot-slot'} aria-label={said(b)} aria-hidden={name === 'cost'} tabIndex={name === 'requests' && i === current ? 0 : -1}
              onPointerEnter={() => setAt(i)} onFocus={() => setAt(i)}>
              {fills(b)}
            </Link>
          ))}
        </div>
      </div>
    </div>
  );
  const fill = (value: number, top: number, kind: string) => value > 0 && <i className={`bar bar-${kind}`} style={{ height: `${Math.min(100, (value / top) * 100)}%` }} />;
  const [counts, sums] = [ticksTo(Math.max(...bars.map(b => b.requests)), true), ticksTo(Math.max(...bars.map(b => b.cost)))];
  const shown = at === null ? undefined : bars[at];
  const across = at === null ? 0 : ((at + 0.5) / bars.length) * 100;

  return (
    <div className="over-time" onPointerLeave={() => setAt(null)} onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget)) setAt(null); }}>
      {plot('Requests', 'requests', counts, n => n.toLocaleString(), b => <>{fill(b.failed, counts.at(-1)!, 'failed')}{fill(b.requests - b.failed, counts.at(-1)!, 'done')}</>, (
        <ul className="legend"><li><i className="bar-done" />completed, or still running</li><li><i className="bar-failed" />failed</li></ul>
      ))}
      {plot('Cost', 'cost', sums, round, b => fill(b.cost, sums.at(-1)!, 'cost'))}
      <div className="plot-axis" aria-hidden>
        {bars.map((b, i) => <span key={b.from}>{(bars.length - 1 - i) % every === 0 && <em>{b.label.split(' – ')[0]}</em>}</span>)}
      </div>
      {shown && (
        <div className="plot-tip-line" aria-hidden>
          <div className="plot-tip" style={{ left: `${across}%`, transform: `translateX(-${across}%)` }}>
            <div className="mg-muted">{shown.label}</div>
            <div><strong>{shown.requests.toLocaleString()}</strong> request{shown.requests === 1 ? '' : 's'}</div>
            <div><strong>{shown.failed.toLocaleString()}</strong> failed</div>
            <div><strong>{formatTotal(shown.cost)}</strong></div>
          </div>
        </div>
      )}
    </div>
  );
}
