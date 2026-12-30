+++
# The wording of tiles.picture-hidden (messaging/server/templates/tiles.picture-hidden.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:tiles.picture-hidden from these fields; after that, editors
# change it in the CMS. Parameters: {{name}}, {{reason}} and {{tile_url}} (a link).
email_subject = "We took your picture off the wall"
email_preheader = "Your tile is still yours and its days are paused."
email_body = """
# We took this off the wall

“{{name}}” is not on the wall any more.

> {{reason}}

Your tile is still yours and its days are paused. If you think we got it wrong, ask us to look again.
"""
email_button = "See what you can do"
inbox_title = "We took “{{name}}” off the wall"
inbox_body = """
{{reason}} Your tile is still yours and its days are paused.

[See what you can do]({{tile_url}})
"""
+++
