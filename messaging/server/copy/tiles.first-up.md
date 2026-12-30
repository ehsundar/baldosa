+++
# The wording of tiles.first-up (messaging/server/templates/tiles.first-up.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:tiles.first-up from these fields; after that, editors
# change it in the CMS. Parameters: {{name}}, {{ends_on}}, {{tile_url}} (a link) and {{picture_url}} (a picture).
email_subject = "Your tile is on the wall"
email_preheader = "{{name}} is up until {{ends_on}}."
email_body = """
![{{name}}]({{picture_url}})

# You’re on the wall

“{{name}}” is up until {{ends_on}}. We’ll write once more, the day before it comes down.
"""
email_button = "See it on the wall"
inbox_title = "Your tile is on the wall"
inbox_body = """
“{{name}}” is up until {{ends_on}}.

[See it on the wall]({{tile_url}})
"""
+++
