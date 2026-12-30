+++
# The wording of platform.contact-copy (messaging/server/templates/platform.contact-copy.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:platform.contact-copy from these fields; after that, editors
# change it in the CMS. Parameters: {{words}} (their own, with line breaks) and {{contact_url}} (a link).
email_subject = "We got your message"
email_preheader = "We’ll answer by email, usually within a day."
email_body = """
# Got it, thank you

One person reads these. We’ll answer by email, usually within a day.

> **You wrote**
>
> {{words}}

Forgot something? Send us another message.
"""
email_button = "Write to us again"
inbox_title = "We got your message"
inbox_body = """
One person reads these. We’ll answer by email, usually within a day.

> {{words}}
"""
+++
