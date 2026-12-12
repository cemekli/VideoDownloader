DROP TABLE short_clip;
DELETE FROM job WHERE type IN ('render_short', 'suggest_highlights');
PRAGMA writable_schema = ON;
UPDATE sqlite_schema
   SET sql = replace(sql, '''reindex'', ''storage_move'', ''render_short'', ''suggest_highlights''))',
                          '''reindex'', ''storage_move''))')
 WHERE type = 'table' AND name = 'job';
PRAGMA writable_schema = RESET;
