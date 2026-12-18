SELECT v.writes, v.self_id, child.path, child.n,
       CASE WHEN node.n<=128 OR :target=0 THEN
         (SELECT id FROM photo_library WHERE k>=:path AND k<:path||'G'
            ORDER BY k DESC LIMIT 1 OFFSET :target)
       END AS id
  FROM photo_prefix node CROSS JOIN vault v CROSS JOIN photo_library current
  LEFT JOIN photo_prefix child INDEXED BY photo_children
    ON child.parent=(
      SELECT substr(lo,1,max(d)) FROM photo_depth CROSS JOIN (
        SELECT (SELECT min(k) FROM photo_library WHERE k>=:path) AS lo,
               (SELECT max(k) FROM photo_library WHERE k<:path||'G') AS hi)
       WHERE d BETWEEN length(:path) AND 47 AND substr(lo,1,d)=substr(hi,1,d))
    AND node.n>128 AND :target>0
 WHERE node.path=:path AND v.id=1 AND current.id=:current AND :target BETWEEN 0 AND node.n-1
   AND (:path='' OR (v.writes=:writes AND v.self_id=:owner))
 ORDER BY child.path DESC LIMIT 17
