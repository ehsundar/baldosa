/**
 * Registers every BUI element: one custom element per BUI 1.0 component (29, including `native`),
 * plus `<bui-screen>` and the §9 placeholder.
 */
import {
  BuiAvatar,
  BuiBadge,
  BuiBanner,
  BuiCoinAmount,
  BuiColourSwatch,
  BuiEmptyState,
  BuiImage,
  BuiKeyValue,
  BuiRichText,
  BuiText,
} from './elements/content';
import {
  BuiChoice,
  BuiForm,
  BuiHidden,
  BuiStepper,
  BuiTextArea,
  BuiTextField,
  BuiToggle,
} from './elements/inputs';
import {
  BuiButton,
  BuiIconButton,
  BuiLink,
  BuiNative,
  BuiPlaceholder,
} from './elements/interactive';
import {
  BuiCard,
  BuiDivider,
  BuiHstack,
  BuiList,
  BuiRow,
  BuiSection,
  BuiSpacer,
  BuiVstack,
} from './elements/layout';
import { BuiScreen } from './screen';

/** Tag name per BUI component type. */
export const ELEMENTS = {
  vstack: ['bui-vstack', BuiVstack],
  hstack: ['bui-hstack', BuiHstack],
  section: ['bui-section', BuiSection],
  list: ['bui-list', BuiList],
  row: ['bui-row', BuiRow],
  spacer: ['bui-spacer', BuiSpacer],
  divider: ['bui-divider', BuiDivider],
  card: ['bui-card', BuiCard],
  text: ['bui-text', BuiText],
  rich_text: ['bui-rich-text', BuiRichText],
  image: ['bui-image', BuiImage],
  badge: ['bui-badge', BuiBadge],
  avatar: ['bui-avatar', BuiAvatar],
  key_value: ['bui-key-value', BuiKeyValue],
  coin_amount: ['bui-coin-amount', BuiCoinAmount],
  colour_swatch: ['bui-colour-swatch', BuiColourSwatch],
  empty_state: ['bui-empty-state', BuiEmptyState],
  banner: ['bui-banner', BuiBanner],
  text_field: ['bui-text-field', BuiTextField],
  text_area: ['bui-text-area', BuiTextArea],
  choice: ['bui-choice', BuiChoice],
  toggle: ['bui-toggle', BuiToggle],
  stepper: ['bui-stepper', BuiStepper],
  hidden: ['bui-hidden', BuiHidden],
  button: ['bui-button', BuiButton],
  icon_button: ['bui-icon-button', BuiIconButton],
  link: ['bui-link', BuiLink],
  form: ['bui-form', BuiForm],
  native: ['bui-native', BuiNative],
} as const;

const EXTRA = [
  ['bui-screen', BuiScreen],
  ['bui-placeholder', BuiPlaceholder],
] as const;

for (const [tag, ctor] of [...Object.values(ELEMENTS), ...EXTRA]) {
  if (!customElements.get(tag)) customElements.define(tag, ctor);
}

export { BuiScreen };
