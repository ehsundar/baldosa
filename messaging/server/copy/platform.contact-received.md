+++
# The wording of platform.contact-received (messaging/server/templates/platform.contact-received.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:platform.contact-received from these fields; after that, editors
# change it in the CMS. Parameters: {{contact_url}} (a link).
email_subject = "Somebody wrote to us"
email_preheader = "Read it, and answer."
email_body = """
Somebody wrote to us and waits for an answer, usually within a day.
"""
email_button = "Read and answer"
inbox_title = "Somebody wrote to us"
inbox_body = """
[Read and answer]({{contact_url}})
"""
+++
