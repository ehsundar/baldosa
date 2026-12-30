-- Reports without signing in, why a picture was taken down, and days that wait meanwhile (ADR-0068).

-- Anybody may report. What is wrong with it is one of a few; their words are optional.
ALTER TABLE reports ALTER COLUMN reporter_id DROP NOT NULL;
ALTER TABLE reports ADD COLUMN kind text NOT NULL DEFAULT 'other'
    CHECK (kind IN ('hateful', 'sexual', 'scam', 'not_theirs', 'other'));
ALTER TABLE reports DROP CONSTRAINT reports_reason_check;

-- What the owner reads about why.
ALTER TABLE listings ADD COLUMN hidden_reason text;

-- While its picture is off the wall, a tile's days wait. `period` was moved on by `pause_secs` when the pause
-- began, so nothing else has to know about pauses; when it ends, what was not used of them is taken off again.
ALTER TABLE rentals ADD COLUMN paused_at timestamptz;
ALTER TABLE rentals ADD COLUMN pause_secs bigint CHECK (pause_secs > 0);
ALTER TABLE rentals ADD CONSTRAINT rentals_pause_whole CHECK ((paused_at IS NULL) = (pause_secs IS NULL));
