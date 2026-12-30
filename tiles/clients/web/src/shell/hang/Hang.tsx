/**
 * What {@link HangFlow} shows over the wall: the free tile, framing, the picture in its place, signing in
 * and sending (ADR-0063), and the card that brings an unfinished one back. A sheet as tall as its content
 * on a phone, the panel at the right on a wide window.
 */
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { BuiIcon } from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';
import { Field, FieldError, FieldLabel } from '@ehsandar/bui/components/ui/field';
import { Input } from '@ehsandar/bui/components/ui/input';
import { WaitingFor } from '@ehsandar/bui/components/ui/loading';
import { Progress } from '@ehsandar/bui/components/ui/progress';
import { SheetGrabber, sheetMotion } from '@ehsandar/bui/components/ui/sheet';
import { useSheetDrag } from '@ehsandar/bui/hooks/use-sheet-drag';
import { useClosing } from '@ehsandar/bui/hooks/use-closing';
import { cn } from '@ehsandar/bui/lib/utils';
import { GoogleMark } from '../../islands/GoogleMark';
import { CropStage } from '../../islands/media/CropStage';
import type { ClientConfig } from '../../config';
import type { Tile } from '../../grid/math';
import { PANEL_CLASS, useCovers, type ReportCover } from '../covers';
import type { Draft } from './draft';
import { problemText, type HangFlow, type HangRules, type HangState, type Step } from './flow';

export interface HangProps {
  readonly state: HangState;
  readonly flow: HangFlow;
  readonly config: ClientConfig;
  readonly rules: HangRules;
  readonly signedIn: boolean;
  readonly wide: boolean;
  readonly report: ReportCover;
}

/** `Tile 12, −4`, with a real minus. */
export function tileName(tile: Tile): string {
  return `Tile ${tile.x}, ${tile.y}`.replaceAll('-', '−');
}

/** What a picture costs on a free tile, for this person. */
export function freeTileText(tile: Tile, config: ClientConfig, signedIn: boolean): string {
  const free = config.first_tile_free_days ?? 0;
  if (!signedIn && free > 0)
    return `${tileName(tile)}. Put your picture here for ${free} days. It costs nothing.`;
  const coins = config.pricing?.coins_per_day ?? 1;
  const price = coins === 1 ? 'One coin lights' : `${coins} coins light`;
  return `${tileName(tile)}. Put your picture here. ${price} it for one day.`;
}

export function Hang(props: HangProps) {
  const { state, flow, wide } = props;
  const step = state.step;
  // The state itself, so that the same step is the same item.
  const [shown] = useClosing(step && state.tile ? [state] : [], () => 'hang');
  const { step: at, tile } = shown?.item ?? state;
  useGiveFocusBack(step !== null);
  if (!shown || !at || !tile) return null;
  if (at.at === 'frame')
    return wide ? (
      <FrameInPlace key="frame" step={at} {...props} />
    ) : (
      <Frame key="frame" step={at} {...props} />
    );
  return (
    <>
      {at.at !== 'free' && at.at !== 'sending' && !wide && shown.open && (
        <Button
          variant="ghost"
          size="icon"
          aria-label={at.at === 'place' ? 'Back to framing' : 'Back'}
          className="fixed top-[calc(1rem+env(safe-area-inset-top))] left-4 z-20 bg-sidebar hover:bg-secondary"
          onClick={() => {
            flow.back();
          }}
        >
          <BuiIcon icon="back" />
        </Button>
      )}
      <HangSheet
        label={at.at === 'free' ? tileName(tile) : 'Put up a picture'}
        open={shown.open}
        wide={wide}
        report={props.report}
        onClose={() => {
          flow.close();
        }}
      >
        <StepBody key={at.at} step={at} tile={tile} {...props} />
      </HangSheet>
    </>
  );
}

/** Where the focus was before this opened, it is again afterwards. */
function useGiveFocusBack(open: boolean): void {
  const before = useRef<HTMLElement | null>(null);
  // A layout effect: the steps take the focus in their own effects, later.
  useLayoutEffect(() => {
    if (!open) return;
    before.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    return () => {
      if (before.current?.isConnected) before.current.focus({ preventScroll: true });
    };
  }, [open]);
}

