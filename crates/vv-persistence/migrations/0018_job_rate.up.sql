-- 0018: download speed and time left while a job runs (yt-dlp's own
-- figures). Shown next to the progress bar; NULL when the tool gives none.
ALTER TABLE job ADD COLUMN speed_bps INTEGER CHECK (speed_bps IS NULL OR speed_bps >= 0);
ALTER TABLE job ADD COLUMN eta_seconds INTEGER CHECK (eta_seconds IS NULL OR eta_seconds >= 0);
