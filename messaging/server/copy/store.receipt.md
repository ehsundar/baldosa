+++
# The wording of store.receipt (messaging/server/templates/store.receipt.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:store.receipt from these fields; after that, editors
# change it in the CMS. Parameters: {{product}}, {{amount}} ("£4.50", "120 coins"), {{paid_at}} (a date
# and time), {{order_number}} and {{order_url}} (a link).
email_subject = "Your receipt: {{product}}"
email_preheader = "{{amount}}, paid {{paid_at}}."
email_body = """
Thank you for your order.

- **{{product}}**
- {{amount}}, paid {{paid_at}}
- Order {{order_number}}

What you bought is on its way to your account; the order page shows when it has arrived, and has the
invoice for payments by card.
"""
email_button = "See the order"
inbox_title = "Receipt: {{product}}"
inbox_body = """
{{amount}}, paid {{paid_at}}. Order {{order_number}}.

[See the order]({{order_url}})
"""
+++