/** The sheet these steps share. Each step takes the focus. */
export function HangSheet({
  label,
  open,
  wide,
  report,
  onClose,
  closeButton = wide,
  className,
  children,
}: {
  label: string;
  open: boolean;
  wide: boolean;
  report: ReportCover;
  /** Pulling it down, or its button. */
  onClose: () => void;
  closeButton?: boolean;
  className?: string;
  children: ReactNode;
}) {
  const [el, setEl] = useState<HTMLDivElement | null>(null);
  useCovers(open ? el : null, 'hang', wide ? 'right' : 'bottom', report);
  useSheetDrag(
    el,
    open && !wide
      ? {
          stops: (sheet) => [sheet.offsetHeight],
          onSettle: (index) => {
            if (index < 0) onClose();
          },
        }
      : null,
  );
  return (
    <div
      ref={setEl}
      role="dialog"
      aria-label={label}
      data-hang=""
      data-state={open ? 'open' : 'closed'}
      inert={!open}
      className={cn(
        'fixed z-20 flex flex-col bg-background shadow-lg',
        sheetMotion(wide ? 'right' : 'bottom'),
        wide
          ? PANEL_CLASS
          : 'inset-x-0 bottom-0 mx-auto max-h-[90%] rounded-t-sheet border-t pb-[env(safe-area-inset-bottom)] min-[600px]:max-w-120',
        className,
      )}
    >
      {!wide && <SheetGrabber />}
      <div
        data-sheet-scroll={wide ? 'side' : 'bottom'}
        className={cn(
          'relative flex min-h-0 flex-1 flex-col gap-4.5 overflow-y-auto',
          wide ? 'p-6' : 'px-5 pt-8 pb-5',
        )}
      >
        {closeButton && (
          <Button
            variant="secondary"
            size="icon"
            aria-label="Close"
            className="absolute top-5 right-5"
            onClick={onClose}
          >
            <BuiIcon icon="close" />
          </Button>
        )}
        {children}
      </div>
    </div>
  );
}

/** What this step is about, in the display face; takes the focus so that it is read out. */
export function Moment({ title, children }: { title: string; children?: ReactNode }) {
  const heading = useRef<HTMLHeadingElement | null>(null);
  useEffect(() => {
    heading.current?.focus({ preventScroll: true });
  }, []);
  return (
    <div className="flex flex-col gap-2">
      <h1
        ref={heading}
        tabIndex={-1}
        className="font-display text-moment font-semibold text-balance outline-none min-[900px]:pr-14"
      >
        {title}
      </h1>
      {children && (
        <p aria-live="polite" className="text-body text-muted-foreground">
          {children}
        </p>
      )}
    </div>
  );
}

function StepBody({
  step,
  tile,
  state,
  flow,
  config,
  rules,
  signedIn,
}: HangProps & { step: Exclude<Step, { at: 'frame' }>; tile: Tile }) {
  switch (step.at) {
    case 'free':
      return (
        <>
          <Moment title="This one’s free">{freeTileText(tile, config, signedIn)}</Moment>
          <div className="flex flex-col gap-2.5">
            <ChoosePicture flow={flow} config={config} label="Choose a picture" />
            <Button
              variant="quiet"
              onClick={() => {
                flow.another();
              }}
            >
              Show me another
            </Button>
          </div>
        </>
      );
    case 'problem': {
      const { title, text } = problemText(step.problem, rules);
      return (
        <>
          <Moment title={title}>{text}</Moment>
          <ChoosePicture flow={flow} config={config} label="Choose another" />
        </>
      );
    }
    case 'place':
      return <Place flow={flow} draft={state.draft} rules={rules} error={step.error} />;
    case 'sign_in':
      return <SignIn flow={flow} leaving={state.draft?.leftAt != null} />;
    case 'sending':
      return <Sending flow={flow} step={step} />;
  }
}

/** The device's own picker: camera, photos or files. */
function usePicker(flow: HangFlow, config: ClientConfig, label: string) {
  const input = useRef<HTMLInputElement | null>(null);
  const field = (
    <input
      ref={input}
      type="file"
      hidden
      aria-label={label}
      accept={config.limits.images.accepted_content_types.join(',')}
      onChange={(e) => {
        const file = e.target.files?.[0];
        e.target.value = '';
        if (file) void flow.choose(file);
      }}
    />
  );
  return { field, open: () => input.current?.click() };
}

function ChoosePicture({
  flow,
  config,
  label,
}: {
  flow: HangFlow;
  config: ClientConfig;
  label: string;
}) {
  const { field, open } = usePicker(flow, config, label);
  return (
    <>
      <Button size="lg" onClick={open}>
        <BuiIcon icon="image" />
        {label}
      </Button>
      {field}
    </>
  );
}

