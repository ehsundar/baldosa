+++
# The wording of tiles.rental-expiring (messaging/server/templates/tiles.rental-expiring.toml). `cms seed`
# creates the CMS document `messaging.copy` with external_ref message:tiles.rental-expiring from these
# fields; after that, editors change it in the CMS. Parameters: {{x}}, {{y}}, {{ends_at}} (a date and time),
# {{grace_days}}, {{tile_url}} (a link) and {{ad_title}} (may be empty).
email_subject = "Your tile at {{x}}, {{y}} is paid until {{ends_at}}"
email_preheader = "Extend it to keep your place on the wall."
email_body = """
Hello,

Your rental of the tile at **{{x}}, {{y}}** on Baldosa is paid until **{{ends_at}}**.

After that the tile stays yours for {{grace_days}} more days, so you can still extend it, and then anyone
can buy it. To keep it, open the tile on the wall and choose **Extend**.

If you're done with it, there's nothing to do: it ends on its own.
"""
email_button = "Open the tile"
inbox_title = "Your tile at {{x}}, {{y}} is paid until {{ends_at}}"
inbox_body = """
After that it stays yours for {{grace_days}} more days, then anyone can buy it.

[Open the tile and extend it]({{tile_url}})
"""
+++
