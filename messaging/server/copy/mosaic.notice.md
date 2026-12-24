+++
# The wording of mosaic.notice (messaging/server/templates/mosaic.notice.toml), a notice sent as a campaign to
# people's mosaic devices. `cms seed` creates the CMS document `messaging.copy` with external_ref
# message:mosaic.notice from these fields; after that, editors change it in the CMS. Parameters:
# {{headline}} and {{message}} (the admin's text, the same for everyone), {{app}} and {{route}} (where a
# tap goes; not for the wording).
inbox_title = "{{headline}}"
inbox_body = """
{{message}}
"""
push_title = "{{headline}}"
push_body = "{{message}}"
+++
