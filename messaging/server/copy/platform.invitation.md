+++
# The wording of platform.invitation (messaging/server/templates/platform.invitation.toml). `cms seed`
# creates the CMS document `messaging.copy` with external_ref message:platform.invitation from these
# fields; after that, editors change it in the CMS. Parameters: {{inviter}} (a name), {{join_url}} (a link).
email_subject = "{{inviter}} invited you to ehsandar.dev"
email_preheader = "Sign in with Google to see what's waiting for you."
email_body = """
Hello,

**{{inviter}}** invited you to **ehsandar.dev**, a small home for a few apps: Baldosa, a wall of tiles
you can rent, and Finexito, a simple task manager.

You don't need a password. Sign in with the Google account of this email address and you'll find this
invitation, and anything else sent to you, in your inbox.

If you weren't expecting this, you can ignore it: we won't send you another one from {{inviter}}.
"""
email_button = "Accept the invitation"
inbox_title = "Welcome to ehsandar.dev"
inbox_body = """
**{{inviter}}** invited you. Everything sent to you before you joined is here in your inbox.

[Start exploring]({{join_url}})
"""
+++
