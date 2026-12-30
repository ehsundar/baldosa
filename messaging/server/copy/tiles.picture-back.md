+++
# The wording of tiles.picture-back (messaging/server/templates/tiles.picture-back.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:tiles.picture-back from these fields; after that, editors
# change it in the CMS. Parameters: {{name}}, {{left}}, {{ends_on}}, {{tile_url}} (a link) and {{picture_url}} (a picture).
email_subject = "Your picture is back on the wall"
email_preheader = "It has {{left}}, until {{ends_on}}."
email_body = """
![{{name}}]({{picture_url}})

# It’s back

“{{name}}” is on the wall again. Its days waited: it has {{left}}, until {{ends_on}}.
"""
email_button = "See it on the wall"
inbox_title = "“{{name}}” is back on the wall"
inbox_body = """
Its days waited: it has {{left}}, until {{ends_on}}.

[See it on the wall]({{tile_url}})
"""
+++
