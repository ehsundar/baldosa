/** BUI toasts (`ActionResult.toast`, notices) through sonner (shadcn's Sonner). */
import { toast as sonner } from 'sonner';
import { TOAST_KIND } from '../render/styles';
import { TONES, enumOr, type Toast } from '../protocol/types';

export function showToast(t: Toast): void {
  sonner[TOAST_KIND[enumOr(t.tone, TONES, 'neutral')]](t.text);
}
