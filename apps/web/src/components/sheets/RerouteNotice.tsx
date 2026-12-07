import { TriangleAlert } from 'lucide-react';
import { formatStr, useT } from '../../i18n/index.ts';
import { useRerouteInfo, type ActiveRoute } from '../../state/derived.ts';

/**
 * "EV-A is out of service — rerouted via EV-B." Shown in the planner and during guidance.
 * Always the amber warning tone: an outage changed the plan, which is never a success message.
 */
export function RerouteNotice({ active }: { active: ActiveRoute }) {
  const { lang } = useT();
  const info = useRerouteInfo(active);
  if (!info) return null;
  const text = info.via
    ? formatStr('rerouteNoticeVia', lang, { blocked: info.blockedId, via: info.via })
    : formatStr('rerouteNoticeAlt', lang, { blocked: info.blockedId });
  return (
    <div className="sn-notice sn-notice--warn" role="status">
      <TriangleAlert size={20} strokeWidth={2.3} aria-hidden />
      <b>{text}</b>
    </div>
  );
}
