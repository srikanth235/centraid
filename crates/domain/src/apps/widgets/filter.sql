 AND (f.starred=0 OR e.starred_at IS NOT NULL)
 AND (f.placed=0 OR t.location_name IS NOT NULL OR t.location_lat IS NOT NULL)
 AND (f.due='any' OR (f.due='none' AND t.due IS NULL) OR
     (f.due NOT IN ('none','any') AND t.due<iif(t.due_timing='zoned',
       CASE f.due WHEN 'overdue' THEN :start WHEN 'today' THEN :end WHEN 'week' THEN :week_end ELSE :month_end END,
       CASE f.due WHEN 'overdue' THEN :day WHEN 'today' THEN :tomorrow WHEN 'week' THEN :week_day ELSE :month_day END)
       AND (f.due='overdue' OR t.due>=iif(t.due_timing='zoned',:start,:day))))
 AND ((f.lists=0 AND f.inbox=0)
      OR (f.inbox=1 AND iif(p.kind='task',p.parent_id,e.parent_id) IS NULL)
      OR EXISTS (SELECT 1 FROM task_filter_pick k CROSS JOIN entity l ON l.id=k.pick_id
        WHERE k.filter_id=f.id AND k.pick_kind='task_list' AND l.deleted_at IS NULL
        AND k.pick_id=iif(p.kind='task',p.parent_id,e.parent_id)))
 AND (f.tags=0 OR EXISTS(SELECT 1 FROM edge g CROSS JOIN task_filter_pick k
      ON k.filter_id=f.id AND k.pick_kind='tag' AND k.pick_id=g.to_id
      WHERE g.from_id=t.id AND g.rel='tagged'))
