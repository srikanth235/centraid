SELECT a.id, a.effective_at, root.n AS total,
       coalesce((SELECT sum(s.n)
                   FROM photo_depth d CROSS JOIN photo_prefix s INDEXED BY photo_children
                  WHERE d.d BETWEEN 1 AND 48
                    AND s.parent=substr(a.k,1,d.d-1) AND s.path>substr(a.k,1,d.d)),0)
       + (SELECT count(*) FROM photo_library
           WHERE k>a.k AND k<(
             SELECT leaf.path||'G' FROM photo_depth d CROSS JOIN photo_prefix leaf
              WHERE d.d BETWEEN 0 AND 48 AND leaf.path=substr(a.k,1,d.d) AND leaf.split=0
           )) AS newer
  FROM photo_library a CROSS JOIN photo_prefix root
 WHERE a.id=:id AND root.path=''
UNION ALL SELECT id, effective_at, NULL, NULL FROM (
  SELECT id, effective_at FROM photo_library
   WHERE k>(SELECT k FROM photo_library WHERE id=:id)
   ORDER BY k ASC LIMIT 7)
UNION ALL SELECT id, effective_at, NULL, NULL FROM (
  SELECT id, effective_at FROM photo_library
   WHERE k<(SELECT k FROM photo_library WHERE id=:id)
   ORDER BY k DESC LIMIT 7)
LIMIT 16
