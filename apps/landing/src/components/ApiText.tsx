import { siteConfig } from '@/config/site';
import { blocksOf, piecesOf, type Piece } from '@/lib/markup';
import styles from './ApiText.module.css';

function draw(pieces: Piece[]) {
  return pieces.map(({ kind, text }, i) => {
    if (kind === 'code') return <code key={i} className={styles.code}>{text}</code>;
    if (kind === 'strong') return <strong key={i}>{text}</strong>;
    if (kind === 'em') return <em key={i}>{text}</em>;
    if (kind === 'guide') {
      return (
        <a key={i} className={styles.guide} href={siteConfig.fileUrl(text)} target="_blank" rel="noreferrer">
          {text}
        </a>
      );
    }
    return text;
  });
}

/** A text of the API document or of the catalog, its marks drawn instead of shown. */
export function ApiText({ text, className }: { text: string; className?: string }) {
  return (
    <div className={`${styles.text} ${className ?? ''}`}>
      {blocksOf(text).map((block, i) =>
        block.kind === 'p' ? (
          <p key={i}>{draw(block.pieces)}</p>
        ) : (
          <ul key={i}>
            {block.items.map((item, j) => (
              <li key={j}>{draw(item)}</li>
            ))}
          </ul>
        ),
      )}
    </div>
  );
}

/** The same for a single line, inside whatever holds it. A link would be one within a button there, so a guide is only named. */
export function ApiLine({ text }: { text: string }) {
  return <>{draw(piecesOf(text).map((piece) => (piece.kind === 'guide' ? { ...piece, kind: 'text' as const } : piece)))}</>;
}
