+++
# The wording of tiles.comes-down-no-coins (messaging/server/templates/tiles.comes-down-no-coins.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:tiles.comes-down-no-coins from these fields; after that, editors
# change it in the CMS. Parameters: {{name}}, {{ends_on}}, {{held_for}}, {{coins_url}} and {{tile_url}} (links) and
# {{picture_url}} (a picture).
email_subject = "Your tile comes down tomorrow"
email_preheader = "Your coins are used up. Here’s how to get more."
email_body = """
![{{name}}]({{picture_url}})

**{{name}}**

# One more day

It comes down on {{ends_on}}. Your coins are used up, but you can get more. If you do nothing, we hold the tile for you for {{held_for}}.
"""
email_button = "Get more coins"
inbox_title = "{{name}} comes down on {{ends_on}}"
inbox_body = """
Your coins are used up, but you can get more. If you do nothing, we hold the tile for you for {{held_for}}.

[Get more coins]({{coins_url}})
"""
+++
