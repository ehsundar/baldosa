/**
 * Confirmations (`button.confirm`, untrusted links, bui/docs/server-driven-ui.md §4.2): a shadcn
 * AlertDialog driven by a promise. `const { confirm, dialog } = useConfirm()`: render `dialog`, call
 * `confirm(…)` from the host.
 */
import { useCallback, useState, type ReactNode } from 'react';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { cn } from '../lib/utils';
import type { Confirm } from '../protocol/types';

interface Request {
  readonly confirm: Confirm;
  readonly resolve: (ok: boolean) => void;
}

export function useConfirm(): {
  confirm: (c: Confirm) => Promise<boolean>;
  dialog: ReactNode;
  open: boolean;
} {
  const [request, setRequest] = useState<Request | null>(null);
  const confirm = useCallback(
    (c: Confirm) =>
      new Promise<boolean>((resolve) => {
        setRequest({ confirm: c, resolve });
      }),
    [],
  );
  const answer = (ok: boolean) => {
    request?.resolve(ok);
    setRequest(null);
  };
  const dialog = (
    <AlertDialog
      open={request !== null}
      onOpenChange={(open) => {
        if (!open) answer(false);
      }}
    >
      {request && (
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{request.confirm.title}</AlertDialogTitle>
            {request.confirm.message && (
              <AlertDialogDescription className="break-words">
                {request.confirm.message}
              </AlertDialogDescription>
            )}
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{request.confirm.cancel_label}</AlertDialogCancel>
            <AlertDialogAction
              className={cn(
                request.confirm.destructive &&
                  'border border-destructive/40 bg-destructive/15 text-destructive hover:bg-destructive/25',
              )}
              onClick={() => {
                answer(true);
              }}
            >
              {request.confirm.confirm_label}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      )}
    </AlertDialog>
  );
  return { confirm, dialog, open: request !== null };
}
