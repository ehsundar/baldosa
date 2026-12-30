/**
 * Interactive components (bui/docs/server-driven-ui.md §4.2): `button`, `icon_button`, `link`, `form`.
 */
import type { SyntheticEvent } from 'react';
import { Button } from '../components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '../components/ui/dropdown-menu';
import { Loading } from '../components/ui/loading';
import { LOADING_AFTER_MS, useLate } from '../hooks/use-late';
import {
  BUTTON_STYLES,
  enumOr,
  isObject,
  str,
  type ComponentOf,
  type Confirm,
} from '../protocol/types';
import { FormProvider, useAction, useBuiEnv, useFormBusy, useFormStore } from './context';
import { BannerNode } from './content';
import { BuiIcon, knownIcon } from './icons';
import { BuiChildren } from './node';
import { BUTTON_VARIANT } from './styles';

/** Runs `action`, asking first when the component has a `confirm`. */
function useConfirmedAction(
  confirm: Confirm | null | undefined,
): [(action: unknown) => void, boolean] {
  const { host } = useBuiEnv();
  const [run, busy] = useAction();
  const go = (action: unknown) => {
    void (async () => {
      if (isObject(confirm) && !(await host.confirm(confirm))) return;
      await run(action);
    })();
  };
  return [go, busy];
}

/** A screen's button is large; `size` makes the one inside a note smaller. */
export function ButtonNode({
  node,
  size,
}: {
  node: ComponentOf<'button'>;
  size?: 'default' | 'lg';
}) {
  const [go, busy] = useConfirmedAction(node.confirm);
  const style = enumOr(node.style, BUTTON_STYLES, 'secondary');
  // A submit button inside its form also waits while that form is submitting from elsewhere (Return).
  const formBusy = useFormBusy() && isObject(node.action) && node.action.type === 'submit';
  const waiting = busy || formBusy;
  // A quick answer changes nothing on the button; a second press does nothing either way.
  const late = useLate(waiting, LOADING_AFTER_MS);
  return (
    <Button
      type="button"
      variant={BUTTON_VARIANT[style]}
      size={size ?? (style === 'plain' ? 'default' : 'lg')}
      data-style={style}
      disabled={node.disabled === true || late}
      aria-label={node.a11y_label ?? undefined}
      aria-busy={(busy && late) || undefined}
      onClick={() => {
        if (!waiting) go(node.action);
      }}
    >
      {knownIcon(node.icon) ? <BuiIcon icon={node.icon} /> : null}
      {str(node.label)}
      {busy && late && <Loading />}
    </Button>
  );
}

export function IconButtonNode({ node }: { node: ComponentOf<'icon_button'> }) {
  const [go, busy] = useConfirmedAction(node.confirm);
  const label = str(node.label);
  const icon = knownIcon(node.icon);
  return (
    <Button
      type="button"
      variant="secondary"
      size={icon ? 'icon' : 'default'}
      aria-label={label}
      title={label}
      disabled={node.disabled === true || busy}
      onClick={() => {
        go(node.action);
      }}
    >
      {icon ? <BuiIcon icon={node.icon} /> : label}
    </Button>
  );
}

export function LinkNode({ node }: { node: ComponentOf<'link'> }) {
  const [run] = useAction();
  return (
    <button
      type="button"
      data-bui-link=""
      className="inline cursor-pointer self-start text-body text-brand underline-offset-4 hover:underline"
      aria-label={node.a11y_label ?? undefined}
      onClick={() => void run(node.action)}
    >
      {str(node.label)}
    </button>
  );
}

/** Whether an input anywhere under `nodes` must be filled in. */
function hasRequired(nodes: unknown): boolean {
  return (
    Array.isArray(nodes) &&
    nodes.some(
      (n) =>
        isObject(n) &&
        (n.required === true ||
          (isObject(n.props) && n.props.required === true) ||
          hasRequired(n.children)),
    )
  );
}

export function FormNode({ node }: { node: ComponentOf<'form'> }) {
  const { store, busy, banner, generation } = useFormStore(
    typeof node.id === 'string' ? node.id : null,
  );
  return (
    <FormProvider store={store} busy={busy} marksOptional={hasRequired(node.children)}>
      <FormBody node={node} busy={busy}>
        {banner && <BannerNode node={banner} />}
        <BuiChildren key={generation} nodes={node.children} />
      </FormBody>
    </FormProvider>
  );
}

function FormBody({
  node,
  busy,
  children,
}: {
  node: ComponentOf<'form'>;
  busy: boolean;
  children: React.ReactNode;
}) {
  const [run] = useAction();
  const onSubmit = (e: SyntheticEvent) => {
    e.preventDefault();
    // Implicit submission (Return) runs the form's `submit` action, if it has one.
    if (!busy && isObject(node.submit)) void run(node.submit);
  };
  return (
    <form
      noValidate
      className="flex flex-col gap-4"
      aria-busy={busy || undefined}
      onSubmit={onSubmit}
    >
      {children}
      {/* Lets Return submit forms that have no submit button of their own. */}
      <button type="submit" hidden tabIndex={-1} aria-hidden="true" />
    </form>
  );
}

type MenuItemData = ComponentOf<'menu'>['items'][number];

function MenuEntry({ item }: { item: MenuItemData }) {
  const [go] = useConfirmedAction(item.confirm);
  return (
    <DropdownMenuItem
      variant={item.destructive === true ? 'destructive' : 'default'}
      onSelect={() => {
        go(item.action);
      }}
    >
      {knownIcon(item.icon) ? <BuiIcon icon={item.icon} /> : null}
      <span className="flex-1">{str(item.label)}</span>
      {item.checked === true && <BuiIcon icon="check" aria-label="Selected" />}
    </DropdownMenuItem>
  );
}

/** `menu` (BUI 1.1): an icon button opening a dropdown of actions. */
export function MenuNode({ node }: { node: ComponentOf<'menu'> }) {
  const label = str(node.label);
  const icon = knownIcon(node.icon) ? node.icon : 'more';
  const items = Array.isArray(node.items) ? node.items : [];
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button type="button" variant="secondary" size="icon" aria-label={label} title={label}>
          <BuiIcon icon={icon} />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-48">
        {items.map((item, i) => (
          <MenuEntry key={i} item={item} />
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
