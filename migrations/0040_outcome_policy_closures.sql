-- Until now an outcome a rule change closed (a target, assignment or settings save made its
-- finding ok) counted as a fix: saving a target closed all its "quality fixes" in that second,
-- and settings saved twice in a row left "audio fixes" that took no time at all. New closures of
-- that kind get fixed_by = 'policy' from the evaluation itself; this relabels the old ones a
-- rule-change audit entry explains. Such an evaluation closes every outcome it clears with one
-- timestamp, seconds after the entry, so: at least 20 closures of one instance in one second, no
-- more than two minutes after a rule change that covers it.
WITH bulk AS (
    SELECT instance_id, closed_at FROM item_outcome
    WHERE closed_at IS NOT NULL AND fixed_by IS NULL
    GROUP BY instance_id, closed_at
    HAVING COUNT(*) >= 20
),
policy AS (
    SELECT b.instance_id, b.closed_at FROM bulk b
    WHERE EXISTS (
        SELECT 1 FROM audit a
        WHERE a.action IN ('target_created', 'target_updated', 'target_deleted', 'instance_updated',
                           'assignments_updated')
          AND b.closed_at BETWEEN a.at AND a.at + 120
          AND (a.target IS NULL OR a.target LIKE 'target:%' OR a.target = 'instance:' || b.instance_id)
    )
)
UPDATE item_outcome SET fixed_by = 'policy'
WHERE fixed_by IS NULL AND (instance_id, closed_at) IN (SELECT instance_id, closed_at FROM policy);
