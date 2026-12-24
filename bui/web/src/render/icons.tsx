/** BUI's shared icon set (bui/docs/server-driven-ui.md §4.2) in Baldosa's own drawings (docs/baldosa-logo). */
import { BaldosaIcon, isBaldosaIcon, type BaldosaIconName } from './baldosa-icons';
import type { SVGProps } from 'react';

/** Whether `name` is an icon this client knows (an unknown icon renders nothing, §9). */
export function knownIcon(name: unknown): name is BaldosaIconName {
  return isBaldosaIcon(name);
}

export function BuiIcon({
  icon,
  ...props
}: { icon: unknown; size?: number | string } & SVGProps<SVGSVGElement>) {
  return knownIcon(icon) ? <BaldosaIcon icon={icon} {...props} /> : null;
}
