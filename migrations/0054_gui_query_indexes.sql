-- Indexes for what the GUI asks all the time.
--
-- Open hunts per instance: every worker tick and every /instances answer. Few rows match, in a
-- table that keeps every hunt ever made unless a retention is set. Partial, so finished hunts cost
-- nothing here.
CREATE INDEX hunt_open ON hunt(instance_id, id) WHERE state IN ('dispatching', 'dispatched');

-- Queue actions by state: the navigation's badge on every page counts the open proposals.
CREATE INDEX queue_action_state ON queue_action(state, id);
