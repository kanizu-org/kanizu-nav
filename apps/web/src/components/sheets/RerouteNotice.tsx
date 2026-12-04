import { TriangleAlert } from 'lucide-react';
import { useT } from '../../i18n/index.ts';
import { useRerouteInfo, type ActiveRoute } from '../../state/derived.ts';

/** "EV-A is out of service — rerouted via EV-B." Shown in the planner and during guidance. */
export function RerouteNotice({ active }: { active: ActiveRoute }) {
  const { locale } = useT();
  const info = useRerouteInfo(active);
  if (!info) return null;
  const text =
    locale === 'ja'
      ? `${info.blockedId} が運転休止中のため、${info.via ? `${info.via} 経由の` : '別の'}経路に変更しました。`
      : `${info.blockedId} is out of service — rerouted${info.via ? ` via ${info.via}` : ''}.`;
  return (
    <div className={`sn-notice ${active.tone === 'stepfree' ? 'sn-notice--stepfree' : 'sn-notice--info'}`} role="status">
      <TriangleAlert size={20} strokeWidth={2.3} aria-hidden />
      <b>{text}</b>
    </div>
  );
}
