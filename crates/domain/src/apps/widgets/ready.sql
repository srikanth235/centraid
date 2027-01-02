SELECT * FROM (
 SELECT 'note',id FROM entity INDEXED BY entity_by_updated WHERE kind='note' AND deleted_at IS NULL
 ORDER BY updated_at DESC,id DESC LIMIT 1
)
UNION ALL
SELECT * FROM (
 SELECT 'goal',id FROM entity INDEXED BY entity_by_updated WHERE kind='goal' AND deleted_at IS NULL
 ORDER BY updated_at DESC,id DESC LIMIT 1
)
UNION ALL
SELECT * FROM (
 SELECT 'document',e.id FROM entity e INDEXED BY entity_by_updated CROSS JOIN document d ON d.id=e.id
 WHERE e.kind='document' AND e.deleted_at IS NULL AND (d.media_type='application/pdf' OR d.media_type LIKE 'image/%')
 ORDER BY e.updated_at DESC,e.id DESC LIMIT 1
)
UNION ALL
SELECT * FROM (
 SELECT 'album',e.id FROM entity e INDEXED BY entity_by_updated
 WHERE e.kind='album' AND e.deleted_at IS NULL
 AND EXISTS (SELECT 1 FROM edge x CROSS JOIN photo f ON f.id=x.to_id CROSS JOIN entity image ON image.id=f.id
  WHERE x.from_id=e.id AND x.rel='contains' AND image.deleted_at IS NULL AND f.form<>'video')
 ORDER BY e.updated_at DESC,e.id DESC LIMIT 1
)
UNION ALL
SELECT * FROM (
 SELECT 'event',t.id FROM event t INDEXED BY event_by_start CROSS JOIN entity e ON e.id=t.id
 WHERE t.starts>=date(:day,'+2 day') AND t.rule IS NULL AND t.status<>'cancelled' AND e.deleted_at IS NULL
 ORDER BY t.starts,t.id LIMIT 1
)
UNION ALL
SELECT * FROM (
 SELECT 'task_list',l.id FROM task t INDEXED BY task_open_by_date CROSS JOIN entity e ON e.id=t.id CROSS JOIN entity l ON l.id=e.parent_id
 WHERE t.due_order>='' AND t.status='open' AND e.deleted_at IS NULL AND l.kind='task_list' AND l.deleted_at IS NULL
 ORDER BY t.due_order,t.id LIMIT 1
)
LIMIT 7
