/**
 * Renders any BUI component by `type` (bui/docs/server-driven-ui.md §4.2), with the §9 fallback rules:
 * an unknown type (or an island this app does not implement) renders its `fallback`, else a small
 * "update the app" placeholder — never a crash.
 */
import { Fragment, type ReactNode } from 'react';
import { COMPONENT_TYPES, UPDATE_TO_SEE, isObject, type Component } from '../protocol/types';
import { useBuiEnv } from './context';
import {
  AvatarNode,
  BadgeNode,
  BannerNode,
  CoinAmountNode,
  DayChartNode,
  MeterNode,
  TranscriptNode,
  ColourSwatchNode,
  EmptyStateNode,
  ImageNode,
  KeyValueNode,
  ProgressNode,
  RichTextNode,
  SquaresNode,
  StatsNode,
  TextNode,
} from './content';
import { EmbedNode } from './embed';
import { PicturesNode } from './pictures';
import { ChoiceNode, HiddenNode, StepperNode, TextInputNode, ToggleNode } from './inputs';
import { ButtonNode, FormNode, IconButtonNode, LinkNode, MenuNode } from './interactive';
import {
  CardNode,
  DividerNode,
  ListNode,
  RowNode,
  SectionNode,
  SpacerNode,
  StackNode,
} from './layout';

export function UpdatePlaceholder() {
  return (
    <p className="rounded-md border border-dashed px-3 py-2 text-xs text-muted-foreground">
      {UPDATE_TO_SEE}
    </p>
  );
}

function Fallback({ node }: { node: Record<string, unknown> }) {
  return isObject(node.fallback) ? <BuiNode node={node.fallback} /> : <UpdatePlaceholder />;
}

export function BuiNode({ node }: { node: unknown }): ReactNode {
  const { islands } = useBuiEnv();
  if (!isObject(node) || typeof node.type !== 'string') return null;
  if (!COMPONENT_TYPES.has(node.type)) return <Fallback node={node} />;
  const c = node as unknown as Component;
  switch (c.type) {
    case 'vstack':
    case 'hstack':
      return <StackNode node={c} />;
    case 'section':
      return <SectionNode node={c} />;
    case 'list':
      return <ListNode node={c} />;
    case 'row':
      return <RowNode node={c} />;
    case 'spacer':
      return <SpacerNode />;
    case 'divider':
      return <DividerNode />;
    case 'card':
      return <CardNode node={c} />;
    case 'text':
      return <TextNode node={c} />;
    case 'rich_text':
      return <RichTextNode node={c} />;
    case 'image':
      return <ImageNode node={c} />;
    case 'badge':
      return <BadgeNode node={c} />;
    case 'avatar':
      return <AvatarNode node={c} />;
    case 'key_value':
      return <KeyValueNode node={c} />;
    case 'coin_amount':
      return <CoinAmountNode node={c} />;
    case 'colour_swatch':
      return <ColourSwatchNode node={c} />;
    case 'empty_state':
      return <EmptyStateNode node={c} />;
    case 'banner':
      return <BannerNode node={c} />;
    case 'text_field':
    case 'text_area':
      return <TextInputNode node={c} />;
    case 'choice':
      return <ChoiceNode node={c} shows={(nodes) => <BuiChildren nodes={nodes} />} />;
    case 'toggle':
      return <ToggleNode node={c} />;
    case 'stepper':
      return <StepperNode node={c} />;
    case 'hidden':
      return <HiddenNode node={c} />;
    case 'button':
      return <ButtonNode node={c} />;
    case 'icon_button':
      return <IconButtonNode node={c} />;
    case 'link':
      return <LinkNode node={c} />;
    case 'form':
      return <FormNode node={c} />;
    case 'menu':
      return <MenuNode node={c} />;
    case 'embed':
      return <EmbedNode node={c} />;
    case 'progress':
      return <ProgressNode node={c} />;
    case 'squares':
      return <SquaresNode node={c} />;
    case 'stats':
      return <StatsNode node={c} />;
    case 'day_chart':
      return <DayChartNode node={c} />;
    case 'meter':
      return <MeterNode node={c} />;
    case 'transcript':
      return <TranscriptNode node={c} />;
    case 'pictures':
      return <PicturesNode node={c} />;
    case 'native': {
      const Island = islands[c.island];
      if (!Island) return <BuiNode node={c.fallback} />;
      return <Island props={c.props as never} node={c} />;
    }
  }
}

/** A list of components; non-objects are skipped. */
export function BuiChildren({ nodes }: { nodes: unknown }): ReactNode {
  if (!Array.isArray(nodes)) return null;
  return nodes.map((n: unknown, i) => (
    <Fragment key={isObject(n) && typeof n.id === 'string' ? `id:${n.id}` : i}>
      <BuiNode node={n} />
    </Fragment>
  ));
}
