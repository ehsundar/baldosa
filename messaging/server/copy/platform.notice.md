+++
# The wording of platform.notice (messaging/server/templates/platform.notice.toml), a service notice sent
# as a campaign. `cms seed` creates the CMS document `messaging.copy` with external_ref
# message:platform.notice from these fields; after that, editors change it in the CMS. Parameters:
# {{headline}} and {{message}} (the admin's text, the same for everyone), {{link_url}} (optional link).
email_subject = "{{headline}}"
email_preheader = "A notice from ehsandar.dev."
email_body = """
Hello,

{{message}}
"""
email_button = "Read more"
inbox_title = "{{headline}}"
inbox_body = """
{{message}}
"""
+++
