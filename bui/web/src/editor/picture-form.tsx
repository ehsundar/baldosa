/** Adding a picture: a file from the device, or the address of one. */
import { useId, useRef, useState } from 'react';
import { Upload } from 'lucide-react';
import { Button } from '../components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '../components/ui/dialog';
import { Input } from '../components/ui/input';
import { safeMediaUrl } from '../protocol/media';

export function PictureForm({
  accept,
  onFiles,
  onAddress,
  onClose,
}: {
  /** MIME types to upload; without it only an address can be given. */
  accept: readonly string[] | null;
  onFiles: (files: File[]) => void;
  onAddress: (url: string) => void;
  onClose: () => void;
}) {
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const [url, setUrl] = useState('');
  const [wrong, setWrong] = useState(false);
  const add = () => {
    const src = safeMediaUrl(url.trim());
    if (src) onAddress(src);
    else setWrong(true);
  };
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Add a picture</DialogTitle>
          <DialogDescription>
            {accept
              ? 'You can also paste a picture into the text, or drop it there.'
              : 'Give the address of a picture on the web.'}
          </DialogDescription>
        </DialogHeader>
        {accept && (
          <>
            <input
              ref={input}
              type="file"
              hidden
              multiple
              accept={accept.join(',')}
              aria-label="Picture files"
              onChange={(e) => {
                const files = [...(e.target.files ?? [])];
                if (files.length > 0) onFiles(files);
              }}
            />
            <Button
              type="button"
              variant="secondary"
              className="h-20 border-dashed"
              onClick={() => input.current?.click()}
            >
              <Upload /> Choose from this device
            </Button>
          </>
        )}
        <div className="flex flex-col gap-2">
          <label htmlFor={id} className="text-sm font-medium">
            {accept ? 'Or its address' : 'Address'}
          </label>
          <div className="flex gap-2">
            <Input
              id={id}
              value={url}
              placeholder="https://…"
              aria-invalid={wrong || undefined}
              aria-describedby={wrong ? `${id}-wrong` : undefined}
              onChange={(e) => {
                setUrl(e.target.value);
                setWrong(false);
              }}
              onKeyDown={(e) => {
                if (e.key !== 'Enter') return;
                e.preventDefault();
                add();
              }}
            />
            <Button type="button" onClick={add}>
              Add
            </Button>
          </div>
          {wrong && (
            <p id={`${id}-wrong`} className="text-xs text-destructive">
              Use the https:// address of a picture.
            </p>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
