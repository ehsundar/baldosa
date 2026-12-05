/**
 * @ehsandar/bui — BUI for the web (ADR-0020): the app shell, the BUI renderer on shadcn/ui, and the
 * protocol client. shadcn components are imported from `@ehsandar/bui/components/ui/<name>`.
 */
export { createApp, BuiApp, type AppConfig, type NavItem } from './shell/app';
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
export { BuiIcon, knownIcon } from './render/icons';
export { ApiClient, HttpError, DocumentError, isRoute } from './protocol/api';
export * from './protocol/types';
