SELECT 'place',e.id,coalesce(t.location,w.title),t.lat,t.lon,t.travel_min,NULL,NULL,NULL,NULL,NULL
FROM entity e CROSS JOIN event t ON t.id=e.id LEFT JOIN entity w ON w.id=t.place_id
WHERE e.id IN (:near0,:near1,:near2,:near3,:near4,:near5,:near6,:near7) AND e.deleted_at IS NULL
UNION ALL
SELECT * FROM (
 SELECT 'guest',g.event_id,e.title,g.person_id,p.avatar,
 (SELECT date FROM person_date WHERE person_id=e.id AND kind='birthday' ORDER BY position,id LIMIT 1),NULL,NULL,NULL,NULL,NULL
 FROM event_guest g INDEXED BY event_guest_by_event CROSS JOIN entity e ON e.id=g.person_id CROSS JOIN person p ON p.id=e.id
 WHERE g.event_id IN (:near0,:near1,:near2,:near3,:near4,:near5,:near6,:near7) AND g.status<>'declined'
 AND e.deleted_at IS NULL AND e.id<>(SELECT self_id FROM vault WHERE id=1) LIMIT 48
)
UNION ALL
SELECT * FROM (
 SELECT 'about',x.to_id,e.title,e.id,e.edit_version,NULL,NULL,NULL,NULL,NULL,NULL
 FROM edge x INDEXED BY edge_reverse CROSS JOIN task t ON t.id=x.from_id CROSS JOIN entity e ON e.id=t.id
 WHERE x.to_id IN (:near0,:near1,:near2,:near3,:near4,:near5,:near6,:near7) AND x.rel='about'
 AND t.status='open' AND e.deleted_at IS NULL LIMIT 48
)
UNION ALL
SELECT * FROM (
 SELECT 'paper',x.from_id,e.title,e.id,NULL,NULL,NULL,NULL,NULL,NULL,NULL
 FROM edge x CROSS JOIN document d ON d.id=x.to_id CROSS JOIN entity e ON e.id=d.id
 WHERE x.from_id IN (:near0,:near1,:near2,:near3,:near4,:near5,:near6,:near7) AND x.rel='attached'
 AND e.deleted_at IS NULL LIMIT 48
)
UNION ALL
SELECT 'reach',p.id,coalesce(
  (SELECT value FROM contact_point WHERE person_id=p.id AND kind='phone' AND preferred=1),
  (SELECT value FROM contact_point WHERE person_id=p.id AND kind='phone' ORDER BY normalized,id LIMIT 1)),
 p.avatar,NULL,NULL,NULL,NULL,NULL,NULL,NULL
FROM person p WHERE p.id=:person
LIMIT 161
