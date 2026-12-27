import { useEffect, useState } from 'react';
import { tookText } from '../dates';

/** From when on it counts: what comes at once needs no clock. */
const FROM_MS = 3000;

/** How long something has been under way since this was drawn: it goes on, though nobody says how far it is. A screen reader isn't told every second. */
export default function Elapsed() {
  const [began] = useState(() => Date.now());
  const [now, setNow] = useState(began);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  const seconds = Math.floor((now - began) / 1000);
  if (now - began < FROM_MS) return null;
  return <span aria-hidden="true"> · {seconds < 60 ? `${seconds} s` : tookText(seconds * 1000)}</span>;
}
