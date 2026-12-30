/**
 * @ehsandar/bui — BUI for the web (ADR-0020): the app shell, the BUI renderer on shadcn/ui, and the
 * protocol client. shadcn components are imported from `@ehsandar/bui/components/ui/<name>`.
 */
export { createApp, BuiApp, type AppConfig, type NavItem } from './shell/app';
export { inApp, inward, mountOf, outward, type Mount } from './shell/mounts';
export {
  createAdminApp,
  AdminApp,
  type AdminConfig,
  type RegisteredApp,
  type Section as AdminSection,
} from './admin/admin';
export { BuiScreen, type BuiScreenProps } from './render/screen';
export { BuiNode, BuiChildren, UpdatePlaceholder } from './render/node';
export {
  BuiEnvProvider,
  useAction,
  useBuiEnv,
  useField,
  useForm,
  useTheme,
  type BuiEnv,
  type IslandProps,
  type IslandRegistry,
} from './render/context';
export type { BuiHost, FormScope, ScreenScope } from './render/host';
export { runAction, applyResult } from './render/actions';
export { EditorIsland } from './render/editor';
export { BuiIcon, knownIcon } from './render/icons';
export { ApiClient, HttpError, DocumentError, isRoute } from './protocol/api';
export { endSession, forgetSession, webFetch } from './protocol/session';
export { Stats } from './protocol/stats';
export * from './protocol/types';

// Pieces for apps that build their own shell (Baldosa: the wall with a panel over it).
export { BrandMark } from './shell/brand';
export { useConfirm } from './shell/confirm';
export {
  UnreadPoller,
  unreadLabel,
  useUnread,
  type InboxOptions,
  type Unread,
  type UnreadPollerOptions,
} from './shell/inbox';
export { showToast } from './shell/toast';
export { themeCss, useThemeStyle } from './shell/theme';
export { normaliseBase, stripBase, withBase } from './shell/base-path';
export { Toaster } from './components/ui/sonner';
export { BuiAvatar, DisplayValue } from './render/values';
export { FormStore, useFormBusy } from './render/context';
export {
  formatCoins,
  formatDateTime,
  formatInteger,
  formatNumber,
  initials,
  safeColour,
  urlHost,
} from './protocol/format';
export { allowedUrl, safeMediaUrl } from './protocol/media';
export { checkChoice, checkStepper, checkText, codePointLength } from './protocol/validate';
export type { BuiDocument, Detent, GridZoom } from './gen/bui';
