-- Imports whose file could not be judged (`grab.result = 'unverified'`, SPEC §5.4) are looked up
-- on every tracking pass until a later evaluation settles them; this keeps that lookup small.
CREATE INDEX grab_unverified ON grab(instance_id) WHERE result = 'unverified';
