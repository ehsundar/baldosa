-- Review fixes (2026-12-12).
--
-- 1. `payment_attention`: why the payment itself needs a person (charged a different amount, paid after
--    the order was over, disputed). The order's state is derived from its lines, but never leaves
--    `attention` while this is set; only a person clears it.
-- 2. A refund names the charge it refunds (`refund_of`), so refunds stay in that charge's currency and an
--    order paid twice can have the extra charge refunded.
-- 3. Stripe's hosted invoice is filled in after payment (invoices are immutable), on the charge.

ALTER TABLE orders ADD COLUMN payment_attention text;

ALTER TABLE payments
    ADD COLUMN refund_of          uuid REFERENCES payments ON DELETE RESTRICT,
    ADD COLUMN hosted_invoice_url text;
-- Refunds recorded before this migration refund their order's first charge.
UPDATE payments r
   SET refund_of = (SELECT c.id FROM payments c
                     WHERE c.order_id = r.order_id AND c.kind = 'charge' ORDER BY c.created_at LIMIT 1)
 WHERE r.kind = 'refund';
ALTER TABLE payments
    ADD CONSTRAINT payments_refund_names_its_charge CHECK ((kind = 'refund') = (refund_of IS NOT NULL));
CREATE INDEX payments_refund_of ON payments (refund_of) WHERE refund_of IS NOT NULL;
