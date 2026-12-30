+++
# The wording of store.coins-declined (messaging/server/templates/store.coins-declined.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:store.coins-declined from these fields; after that, editors
# change it in the CMS. Parameters: {{note}} (may be empty).
email_subject = "About the coins you asked for"
email_preheader = "Not this time."
email_body = """
Thank you for telling us what you'd put up. We can't give you coins this time.

{{note}}

You can ask again whenever you like.
"""
inbox_title = "No coins this time"
inbox_body = """
Thank you for asking. {{note}}

You can ask again whenever you like.
"""
+++
