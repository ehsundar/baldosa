+++
# The wording of tiles.reported (messaging/server/templates/tiles.reported.toml). `cms seed` creates the CMS
# document `messaging.copy` with external_ref message:tiles.reported from these fields; after that, editors
# change it in the CMS. Parameters: {{report_url}} (a link).
email_subject = "Somebody reported a picture"
email_preheader = "They were told that a person looks at it today."
email_body = """
Somebody reported a picture on the wall. They were told that a person looks at it today.
"""
email_button = "Look at it"
inbox_title = "Somebody reported a picture"
inbox_body = """
[Look at it]({{report_url}})
"""
+++
