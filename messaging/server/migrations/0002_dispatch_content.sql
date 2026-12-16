-- What a queued dispatch will send: the content rendered when the message was planned (email: subject,
-- preheader, html, text), so sending never renders again. Cleared once the dispatch is final: the
-- message's copy revision and parameters say what it was (and dev_outbox keeps the dev connector's).
ALTER TABLE dispatches ADD COLUMN content jsonb;

-- Caps look at one person's recent dispatches per channel.
CREATE INDEX dispatches_message ON dispatches (message_id);
CREATE INDEX messages_inviter ON messages (user_id, inviter) WHERE inviter IS NOT NULL;
