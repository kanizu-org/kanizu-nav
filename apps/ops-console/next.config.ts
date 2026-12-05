import type { NextConfig } from 'next';

const config: NextConfig = {
  reactStrictMode: true,
  // The console is one of several apps in the repository; trace from here.
  outputFileTracingRoot: import.meta.dirname,
  // The console issues outage overrides: no page of it may be framed (clickjacking).
  async headers() {
    return [
      {
        source: '/:path*',
        headers: [
          { key: 'X-Frame-Options', value: 'DENY' },
          { key: 'Content-Security-Policy', value: "frame-ancestors 'none'" },
          { key: 'X-Content-Type-Options', value: 'nosniff' },
        ],
      },
    ];
  },
};

export default config;
