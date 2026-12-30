/** `pictures` (BUI 1.7): square pictures with their names, three to a line, each a button. */
import { isObject, str, type ComponentOf } from '../protocol/types';
import { safeMediaUrl } from '../protocol/media';
import { useAction } from './context';

type Picture = ComponentOf<'pictures'>['items'][number];

export function PicturesNode({ node }: { node: ComponentOf<'pictures'> }) {
  const items = Array.isArray(node.items) ? node.items.filter(isObject) : [];
  return (
    <div className="grid grid-cols-3 gap-3">
      {items.map((item, i) => (
        <PictureButton key={i} item={item} />
      ))}
    </div>
  );
}

function PictureButton({ item }: { item: Picture }) {
  const [run, busy] = useAction();
  return (
    <button
      type="button"
      disabled={busy}
      className="flex min-w-0 cursor-pointer flex-col gap-2 rounded-lg text-left text-small font-medium focus-ring disabled:opacity-60"
      onClick={() => void run(item.action)}
    >
      <Square url={item.image} />
      <span className="break-words">{str(item.title)}</span>
    </button>
  );
}

/** A square picture whose name stands beside it, or its empty square. */
export function Square({ url }: { url: unknown }) {
  const src = safeMediaUrl(url);
  return src ? (
    <img
      src={src}
      alt=""
      loading="lazy"
      decoding="async"
      className="aspect-square w-full rounded-lg object-cover"
    />
  ) : (
    <span className="block aspect-square w-full rounded-lg bg-secondary" />
  );
}
