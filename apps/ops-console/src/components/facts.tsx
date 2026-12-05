'use client';

import type { Fact } from '@/lib/audit-describe';

import { Fig } from './ui';

/** One audit fact, set in the face its kind calls for. */
export function FactValue({ fact }: { fact: Fact }) {
  if (fact.kind === 'fig') return <Fig>{fact.value}</Fig>;
  if (fact.kind === 'id') return <code>{fact.value}</code>;
  return <>{fact.value}</>;
}