/** The picture under its square; what it does with a finger, the wheel or the keys, the flow is told. */
function Stage({
  step,
  flow,
  rules,
  className,
  bare = false,
}: {
  step: Extract<Step, { at: 'frame' }>;
  flow: HangFlow;
  rules: HangRules;
  className: string;
  bare?: boolean;
}) {
  return (
    <CropStage
      image={step.image}
      crop={step.crop}
      onCrop={(next) => {
        const now = flow.current.step;
        if (now?.at === 'frame') flow.frame(next(now.crop));
      }}
      minCropPx={rules.minCropPx}
      label="Your picture. Arrow keys move it, plus and minus make it larger and smaller."
      className={cn('w-full touch-none focus-ring-inset', className)}
      bare={bare}
    />
  );
}

/** A wide window: framing it, seeing it in its place and naming it are one step. The wall follows. */
function FrameInPlace({
  step,
  flow,
  config,
  rules,
  report,
}: HangProps & { step: Extract<Step, { at: 'frame' }> }) {
  const [busy, setBusy] = useState(false);
  const { name, field, settle } = useName(flow.nameSoFar, rules, step.error ?? null, flow);
  const picker = usePicker(flow, config, 'Change the picture');
  return (
    <HangSheet
      label="Put up a picture"
      open
      wide
      report={report}
      onClose={() => {
        flow.close();
      }}
    >
      <form
        className="flex flex-1 flex-col gap-4.5"
        onSubmit={(e) => {
          e.preventDefault();
          if (busy) return;
          settle();
          setBusy(true);
          void flow.putUpFramed(name).finally(() => {
            setBusy(false);
          });
        }}
      >
        <Moment title="Looks good there">Only you can see it so far.</Moment>
        <div className="relative">
          <Stage
            step={step}
            flow={flow}
            rules={rules}
            bare
            className="aspect-square cursor-grab rounded-card active:cursor-grabbing"
          />
          <div className="pointer-events-none absolute inset-x-3 bottom-3 flex justify-between *:pointer-events-auto">
            <Button variant="secondary" className="min-h-11 bg-sidebar" onClick={picker.open}>
              Change
            </Button>
            <Button
              variant="secondary"
              size="icon"
              aria-label="Turn the picture"
              title="Turn the picture"
              className="bg-sidebar"
              onClick={() => {
                flow.turnPicture();
              }}
            >
              <BuiIcon icon="refresh" />
            </Button>
          </div>
          {picker.field}
        </div>
        <p className="text-small text-muted-foreground">Drag it, or scroll to make it larger.</p>
        {field}
        <Button size="lg" type="submit" aria-busy={busy} className="mt-auto">
          Put it up
        </Button>
      </form>
    </HangSheet>
  );
}

/** A phone: the whole screen to frame it in. */
function Frame({ step, flow, rules }: HangProps & { step: Extract<Step, { at: 'frame' }> }) {
  const [busy, setBusy] = useState(false);
  const heading = useRef<HTMLHeadingElement | null>(null);
  useEffect(() => {
    heading.current?.focus({ preventScroll: true });
  }, []);
  const header = (
    <div className="flex items-center gap-3">
      <Button
        variant="secondary"
        size="icon"
        aria-label="Back"
        onClick={() => {
          flow.back();
        }}
      >
        <BuiIcon icon="back" />
      </Button>
      <h1
        ref={heading}
        tabIndex={-1}
        className="min-w-0 flex-1 text-center text-lg font-semibold outline-none"
      >
        Frame your picture
      </h1>
      <Button
        variant="secondary"
        size="icon"
        aria-label="Turn the picture"
        onClick={() => {
          flow.turnPicture();
        }}
      >
        <BuiIcon icon="refresh" />
      </Button>
    </div>
  );
  const footer = (
    <div className="flex flex-col gap-4.5">
      <p className="text-center text-small">Drag and pinch until it looks right.</p>
      <Button
        size="lg"
        aria-busy={busy}
        onClick={() => {
          if (busy) return;
          setBusy(true);
          void flow.see().finally(() => {
            setBusy(false);
          });
        }}
      >
        See it on the wall
      </Button>
    </div>
  );
  return (
    <div
      role="dialog"
      aria-modal="true"
      data-step="frame"
      aria-label="Frame your picture"
      className="fixed inset-0 z-30 flex flex-col gap-4 bg-sidebar pt-[calc(1rem+env(safe-area-inset-top))] pb-[calc(1.25rem+env(safe-area-inset-bottom))]"
    >
      <div className="px-4">{header}</div>
      <Stage step={step} flow={flow} rules={rules} className="min-h-0 flex-1" />
      <div className="px-5">{footer}</div>
    </div>
  );
}

