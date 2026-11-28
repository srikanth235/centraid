SELECT '01-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '01-31' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '01-31' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '02-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '02-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '03-31' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '03-31' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '04-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '04-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '05-31' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '05-31' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '06-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '06-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '07-31' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '07-31' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '08-31' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '08-31' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '09-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '09-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '10-31' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '10-31' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '11-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '11-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-01' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-01' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-02' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-02' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-03' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-03' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-04' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-04' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-05' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-05' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-06' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-06' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-07' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-07' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-08' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-08' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-09' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-09' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-10' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-10' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-11' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-11' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-12' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-12' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-13' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-13' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-14' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-14' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-15' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-15' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-16' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-16' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-17' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-17' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-18' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-18' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-19' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-19' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-20' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-20' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-21' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-21' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-22' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-22' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-23' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-23' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-24' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-24' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-25' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-25' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-26' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-26' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-27' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-27' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-28' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-28' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-29' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-29' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-30' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-30' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
UNION ALL
SELECT '12-31' AS day, (SELECT COUNT(*) FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id = d.person_id WHERE substr(d.date, -5) = '12-31' AND (substr(d.date, 1, 2) = '--' OR substr(d.date, 1, 4) <= printf('%04d', :year)) AND e.deleted_at IS NULL) AS count
