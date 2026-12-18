+++
# The wording of platform.news (messaging/server/templates/platform.news.toml), news sent as a campaign
# to people who opted in to it. `cms seed` creates the CMS document `messaging.copy` with external_ref
# message:platform.news from these fields; after that, editors change it in the CMS. Parameters:
# {{headline}} and {{message}} (the admin's text, the same for everyone), {{link_url}} (optional link).
email_subject = "{{headline}}"
email_preheader = "News from ehsandar.dev."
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
