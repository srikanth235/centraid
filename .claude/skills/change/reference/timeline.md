# Person timeline

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## The "With <name>" timeline (S11)

A person's page previews each source's first few rows in one "In your vault" group (notes in their own group), with a "Show all" row for a source that has more; each source is a `PagedList` on an index that already exists. No section shows a count (a count is an unbounded aggregate). `:person` is the person's id; `:after`, `:after_start` and `:after_id` are the first-page sentinel or the last row's key. Plans below were run against `001_baseline.sql`, and the registry test holds each: `people.with_events`, `with_payments`, `with_workouts`, `with_catch_ups`, `with_photos`, `with_docs` and `with_notes`.

```sql
-- Events (ordered by when the event starts; event_guest.starts copies event.starts)
SELECT ev.id, e.title, ev.starts
  FROM event_guest g JOIN event ev ON ev.id = g.event_id JOIN entity e ON e.id = ev.id
 WHERE g.person_id = :person AND e.deleted_at IS NULL AND (g.starts, g.event_id) < (:after_start, :after_id)
 ORDER BY g.starts DESC, g.event_id DESC LIMIT :n;          -- event_guest_by_person_start, no temp B-tree

-- Payments, Workouts, Touches: one read each, :kind = 'txn' | 'workout' | 'touch'
SELECT e.id, e.title FROM edge x JOIN entity e ON e.id = x.from_id
 WHERE x.to_id = :person AND x.rel = 'with' AND e.kind = :kind AND e.deleted_at IS NULL AND x.from_id < :after
 ORDER BY x.from_id DESC LIMIT :n;                          -- edge_to, no temp B-tree

-- Photos (people in photos; library photos only, never a capture homed in an item)
SELECT e.id, e.title FROM edge x JOIN entity e ON e.id = x.from_id
 WHERE x.to_id = :person AND x.rel = 'depicts' AND e.deleted_at IS NULL AND e.parent_id IS NULL AND x.from_id < :after
 ORDER BY x.from_id DESC LIMIT :n;                          -- edge_to

-- Docs (documents about the person, top level only)
SELECT e.id, e.title FROM edge x JOIN entity e ON e.id = x.from_id
 WHERE x.to_id = :person AND x.rel = 'about' AND e.kind = 'document' AND e.deleted_at IS NULL
   AND e.parent_id IS NULL AND x.from_id < :after
 ORDER BY x.from_id DESC LIMIT :n;                          -- edge_to

-- Notes (a note about the person, or one whose [[…]] resolves to them); ids only, the merge needs one column
SELECT m.source_id AS id FROM mention m
 WHERE m.to_id = :person AND m.note_id < :after
   AND EXISTS (SELECT 1 FROM entity e WHERE e.id = m.note_id AND e.deleted_at IS NULL)
UNION
SELECT x.from_id FROM edge x
 WHERE x.to_id = :person AND x.rel = 'about' AND x.from_id < :after
   AND EXISTS (SELECT 1 FROM entity e WHERE e.id = x.from_id AND e.kind = 'note' AND e.deleted_at IS NULL)
ORDER BY id DESC LIMIT :n;                                  -- MERGE (UNION) of mention_by_target and edge_to, no temp B-tree
```

Ids are UUIDv7, so `ORDER BY id` is by when the item was made. The Notes section reads ids; titles come from a `ByKey`/`BoundedChild` read on the page's ids in the same load (adding a title column puts a temp B-tree in each leg). Events order by the stored `starts` text, so a date, a floating and a zoned start sort by their text, not strictly by instant. Locker items are not a section: a Locker item linked to a person shows in that person's `linked` footer.
