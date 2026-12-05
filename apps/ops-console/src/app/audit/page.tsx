import type { Metadata } from 'next';

import { AuditLog } from '@/components/audit-log';

export const metadata: Metadata = { title: 'Audit log' };

export default async function AuditPage({ searchParams }: { searchParams: Promise<{ station?: string | string[] }> }) {
  const { station } = await searchParams;
  return <AuditLog initialStation={typeof station === 'string' ? station : ''} />;
}
