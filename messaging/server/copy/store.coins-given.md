+++
# The wording of store.coins-given (messaging/server/templates/store.coins-given.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:store.coins-given from these fields; after that, editors
# change it in the CMS. Parameters: {{amount}}, {{note}} (may be empty) and {{app_url}} (a link).
email_subject = "You have {{amount}} more coins"
email_preheader = "One coin lights one tile for one day."
email_body = """
You asked for coins, and here are **{{amount}}**. One coin lights one tile for one day.

{{note}}
"""
email_button = "Put up a picture"
inbox_title = "You have {{amount}} more coins"
inbox_body = """
You asked for coins, and here they are. {{note}}

[Put up a picture]({{app_url}})
"""
+++
