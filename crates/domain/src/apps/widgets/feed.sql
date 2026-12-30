SELECT 'state',e.id,e.title,e.edit_version,v.writes,w.recipe,NULL,NULL,NULL,NULL,NULL
FROM vault v LEFT JOIN entity e ON e.id=:widget AND e.kind='widget' AND e.deleted_at IS NULL
LEFT JOIN widget w ON w.id=e.id WHERE v.id=1
UNION ALL
SELECT 'source',e.id,e.title,e.kind,n.sort_title,substr(n.body,1,600),
 (SELECT date FROM person_date WHERE person_id=e.id AND kind='birthday' ORDER BY position,id LIMIT 1),
 CASE WHEN :amounts THEN a.currency END,
 CASE WHEN :amounts THEN g.target_minor END,
 CASE WHEN :amounts THEN g.starting_minor+(SELECT coalesce(sum(amount_minor),0) FROM goal_entry WHERE goal_id=e.id) END,
 (SELECT p.id FROM edge x CROSS JOIN photo p ON p.id=x.to_id CROSS JOIN entity image ON image.id=p.id
  WHERE x.from_id=e.id AND x.rel='contains' AND image.deleted_at IS NULL AND p.form<>'video' LIMIT 1)
FROM entity e LEFT JOIN note n ON n.id=e.id LEFT JOIN goal g ON g.id=e.id LEFT JOIN account a ON a.id=e.parent_id
WHERE e.id IN (:slot0,:slot1,:slot2,:slot3,:slot4,:slot5) AND e.deleted_at IS NULL
AND e.kind IN ('task_list','task_filter','note','person','goal','album')
UNION ALL
SELECT 'water',NULL,NULL,coalesce(sum(r.value),0),count(*),NULL,NULL,NULL,NULL,NULL,NULL
FROM reading r INDEXED BY water_by_day CROSS JOIN entity e ON e.id=r.id
WHERE :water AND r.person_id=(SELECT self_id FROM vault WHERE id=1)
AND r.metric='water_ml' AND r.water_day=:day AND e.deleted_at IS NULL
UNION ALL
SELECT * FROM (
 SELECT 'medicine',e.id,e.title,e.edit_version,p.starts_on,p.rule,p.times,
 (SELECT group_concat(d.slot) FROM medicine_dose d WHERE d.medicine_id=e.id AND d.day=:day),
 NULL,NULL,NULL
 FROM entity e INDEXED BY entity_by_title CROSS JOIN medicine_plan p ON p.medicine_id=e.id
 AND p.starts_on=(SELECT max(starts_on) FROM medicine_plan WHERE medicine_id=e.id AND starts_on<=:day)
 WHERE :medicines AND e.kind='medicine' AND e.deleted_at IS NULL ORDER BY e.title,e.id LIMIT 32
)
UNION ALL
SELECT * FROM (
 SELECT 'birthday',e.id,e.title,d.date,NULL,NULL,NULL,NULL,NULL,NULL,NULL
 FROM person_date d INDEXED BY person_date_by_day CROSS JOIN entity e ON e.id=d.person_id
 WHERE :birthdays AND d.kind='birthday' AND e.deleted_at IS NULL
 AND substr(d.date,-5) IN (substr(:day,-5),substr(:tomorrow,-5),substr(date(:day,'+2 day'),-5),
 substr(date(:day,'+3 day'),-5),substr(date(:day,'+4 day'),-5),substr(date(:day,'+5 day'),-5),
 substr(date(:day,'+6 day'),-5),'02-29') LIMIT 36
)
UNION ALL
SELECT * FROM (
 SELECT 'payment',r.id,t.title,t.starts_on,t.rrule,t.effective_on,
 CASE WHEN :amounts THEN t.amount_minor END,CASE WHEN :amounts THEN a.currency END,
 (SELECT group_concat(d.day) FROM money_repeat_day d WHERE d.repeat_id=r.id AND d.day BETWEEN :day AND :tomorrow),
 r.stopped_on,(SELECT min(u.effective_on) FROM money_repeat_term u WHERE u.repeat_id=t.repeat_id AND u.effective_on>t.effective_on)
 FROM money_repeat r CROSS JOIN money_repeat_term t ON t.repeat_id=r.id
 CROSS JOIN account a ON a.id=r.account_id CROSS JOIN entity e ON e.id=a.id
 WHERE :payments AND r.id>x'' AND (r.stopped_on IS NULL OR r.stopped_on>:day)
 AND e.deleted_at IS NULL AND t.starts_on<=:tomorrow AND t.effective_on<=:tomorrow
 AND t.revision=(SELECT max(u.revision) FROM money_repeat_term u WHERE u.repeat_id=t.repeat_id AND u.effective_on=t.effective_on)
 AND (t.effective_on>:day OR t.effective_on=(SELECT max(u.effective_on) FROM money_repeat_term u WHERE u.repeat_id=t.repeat_id AND u.effective_on<=:day))
 LIMIT 48
)
UNION ALL
SELECT * FROM (
 SELECT 'event',e.id,e.title,t.starts,t.ends,t.timing,t.rule,t.zone,NULL,NULL,NULL
 FROM event t INDEXED BY event_by_start CROSS JOIN entity e ON e.id=t.id
 WHERE :events AND t.starts>=date(:day,'-8 days') AND t.starts<date(:until,'+1 day')
 AND t.rule IS NULL AND t.status<>'cancelled' AND e.deleted_at IS NULL
 AND (e.parent_id IS NULL OR instr(:hidden,e.parent_id)=0)
 AND coalesce(t.ends,t.starts)>=iif(t.timing='zoned',:start,:day)
 ORDER BY t.starts,t.id LIMIT 48
)
UNION ALL
SELECT * FROM (
 SELECT 'event',e.id,e.title,t.starts,t.ends,t.timing,t.rule,t.zone,NULL,NULL,NULL
 FROM event t INDEXED BY event_long CROSS JOIN entity e ON e.id=t.id
 WHERE :events AND t.long=1 AND t.starts<date(:day,'-8 days') AND t.ends>=iif(t.timing='zoned',:start,:day)
 AND t.rule IS NULL AND t.status<>'cancelled' AND e.deleted_at IS NULL
 AND (e.parent_id IS NULL OR instr(:hidden,e.parent_id)=0) LIMIT 8
)
UNION ALL
SELECT * FROM (
 SELECT 'event',e.id,e.title,t.starts,t.ends,t.timing,t.rule,t.zone,NULL,NULL,NULL
 FROM event t INDEXED BY event_by_rule CROSS JOIN entity e ON e.id=t.id
 WHERE :events AND t.rule IS NOT NULL AND t.starts<date(:until,'+1 day')
 AND t.status<>'cancelled' AND e.deleted_at IS NULL AND (e.parent_id IS NULL OR instr(:hidden,e.parent_id)=0)
 ORDER BY t.starts DESC,t.id DESC LIMIT 48
)
UNION ALL
SELECT * FROM (
 SELECT 'exception',o.series_id,coalesce(o.title,e.title),o.original_start,o.starts,o.ends,o.cancelled,t.starts,t.ends,t.timing,NULL
 FROM event t INDEXED BY event_by_rule CROSS JOIN entity e ON e.id=t.id
 CROSS JOIN occurrence o ON o.series_id=t.id AND o.original_start>=date(:day,'-9 days') AND o.original_start<date(:until,'+2 days')
 WHERE :events AND t.rule IS NOT NULL AND t.starts<date(:until,'+1 day') AND t.status<>'cancelled'
 AND e.deleted_at IS NULL AND (e.parent_id IS NULL OR instr(:hidden,e.parent_id)=0) LIMIT 64
)
UNION ALL
SELECT * FROM (
 SELECT 'exception',o.series_id,coalesce(o.title,e.title),o.original_start,o.starts,o.ends,o.cancelled,t.starts,t.ends,t.timing,NULL
 FROM occurrence o INDEXED BY occurrence_by_moved CROSS JOIN entity e ON e.id=o.series_id CROSS JOIN event t ON t.id=e.id
 WHERE :events AND o.starts>=date(:day,'-8 days') AND o.starts<date(:until,'+1 day')
 AND t.status<>'cancelled' AND e.deleted_at IS NULL AND (e.parent_id IS NULL OR instr(:hidden,e.parent_id)=0) LIMIT 64
)
