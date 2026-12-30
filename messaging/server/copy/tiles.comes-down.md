+++
# The wording of tiles.comes-down (messaging/server/templates/tiles.comes-down.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:tiles.comes-down from these fields; after that, editors
# change it in the CMS. Parameters: {{name}}, {{ends_on}}, {{held_for}}, {{coins}}, {{more_days}}, {{tile_url}} (a link) and
# {{picture_url}} (a picture).
email_subject = "Your tile comes down tomorrow"
email_preheader = "You have {{coins}}, enough for {{more_days}}."
email_body = """
![{{name}}]({{picture_url}})

**{{name}}**

# One more day

It comes down on {{ends_on}}. You have {{coins}}, enough for {{more_days}}. If you do nothing, we hold the tile for you for {{held_for}}.
"""
email_button = "Keep it up"
inbox_title = "{{name}} comes down on {{ends_on}}"
inbox_body = """
You have {{coins}}, enough for {{more_days}}. If you do nothing, we hold the tile for you for {{held_for}}.

[Keep it up]({{tile_url}})
"""
+++
