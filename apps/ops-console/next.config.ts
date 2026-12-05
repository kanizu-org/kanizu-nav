import type { NextConfig } from 'next';

const config: NextConfig = {
  reactStrictMode: true,
  // The console is one of several apps in the repository; trace from here.
  outputFileTracingRoot: import.meta.dirname,
};

export default config;
