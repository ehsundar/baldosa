+++
# The wording of platform.contact-answer (messaging/server/templates/platform.contact-answer.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:platform.contact-answer from these fields; after that, editors
# change it in the CMS. Parameters: {{answer}} (with line breaks) and {{contact_url}} (a link).
email_subject = "Our answer to your message"
email_preheader = "You wrote to us. Here is the answer."
email_body = """
# Our answer

{{answer}}

Is there more to say? Send us another message.
"""
email_button = "Write to us again"
inbox_title = "Our answer to your message"
inbox_body = """
{{answer}}
"""
+++
