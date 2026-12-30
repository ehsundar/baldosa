+++
# The wording of store.coins-asked (messaging/server/templates/store.coins-asked.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:store.coins-asked from these fields; after that, editors
# change it in the CMS. Parameters: {{person}} and {{request_url}} (a link).
email_subject = "{{person}} asked for coins"
email_preheader = "Read what they would put up, and answer."
email_body = """
**{{person}}** asked for coins. Read what they would put up, and answer: a person decides, usually within a day.
"""
email_button = "Answer"
inbox_title = "{{person}} asked for coins"
inbox_body = """
They wrote what they would put up.

[Answer]({{request_url}})
"""
+++
