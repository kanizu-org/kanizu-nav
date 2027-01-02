import { MotionConfig } from 'motion/react';
import type { ComponentProps } from 'react';
import { FloorRail } from './FloorRail.tsx';
import { MapCluster, MapControls } from './MapControls.tsx';

/** The map controls that animate with Motion. They only appear over an open station, so Motion loads with them. */
export function PhoneFloorRail() {
  return (
    <MotionConfig reducedMotion="user">
      <FloorRail />
    </MotionConfig>
  );
}

export function DesktopMapCluster() {
  return (
    <MotionConfig reducedMotion="user">
      <MapCluster />
    </MotionConfig>
  );
}

export function PhoneMapControls(props: ComponentProps<typeof MapControls>) {
  return (
    <MotionConfig reducedMotion="user">
      <MapControls {...props} />
    </MotionConfig>
  );
}
