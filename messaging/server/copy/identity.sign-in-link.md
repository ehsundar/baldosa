+++
# The wording of identity.sign-in-link (messaging/server/templates/identity.sign-in-link.toml). `cms seed` creates
# the CMS document `messaging.copy` with external_ref message:identity.sign-in-link from these fields; after that,
# editors change it in the CMS. Parameters: {{app}}, {{greeting}}, {{code}}, {{lasts}} and {{link}} (a link).
email_subject = "Your link to {{app}}"
email_preheader = "It works once, for {{lasts}}."
email_body = """
# {{greeting}}

Open this where you started. The link works once, for {{lasts}}.

Or type this code: **{{code}}**
"""
email_button = "Sign in"
inbox_title = "Your link to {{app}}"
inbox_body = "The link and the code are in the email."
+++
