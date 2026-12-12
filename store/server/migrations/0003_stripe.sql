-- Phase 2: Stripe Checkout and refunds (docs/20-store.md §4.1, §6).
--
-- 1. A Stripe order keeps its Checkout Session's URL and expiry, so `/checkout/{order}/go` can send the
--    buyer there and the reconciler knows when the session is over (`provider_ref` is the session id).
-- 2. Refunds are `payments` rows of kind `refund`; each says why and who asked, and is linked from its
--    credit note.

ALTER TABLE orders
    ADD COLUMN checkout_url        text,
    ADD COLUMN checkout_expires_at timestamptz;
CREATE INDEX orders_pending_by_provider ON orders (provider, created_at) WHERE status = 'pending';

ALTER TABLE payments
    ADD COLUMN reason     text,
    ADD COLUMN created_by uuid;

ALTER TABLE invoices
    ADD COLUMN payment_id uuid REFERENCES payments ON DELETE RESTRICT,
    ADD CONSTRAINT invoices_credit_note_payment CHECK ((series = 'credit_note') = (payment_id IS NOT NULL));
