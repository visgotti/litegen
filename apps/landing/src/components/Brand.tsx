import { siteConfig } from '@/config/site';
import styles from './Brand.module.css';

// Mirror next.config's basePath so the logo resolves under a subpath deploy.
const BASE = process.env.NEXT_PUBLIC_BASE_PATH?.trim().replace(/\/$/, '') || '';

/** The logo and the name, as the bar of every page begins. The link around it is the page's. */
export function Brand() {
  return (
    <span className={styles.brand}>
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img className={styles.mark} src={`${BASE}/logos/litegen-logo.png`} width={34} height={27} alt="" decoding="async" />
      <span className={styles.wordmark}>{siteConfig.name}</span>
    </span>
  );
}
