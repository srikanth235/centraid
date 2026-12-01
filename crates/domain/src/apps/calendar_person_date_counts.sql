WITH RECURSIVE centraid_year_days(m, d) AS (
  SELECT 1, 1
  UNION ALL
  SELECT
    CASE WHEN (m IN (1, 3, 5, 7, 8, 10, 12) AND d = 31) OR (m IN (4, 6, 9, 11) AND d = 30) OR (m = 2 AND d = 29) THEN m + 1 ELSE m END,
    CASE WHEN (m IN (1, 3, 5, 7, 8, 10, 12) AND d = 31) OR (m IN (4, 6, 9, 11) AND d = 30) OR (m = 2 AND d = 29) THEN 1 ELSE d + 1 END
  FROM centraid_year_days
  WHERE m < 12 OR d < 31
)
SELECT
  printf('%02d-%02d', m, d) AS day,
  (SELECT COUNT(*)
     FROM person_date d INDEXED BY person_date_by_day
     CROSS JOIN entity e ON e.id = d.person_id
    WHERE substr(d.date, -5) = printf('%02d-%02d', centraid_year_days.m, centraid_year_days.d)
      AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year))
      AND e.deleted_at IS NULL) AS count
FROM centraid_year_days
