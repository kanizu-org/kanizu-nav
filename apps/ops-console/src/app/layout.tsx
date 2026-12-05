import type { Metadata } from 'next';
import type { ReactNode } from 'react';

import '@fontsource/m-plus-2/400.css';
import '@fontsource/m-plus-2/500.css';
import '@fontsource/m-plus-2/700.css';
import '@fontsource/barlow/latin-600.css';
import '@fontsource/barlow/latin-700.css';
import '@fontsource/ibm-plex-mono/latin-400.css';
import '@fontsource/ibm-plex-mono/latin-500.css';
import '@fontsource/ibm-plex-mono/latin-600.css';
import '@/styles/tokens.css';
import '@/styles/ops.css';

import { Shell } from '@/components/shell';

export const metadata: Metadata = {
  title: { default: 'Sta.Navi Ops Console', template: '%s · Sta.Navi Ops Console' },
  description: 'Station rollouts, Helmert alignment, emergency facility overrides and the audit log for nav-gateway.',
  robots: { index: false, follow: false },
};

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="en">
      <body>
        <Shell>{children}</Shell>
      </body>
    </html>
  );
}
