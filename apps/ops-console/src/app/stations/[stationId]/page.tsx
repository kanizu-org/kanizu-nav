import type { Metadata } from 'next';

import { StationWorkspace } from '@/components/station-workspace';

export const metadata: Metadata = { title: 'Alignment & overrides' };

export default async function StationPage({ params }: { params: Promise<{ stationId: string }> }) {
  const { stationId } = await params;
  return <StationWorkspace stationId={decodeURIComponent(stationId)} />;
}