/** What the picture is called, with how much of that fits; says what is missing until they type. */
function useName(initial: string, rules: HangRules, error: string | null, flow: HangFlow) {
  const id = useId();
  const [name, setName] = useState(initial);
  const [typed, setTyped] = useState(false);
  const wrong = error !== null && !typed;
  const field = (
    <Field data-invalid={wrong || undefined}>
      <div className="flex items-baseline justify-between">
        <FieldLabel htmlFor={id}>Give it a name</FieldLabel>
        <span className="text-small text-muted-foreground tabular-nums">
          {Array.from(name).length} / {rules.titleMax}
        </span>
      </div>
      <Input
        id={id}
        value={name}
        autoComplete="off"
        enterKeyHint="done"
        aria-invalid={wrong || undefined}
        aria-describedby={wrong ? `${id}-error` : undefined}
        onChange={(e) => {
          setTyped(true);
          const typing = Array.from(e.target.value).slice(0, rules.titleMax).join('');
          setName(typing);
          flow.type(typing.trim());
        }}
        onBlur={() => void flow.rename(name.trim())}
      />
      {wrong && <FieldError id={`${id}-error`}>{error}</FieldError>}
    </Field>
  );
  const settle = () => {
    setTyped(false);
  };
  return { name, field, settle };
}

function Place({
  flow,
  draft,
  rules,
  error,
}: {
  flow: HangFlow;
  draft: Draft | null;
  rules: HangRules;
  error: string | null;
}) {
  const { name, field, settle } = useName(draft?.title ?? '', rules, error, flow);
  return (
    <form
      className="flex flex-col gap-4.5"
      onSubmit={(e) => {
        e.preventDefault();
        settle();
        void flow.putUp(name);
      }}
    >
      <Moment title="Looks good there">Only you can see it so far.</Moment>
      {field}
      <Button size="lg" type="submit">
        Put it up
      </Button>
    </form>
  );
}

function SignIn({ flow, leaving }: { flow: HangFlow; leaving: boolean }) {
  return (
    <>
      <Moment title="Who’s hanging it?">Sign in so the tile is yours to change.</Moment>
      <div className="flex flex-col gap-2.5">
        <Button
          size="lg"
          aria-busy={leaving}
          onClick={() => {
            void flow.leave('google');
          }}
        >
          <GoogleMark />
          Continue with Google
        </Button>
        <Button
          size="lg"
          variant="secondary"
          onClick={() => {
            void flow.leave('email');
          }}
        >
          <BuiIcon icon="mail" />
          Email me a link
        </Button>
        <Button
          variant="quiet"
          onClick={() => {
            flow.back();
          }}
        >
          Not now
        </Button>
      </div>
    </>
  );
}

function Sending({ flow, step }: { flow: HangFlow; step: Extract<Step, { at: 'sending' }> }) {
  if (step.error !== null)
    return (
      <>
        <Moment title="It didn’t go up">{step.error} Your picture is still here.</Moment>
        <Button size="lg" onClick={() => void flow.send()}>
          Try again
        </Button>
      </>
    );
  return (
    <>
      <WaitingFor
        title="Hanging it up"
        text="Keep this open for a moment. Your coins are only used once it’s up."
        onRetry={() => void flow.send()}
        className="min-h-24"
      />
      {step.progress > 0 && (
        <Progress value={step.progress * 100} aria-label="How much of it is up" />
      )}
    </>
  );
}

/** "Not on the wall yet": in the place of "Find a free tile". */
export function DraftCard({
  draft,
  onCarryOn,
  onThrowAway,
}: {
  draft: Draft;
  onCarryOn: () => void;
  onThrowAway: () => void;
}) {
  const picture = useRef<HTMLImageElement | null>(null);
  useEffect(() => {
    const url = URL.createObjectURL(draft.picture);
    if (picture.current) picture.current.src = url;
    return () => {
      URL.revokeObjectURL(url);
    };
  }, [draft.picture]);
  return (
    <section
      aria-label="Your unfinished picture"
      className="flex w-full items-center gap-3.5 rounded-t-sheet border-t bg-background p-5 pb-[calc(1.25rem+env(safe-area-inset-bottom))] shadow-lg min-[600px]:mb-5 min-[600px]:max-w-105 min-[600px]:rounded-sheet min-[600px]:border min-[600px]:pb-5"
    >
      <img ref={picture} alt="" className="size-14 shrink-0 rounded-tile object-cover" />
      <div className="min-w-0 flex-1">
        <p className="truncate text-body font-semibold">{draft.title || 'Your picture'}</p>
        <p className="text-small text-muted-foreground">Not on the wall yet</p>
      </div>
      <Button className="min-h-12" onClick={onCarryOn}>
        Carry on
      </Button>
      <Button variant="ghost" size="icon" aria-label="Throw it away" onClick={onThrowAway}>
        <BuiIcon icon="close" />
      </Button>
    </section>
  );
}
