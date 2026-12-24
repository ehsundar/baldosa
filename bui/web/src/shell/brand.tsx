/**
 * The platform's symbol (docs/baldosa-logo), as redrawn for small sizes: the same drawing as the favicon. It brings its own
 * dark ground, so it looks the same on light and dark. Decorative: put a name next to it, or give the link around it one.
 */
export function BrandMark({ className = 'size-6' }: { className?: string }) {
  return (
    <svg viewBox="0 0 32 32" aria-hidden="true" className={`shrink-0 ${className}`}>
      <rect width="32" height="32" rx="7" fill="#0B1310" />
      <rect x="5" y="5" width="6" height="6" rx="1.2" fill="#D4B26A" />
      <rect x="5" y="13" width="6" height="6" rx="1.2" fill="#D4B26A" />
      <rect x="5" y="21" width="6" height="6" rx="1.2" fill="#D4B26A" />
      <rect x="13" y="13" width="14" height="14" rx="1.98" fill="#E3C47E" />
      <rect x="18" y="18" width="4" height="4" rx="0.8" fill="#0B1310" />
    </svg>
  );
}

/** An app's own icon, or the platform's symbol. Decorative, like that. */
export function AppMark({ icon }: { icon?: string | undefined }) {
  return icon ? <img src={icon} alt="" className="size-6 shrink-0" /> : <BrandMark />;
}
